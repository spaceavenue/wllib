//! Socket connection and id allocation.

use core::mem::MaybeUninit;

use rustix::cmsg_space;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use rustix::io::{Errno, IoSlice, IoSliceMut, fcntl_dupfd_cloexec};
use rustix::net::{
  AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
  SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType,
  connect, recvmsg, sendmsg, socket_with,
};

use crate::error::{SysError, SysResultExt, WireError};
use crate::object::{DISPLAY_ID, Id};
use crate::protocols::wl_display::WlDisplay;
use crate::wire::{self, HEADER_LEN, Message, MessageError};

const DEFAULT_MSG_CAP: usize = 4096;
const MAX_FDS: usize = 28;
/// Largest message the 16-bit length in the header can describe.
const MAX_MESSAGE: usize = u16::MAX as usize;
const MAX_ID: u32 = 0xfeff_ffff;

pub(crate) mod private {
  pub trait Sealed {
    fn empty() -> Self;
    fn as_slice(&self) -> &[u8];
    fn as_mut_slice(&mut self) -> &mut [u8];
    fn max_len(&self) -> usize;
    /// Returns a mutable slice starting at `end` with at least `min` bytes, growing up to `max` if
    /// needed.
    fn spare_mut(&mut self, end: usize, min: usize) -> Option<&mut [u8]>;
  }
}

/// Storage for a connection's receive buffer. This is a `[u8; N]`, or with the `alloc` feature a
/// `Vec<u8>`.
///
/// Don't implement this yourself. It's only here so [`Connection`] and the functions that take one
/// can be generic over the buffer.
pub trait Buffer: private::Sealed {}

impl<const N: usize> private::Sealed for [u8; N] {
  fn empty() -> Self {
    const { assert!(N >= HEADER_LEN) };
    [0; N]
  }

  fn as_slice(&self) -> &[u8] {
    self
  }

  fn as_mut_slice(&mut self) -> &mut [u8] {
    self
  }

  fn spare_mut(&mut self, end: usize, min: usize) -> Option<&mut [u8]> {
    self.get_mut(end..).filter(|s| s.len() >= min)
  }

  fn max_len(&self) -> usize {
    N
  }
}

impl<const N: usize> Buffer for [u8; N] {}

#[cfg(feature = "alloc")]
impl private::Sealed for alloc::vec::Vec<u8> {
  fn empty() -> Self {
    Self::new()
  }

  fn as_slice(&self) -> &[u8] {
    self
  }

  fn as_mut_slice(&mut self) -> &mut [u8] {
    self
  }

  fn spare_mut(&mut self, end: usize, min: usize) -> Option<&mut [u8]> {
    const DEFAULT_GROW: usize = 4096;
    let need = end.checked_add(min)?;
    if need > MAX_MESSAGE {
      return None;
    }
    if self.len() < need {
      let new_len = self
        .len()
        .saturating_mul(2)
        .max(DEFAULT_GROW)
        .max(need)
        .min(MAX_MESSAGE);
      self.resize(new_len, 0);
    }
    self.get_mut(end..).filter(|s| s.len() >= min)
  }

  fn max_len(&self) -> usize {
    MAX_MESSAGE
  }
}

#[cfg(feature = "alloc")]
impl Buffer for alloc::vec::Vec<u8> {}

/// A queue for `[OwnedFd]`s sent or received from the compositor.
pub(crate) struct FdQueue<const N: usize> {
  slots: [Option<OwnedFd>; N],
  head: usize,
  len: usize,
}

impl<const N: usize> FdQueue<N> {
  #[must_use]
  fn new() -> Self {
    Self {
      slots: [const { None }; N],
      head: 0,
      len: 0,
    }
  }

  #[must_use]
  pub(crate) fn len(&self) -> usize {
    self.len
  }

  #[must_use]
  #[allow(dead_code)]
  pub(crate) fn is_empty(&self) -> bool {
    self.len == 0
  }

  pub(crate) fn push(&mut self, fd: OwnedFd) -> Result<(), OwnedFd> {
    if self.len == N {
      return Err(fd);
    }
    let tail = (self.head + self.len) % N;
    match self.slots.get_mut(tail) {
      Some(slot) => {
        *slot = Some(fd);
        self.len += 1;
        Ok(())
      }
      None => Err(fd),
    }
  }

  pub(crate) fn pop(&mut self) -> Option<OwnedFd> {
    if self.len == 0 {
      return None;
    }
    let fd = self.slots.get_mut(self.head)?.take();
    self.head = (self.head + 1) % N;
    self.len -= 1;
    fd
  }

  pub(crate) fn iter(&self) -> impl Iterator<Item = &OwnedFd> {
    (0..self.len).filter_map(|i| self.slots.get((self.head + i) % N)?.as_ref())
  }

  pub(crate) fn truncate(&mut self, len: usize) {
    while self.len > len {
      let tail = (self.head + self.len - 1) % N;
      if let Some(slot) = self.slots.get_mut(tail) {
        *slot = None;
      }
      self.len -= 1;
    }
  }
}

impl<const N: usize> Default for FdQueue<N> {
  fn default() -> Self {
    Self::new()
  }
}

/// Holds the FD to the Wayland socket.
pub struct Io {
  socket_fd: OwnedFd,
}

impl Io {
  /// Connect to the Wayland socket at `socket_path`.
  ///
  /// # Errors
  ///
  /// Returns an error if connecting to the socket fails.
  pub fn connect(socket_path: &str) -> Result<Self, WireError> {
    let addr = SocketAddrUnix::new(socket_path).map_err(|_| WireError::InvalidPath)?;

    let socket_fd = socket_with(
      AddressFamily::UNIX,
      SocketType::STREAM,
      SocketFlags::CLOEXEC,
      None,
    )
    .syserr("socket")?;

    connect(&socket_fd, &addr).syserr("connect")?;

    Ok(Self { socket_fd })
  }

  /// Initialize [`Self`] using the given `fd`.
  ///
  /// It is assumd the socket represented by `fd` is already connected to.
  #[must_use]
  pub fn from_fd(fd: OwnedFd) -> Self {
    Self { socket_fd: fd }
  }

  fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    if fds.len() > MAX_FDS {
      return Err(WireError::TooManyFds);
    }

    let mut sent = 0usize;

    while let Some(rest) = bytes.get(sent..).filter(|r| !r.is_empty()) {
      let iov = [IoSlice::new(rest)];
      let rest = if sent == 0 && !fds.is_empty() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
        let mut cmsg = SendAncillaryBuffer::new(&mut space);
        cmsg.push(SendAncillaryMessage::ScmRights(fds));
        sendmsg(&self.socket_fd, &iov, &mut cmsg, SendFlags::NOSIGNAL)
      } else {
        let mut cmsg = SendAncillaryBuffer::default();
        sendmsg(&self.socket_fd, &iov, &mut cmsg, SendFlags::NOSIGNAL)
      };
      match rest {
        Ok(0) => return Err(WireError::ConnectionClosed),
        Ok(n) => sent += n,
        Err(Errno::INTR) => {}
        Err(Errno::AGAIN) => self.wait_for(PollFlags::OUT)?,
        Err(e) => return Err(WireError::Sys(SysError::from_errno("sendmsg", e))),
      }
    }
    Ok(())
  }

  fn recv(&self, buf: &mut [u8], fds: &mut FdQueue<MAX_FDS>) -> Result<usize, WireError> {
    let mut iov = [IoSliceMut::new(buf)];
    let mut space = [MaybeUninit::uninit(); cmsg_space!(ScmRights(MAX_FDS))];
    let mut cmsg = RecvAncillaryBuffer::new(&mut space);

    let res = loop {
      match recvmsg(
        &self.socket_fd,
        &mut iov,
        &mut cmsg,
        RecvFlags::CMSG_CLOEXEC,
      ) {
        Err(Errno::INTR) => {}
        Err(Errno::AGAIN) => self.wait_for(PollFlags::IN)?,
        other => break other,
      }
    };

    let mut overflow = false;
    for m in cmsg.drain() {
      if let RecvAncillaryMessage::ScmRights(received) = m {
        for fd in received {
          overflow |= fds.push(fd).is_err();
        }
      }
    }

    let msg = res.syserr("recvmsg")?;
    if overflow || msg.flags.contains(ReturnFlags::CTRUNC) {
      return Err(WireError::FdOverflow);
    }
    if msg.bytes == 0 {
      return Err(WireError::ConnectionClosed);
    }
    Ok(msg.bytes)
  }

  fn wait_for(&self, flags: PollFlags) -> Result<(), WireError> {
    loop {
      let mut pfd = [PollFd::new(&self.socket_fd, flags)];
      match poll(&mut pfd, None) {
        Ok(_) => return Ok(()),
        Err(Errno::INTR) => {}
        Err(e) => return Err(WireError::Sys(SysError::from_errno("poll", e))),
      }
    }
  }
}

impl AsFd for Io {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.socket_fd.as_fd()
  }
}

/// The receiving end of [`Connection`]. It buffers incoming messages until they form a complete
/// message.
pub struct Rx<B> {
  buf: B,
  start: usize,
  end: usize,
}

impl<B: Buffer> Rx<B> {
  fn new() -> Self {
    Self {
      buf: B::empty(),
      start: 0,
      end: 0,
    }
  }

  /// Get the size of the buffered message.
  #[must_use]
  pub fn buffered(&self) -> usize {
    self.end - self.start
  }

  /// Get the next complete message from the socket, if any.
  ///
  /// `Ok(None)` signifies lack of a complete message.
  ///
  /// # Errors
  ///
  /// Returns an error if the buffer/header is malformed.
  pub fn next_message(&mut self) -> Result<Option<Message<'_>>, WireError> {
    let avail = self.buf.as_slice().get(self.start..self.end).unwrap_or(&[]);
    match wire::next_message(avail)? {
      Some((msg, rest)) => {
        self.start = self.end.saturating_sub(rest.len());
        Ok(Some(msg))
      }
      None => Ok(None),
    }
  }

  fn fill(&mut self, io: &Io, fds: &mut FdQueue<MAX_FDS>) -> Result<(), WireError> {
    if self.start > 0 {
      self.buf.as_mut_slice().copy_within(self.start..self.end, 0);
      self.end -= self.start;
      self.start = 0;
    }

    let Some(space) = self.buf.spare_mut(self.end, 1) else {
      return Err(WireError::MessageTooLarge);
    };

    let n = io.recv(space, fds)?;
    self.end += n;
    Ok(())
  }
}

trait TxQueue {
  /// Make room for `size` bytes and `nfds` fds. If the queue is too full, it will be flushed first.
  fn reserve(&mut self, io: &Io, size: usize, nfds: usize) -> Result<&mut [u8], WireError>;
  /// Queue the first `len` bytes of the message window along with a copy of all `fds`.
  fn commit(&mut self, len: usize, fds: &[BorrowedFd<'_>]) -> Result<(), WireError>;
  /// Send all queued messages and fds.
  fn flush(&mut self, io: &Io) -> Result<(), WireError>;
}

/// The sending end of [`Connection`]. It buffers outgoing messages and fds.
struct Tx<B> {
  buf: B,
  len: usize,
  fds: FdQueue<MAX_FDS>,
}

impl<B: Buffer> Tx<B> {
  fn new() -> Self {
    Self {
      buf: B::empty(),
      len: 0,
      fds: FdQueue::new(),
    }
  }

  fn queue_fds(&mut self, fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    for fd in fds {
      let copy = fcntl_dupfd_cloexec(fd, 0).syserr("fcntl")?;
      self.fds.push(copy).map_err(|_| WireError::TooManyFds)?;
    }
    Ok(())
  }
}

impl<B: Buffer> TxQueue for Tx<B> {
  /// Make room for `size` bytes and `nfds` fds. If the queue is too full, it will be flushed first.
  fn reserve(&mut self, io: &Io, size: usize, nfds: usize) -> Result<&mut [u8], WireError> {
    if size > self.buf.max_len().min(MAX_MESSAGE) {
      return Err(WireError::MessageTooLarge);
    }
    if nfds > MAX_FDS {
      return Err(WireError::TooManyFds);
    }

    let fits = self.fds.len() + nfds <= MAX_FDS && self.buf.spare_mut(self.len, size).is_some();
    if !fits {
      self.flush(io)?;
    }

    self
      .buf
      .spare_mut(self.len, size)
      .and_then(|space| space.get_mut(..size))
      .ok_or(WireError::MessageTooLarge)
  }

  /// Queue the first `len` bytes of the message window along with a copy of all `fds`.
  fn commit(&mut self, len: usize, fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    let mark = self.fds.len();
    if let Err(e) = self.queue_fds(fds) {
      self.fds.truncate(mark); // don't leave fds behind that no message goes with
      return Err(e);
    }
    self.len = self.len.saturating_add(len);
    Ok(())
  }

  /// Send all queued messages and fds.
  fn flush(&mut self, io: &Io) -> Result<(), WireError> {
    if self.len == 0 {
      return Ok(());
    }

    // all queued fds ride with the first byte. they only ever arrive early, never late, and a
    // receiver keeps them in order until a message asks for one
    let mut borrowed = [io.as_fd(); MAX_FDS];
    let mut count = 0;
    for (slot, fd) in borrowed.iter_mut().zip(self.fds.iter()) {
      *slot = fd.as_fd();
      count += 1;
    }

    let bytes = self.buf.as_slice().get(..self.len).unwrap_or(&[]);
    io.send(bytes, borrowed.get(..count).unwrap_or(&[]))?;

    // a failed send is fatal for the connection, so the queue is only reset on success
    self.len = 0;
    self.fds.truncate(0);
    Ok(())
  }
}

/// Released ids remembered for reuse.
const FREE_IDS: usize = 32;

/// Object Id allocator.
struct IdAlloc {
  next: u32,
  free: [u32; FREE_IDS],
  free_len: usize,
}

impl IdAlloc {
  /// Create a new Id allocator.
  // `wl_display` is always ID 1 so we have to start at 2
  #[must_use]
  const fn new() -> Self {
    Self {
      next: 2,
      free: [0; FREE_IDS],
      free_len: 0,
    }
  }

  fn alloc(&mut self) -> Result<u32, WireError> {
    if self.free_len > 0 {
      self.free_len -= 1;
      if let Some(&id) = self.free.get(self.free_len) {
        return Ok(id);
      }
    }

    if self.next > MAX_ID {
      return Err(WireError::IdsExhausted);
    }

    let id = self.next;
    self.next += 1;
    Ok(id)
  }

  fn release(&mut self, id: u32) {
    if id < 2 || id >= self.next || id > MAX_ID {
      return;
    }
    let live = self.free.get(..self.free_len).unwrap_or(&[]);
    if live.contains(&id) {
      return;
    }
    if let Some(slot) = self.free.get_mut(self.free_len) {
      *slot = id;
      self.free_len += 1;
    }
  }
}

impl Default for IdAlloc {
  fn default() -> Self {
    Self::new()
  }
}

/// A borrowed version of [`Connection`].
pub struct Ctx<'a> {
  io: &'a Io,
  ids: &'a mut IdAlloc,
  fds: &'a mut FdQueue<MAX_FDS>,
  tx: &'a mut dyn TxQueue,
}

impl Ctx<'_> {
  /// Queue a finished message for the Wayland server.
  ///
  /// Leave `fds` empty if your message doesn't need to send one. You may close your fds after
  /// sending them since this function copies them.
  ///
  /// The intended use of this method is for sending hand-written messages. See [`wire::Writer`] for
  /// constructing a [`Message`].
  ///
  /// This only queues the message. It's sent by [`flush`](Self::flush), or by [`Connection::fill`]
  /// just before it waits for the compositor, which [`dispatch_once`](crate::dispatch::dispatch_once)
  /// and [`roundtrip`](crate::dispatch::roundtrip) both do.
  ///
  /// # Errors
  ///
  /// Returns an error if the message is larger than the send buffer, if there are more than 28
  /// fds, or if flushing a full queue fails.
  pub fn send(&mut self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    let window = self.tx.reserve(self.io, bytes.len(), fds.len())?;
    window.copy_from_slice(bytes);
    self.tx.commit(bytes.len(), fds)
  }

  /// Build a message of at most `size` bytes.
  ///
  /// Leave `fds` empty if your message doesn't need to send one. You may close your fds after
  /// sending them since this function copies them.
  ///
  /// `build` gets a slice of exactly `size` bytes and returns how many of them it wrote. Anything
  /// it leaves unwritten before that is not sent. If it returns an error nothing is queued. `fds`
  /// works like in [`send`](Self::send).
  ///
  /// The intended use of this method is for sending hand-written messages. See [`wire::Writer`] for
  /// constructing a [`Message`].
  ///
  /// The slice holds whatever the buffer had before, so `build` must write every byte it counts,
  /// padding included.
  ///
  /// # Errors
  ///
  /// Returns an error if the message is larger than the send buffer, if there are more than 28
  /// fds, if flushing a full queue fails, or if `build` fails.
  pub fn send_with<F>(
    &mut self,
    size: usize,
    fds: &[BorrowedFd<'_>],
    build: F,
  ) -> Result<(), WireError>
  where
    F: FnOnce(&mut [u8]) -> Result<usize, MessageError>,
  {
    let window = self.tx.reserve(self.io, size, fds.len())?;
    let len = build(window)?;
    if len > size {
      return Err(WireError::MessageTooLarge);
    }
    self.tx.commit(len, fds)
  }

  /// Send everything queued so far.
  ///
  /// [`Connection::fill`] does this on its own. You only need it when you wait for the socket
  /// yourself, or before you exit.
  ///
  /// # Errors
  ///
  /// Returns an error if the socket write fails.
  pub fn flush(&mut self) -> Result<(), WireError> {
    self.tx.flush(self.io)
  }

  /// Allocate a new ID.
  ///
  /// # Errors
  ///
  /// Returns an Error if all possible Ids are in use.
  pub fn alloc(&mut self) -> Result<u32, WireError> {
    self.ids.alloc()
  }

  /// Release the given `id`.
  pub fn release_id(&mut self, id: u32) {
    self.ids.release(id);
  }

  /// Get the oldest Fd in the Fd queue if one exists.
  pub fn pop_fd(&mut self) -> Option<OwnedFd> {
    self.fds.pop()
  }

  /// Get the `wl_display` Id.
  #[must_use]
  pub const fn display(&self) -> Id<WlDisplay> {
    DISPLAY_ID
  }
}

/// A Wayland connection.
///
/// It has two buffers. `T` queues requests until they're sent, and `R` holds incoming data until it
/// makes a whole message. Both are a `[u8; 4096]` by default, and `R` is the same as `T` unless you
/// say otherwise. [`StaticConnection`] is a shorthand for picking other sizes.
///
/// Requests are written to the socket on [`flush`](Self::flush), or by [`fill`](Self::fill) just
/// before it waits for the compositor. A message that doesn't fit its buffer is a
/// [`WireError::MessageTooLarge`].
///
/// With the `alloc` feature, both buffers can be `Vec<u8>`s instead. They grow as needed, up to
/// [`u16::MAX`] bytes (the Wayland message cap). See `HeapConnection`.
pub struct Connection<T = [u8; DEFAULT_MSG_CAP], R = T> {
  io: Io,
  ids: IdAlloc,
  fds: FdQueue<MAX_FDS>,
  tx: Tx<T>,
  rx: Rx<R>,
}

impl<T: Buffer, R: Buffer> Connection<T, R> {
  /// Connect to the Wayland server using the given `io`.
  ///
  /// To actually connect, you first need to intialize an [`Io`] struct with the path to the socket
  /// fd using [`Io::connect`].
  ///
  /// If a connected-to fd already exists, use [`Io::from_fd`] to wrap it in an [`Io`] object.
  #[must_use]
  pub fn from_io(io: Io) -> Self {
    Self {
      io,
      ids: IdAlloc::new(),
      fds: FdQueue::new(),
      rx: Rx::new(),
      tx: Tx::new(),
    }
  }

  /// Returns the socket as a [`RawFd`].
  #[must_use]
  pub fn as_raw_fd(&self) -> RawFd {
    self.io.socket_fd.as_raw_fd()
  }

  /// Allocate a new ID.
  ///
  /// # Errors
  ///
  /// Returns an Error if all possible Ids are in use.
  pub fn alloc_id(&mut self) -> Result<u32, WireError> {
    self.ids.alloc()
  }

  /// Queue a finished message for the Wayland server. See [`Ctx::send`].
  ///
  /// # Errors
  ///
  /// Returns an error if the message is larger than the send buffer, if there are more than 28
  /// fds, or if flushing a full queue fails.
  pub fn send(&mut self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    self.split().1.send(bytes, fds)
  }

  /// Build a message in the send buffer. See [`Ctx::send_with`].
  ///
  /// # Errors
  ///
  /// Returns an error if the message is larger than the send buffer, if there are more than 28
  /// fds, if flushing a full queue fails, or if `build` fails.
  pub fn send_with<F>(
    &mut self,
    size: usize,
    fds: &[BorrowedFd<'_>],
    build: F,
  ) -> Result<(), WireError>
  where
    F: FnOnce(&mut [u8]) -> Result<usize, MessageError>,
  {
    self.split().1.send_with(size, fds, build)
  }

  /// Send everything queued so far.
  ///
  /// [`fill`](Self::fill) does this on its own. Use this if you wait for the socket yourself or before you exit.
  ///
  /// # Errors
  ///
  /// Returns an error if the socket write fails.
  pub fn flush(&mut self) -> Result<(), WireError> {
    self.tx.flush(&self.io)
  }

  /// Get the size of the buffered message.
  #[must_use]
  pub fn buffered(&self) -> usize {
    self.rx.buffered()
  }

  /// Receive messages from the Wayland server. Queued data is flushed first.
  ///
  /// # Errors
  ///
  /// Returns an error if flushing or receiving data fails, if the data received is too large or if
  /// the Fd queue is full.
  pub fn fill(&mut self) -> Result<(), WireError> {
    self.tx.flush(&self.io)?;
    self.rx.fill(&self.io, &mut self.fds)
  }

  /// Split the connection into the receiving buffer [`Rx`] and the borrowed connection [`Ctx`].
  pub fn split(&mut self) -> (&mut Rx<R>, Ctx<'_>) {
    (
      &mut self.rx,
      Ctx {
        io: &self.io,
        ids: &mut self.ids,
        fds: &mut self.fds,
        tx: &mut self.tx,
      },
    )
  }

  /// Get the `wl_display` Id.
  #[must_use]
  pub const fn display(&self) -> Id<WlDisplay> {
    DISPLAY_ID
  }
}

impl<T: Buffer, R: Buffer> AsFd for Connection<T, R> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.io.as_fd()
  }
}

/// A [`Connection`] with fixed size buffers: `N` bytes to send with and `M` to receive into.
pub type StaticConnection<const N: usize, const M: usize> = Connection<[u8; N], [u8; M]>;

#[cfg(feature = "alloc")]
/// A [`Connection`] whose send and receive buffers are `Vec<u8>`s that grow as needed, up to
/// [`u16::MAX`] bytes.
pub type HeapConnection = Connection<alloc::vec::Vec<u8>, alloc::vec::Vec<u8>>;

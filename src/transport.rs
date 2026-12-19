//! Socket connection and id allocation.

use core::mem::MaybeUninit;

use rustix::cmsg_space;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use rustix::io::{Errno, IoSlice, IoSliceMut};
use rustix::net::{
  AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
  SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix, SocketFlags, SocketType,
  connect, recvmsg, sendmsg, socket_with,
};

use crate::error::{SysError, SysResultExt, WireError};
use crate::object::{DISPLAY_ID, Id};
use crate::protocols::wl_display::WlDisplay;
use crate::wire::{self, HEADER_LEN, Message};

const DEFAULT_RX_CAP: usize = 4096;
const MAX_FDS: usize = 28;
const MAX_ID: u32 = 0xfeff_ffff;

pub(crate) mod private {
  pub trait Sealed {
    fn empty() -> Self;
    fn as_slice(&self) -> &[u8];
    fn as_mut_slice(&mut self) -> &mut [u8];
    /// Returns a mutable slice starting at `end`, growing if possible.
    fn spare_mut(&mut self, end: usize, max: usize) -> Option<&mut [u8]>;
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

  fn spare_mut(&mut self, end: usize, _: usize) -> Option<&mut [u8]> {
    self.get_mut(end..).filter(|s| !s.is_empty())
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

  fn spare_mut(&mut self, end: usize, max: usize) -> Option<&mut [u8]> {
    const DEFAULT_GROW: usize = 4096;
    if end >= max {
      return None;
    }
    if end >= self.len() {
      let new_len = self
        .len()
        .saturating_mul(2)
        .max(DEFAULT_GROW)
        .max(end.saturating_add(1))
        .min(max.min(u16::MAX as usize)); // no more than `max`, or than a message can be
      self.resize(new_len, 0);
    }
    self.get_mut(end..)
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
  #[allow(dead_code)]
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
pub struct Rx<B = [u8; DEFAULT_RX_CAP]> {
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

  fn fill(&mut self, io: &Io, fds: &mut FdQueue<MAX_FDS>, max: usize) -> Result<(), WireError> {
    if self.start > 0 {
      self.buf.as_mut_slice().copy_within(self.start..self.end, 0);
      self.end -= self.start;
      self.start = 0;
    }

    let Some(space) = self.buf.spare_mut(self.end, max) else {
      return Err(WireError::MessageTooLarge);
    };

    let n = io.recv(space, fds)?;
    self.end += n;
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
}

impl Ctx<'_> {
  /// Send a message to the Wayland server.
  ///
  /// Leave `fds` empty if your message need not send one.
  ///
  /// See [`wire::Writer`] for constructing a [`Message`] and getting its bytes.
  ///
  /// # Errors
  ///
  /// Returns an error if sending a message fails, or if the Fd queue is full.
  pub fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    self.io.send(bytes, fds)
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
/// Incoming messages are buffered in a static `[u8; N]` which is 4096 bytes by default. Specify `N`
/// to pick a different size. A message that does not fit returns a [`WireError::MessageTooLarge`].
///
/// With the `alloc` feature, `R` can be a `Vec<u8>` instead. It starts small and grows as messages
/// need it, until `N` bytes or [`u16::MAX`] (Wayland message cap). A message over that also returns
/// [`WireError::MessageTooLarge`]. `HeapConnection` does the same with `N` set to the max.
pub struct Connection<const N: usize = DEFAULT_RX_CAP, R = [u8; N]> {
  io: Io,
  ids: IdAlloc,
  fds: FdQueue<MAX_FDS>,
  rx: Rx<R>,
}

impl<const N: usize, R: Buffer> Connection<N, R> {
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

  /// Send a message to the Wayland server.
  ///
  /// Leave `fds` empty if your message need not send one.
  ///
  /// See [`wire::Writer`] for constructing a [`Message`] and getting its bytes.
  ///
  /// # Errors
  ///
  /// Returns an error if sending a message fails, or if the Fd queue is full.
  pub fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    self.io.send(bytes, fds)
  }

  /// Get the size of the buffered message.
  #[must_use]
  pub fn buffered(&self) -> usize {
    self.rx.buffered()
  }

  /// Receive messages from the Wayland server.
  ///
  /// # Errors
  ///
  /// Returns an error if receiving data fails, if the data received is too large or if the Fd queue
  /// is full.
  pub fn fill(&mut self) -> Result<(), WireError> {
    self.rx.fill(&self.io, &mut self.fds, N)
  }

  /// Split the connection into the receiving buffer [`Rx`] and the borrowed connection [`Ctx`].
  pub fn split(&mut self) -> (&mut Rx<R>, Ctx<'_>) {
    (
      &mut self.rx,
      Ctx {
        io: &self.io,
        ids: &mut self.ids,
        fds: &mut self.fds,
      },
    )
  }

  /// Get the `wl_display` Id.
  #[must_use]
  pub const fn display(&self) -> Id<WlDisplay> {
    DISPLAY_ID
  }
}

impl<const N: usize, R: Buffer> AsFd for Connection<N, R> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.io.as_fd()
  }
}

#[cfg(feature = "alloc")]
/// A [`Connection`] with a dynamically sized receive buffer. By default, it grows to [`u16::MAX`]
/// bytes (Wayland message cap). To cap it lower, use `Connection<N, Vec<u8>>`.
pub type HeapConnection = Connection<{ u16::MAX as usize }, alloc::vec::Vec<u8>>;

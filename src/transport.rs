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
use crate::wire::{self, Message};

const DEFAULT_RX_CAP: usize = 4096;
const MAX_FDS: usize = 28;
const MAX_ID: u32 = 0xfeff_ffff;

/// A queue for `[OwnedFd]`s sent or received from the compositor.
pub struct FdQueue<const N: usize> {
  slots: [Option<OwnedFd>; N],
  head: usize,
  len: usize,
}

impl<const N: usize> FdQueue<N> {
  #[must_use]
  pub fn new() -> Self {
    Self {
      slots: [const { None }; N],
      head: 0,
      len: 0,
    }
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.len
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.len == 0
  }

  pub fn push(&mut self, fd: OwnedFd) -> Result<(), OwnedFd> {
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

  pub fn pop(&mut self) -> Option<OwnedFd> {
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
  /// Note that this doesn't do anything on it's own. To actually connect to the Wayland server, use
  /// [`Self::connect`] with the path to the socket.
  #[must_use]
  pub fn from_fd(fd: OwnedFd) -> Self {
    Self { socket_fd: fd }
  }

  /// Send a message to the Wayland server.
  ///
  /// Construct a message via a [`wire::Writer`]. Use [`wire::Writer::finish`] to
  /// get `bytes`.
  ///
  /// Leave `fds` empty if your message does not need to send one.
  pub fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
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

  /// Receive a message from the Wayland server.
  ///
  /// The message is read into `buf` as raw bytes. Use `[wire::Message::args]` to
  /// construct a `[wire::Reader]` for parsing the required data out of it.
  ///
  /// Received `fds` are put inside the [`FdQueue`].
  pub fn recv(&self, buf: &mut [u8], fds: &mut FdQueue<MAX_FDS>) -> Result<usize, WireError> {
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

pub struct Rx<const N: usize> {
  buf: [u8; N],
  start: usize,
  end: usize,
}

impl<const N: usize> Rx<N> {
  fn new() -> Self {
    const { assert!(N >= wire::HEADER_LEN) };

    Self {
      buf: [0; N],
      start: 0,
      end: 0,
    }
  }

  #[must_use]
  pub fn buffered(&self) -> usize {
    self.end - self.start
  }

  /// Get the next complete message from the socket, if any.
  /// `Ok(None)` signifies lack of a complete message.
  pub fn next_message(&mut self) -> Result<Option<Message<'_>>, WireError> {
    let avail = self.buf.get(self.start..self.end).unwrap_or(&[]);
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
      self.buf.copy_within(self.start..self.end, 0);
      self.end -= self.start;
      self.start = 0;
    }

    let Some(space) = self.buf.get_mut(self.end..).filter(|s| !s.is_empty()) else {
      return Err(WireError::MessageTooLarge);
    };

    let n = io.recv(space, fds)?;
    self.end += n;
    Ok(())
  }
}

/// Released ids remembered for reuse.
const FREE_IDS: usize = 32;

/// Object id allocator.
pub struct IdAlloc {
  next: u32,
  free: [u32; FREE_IDS],
  free_len: usize,
}

impl IdAlloc {
  /// Create a new Id allocator. Ids 1 (`wl_display`), 2 (`wl_registry`) and 3 (registry-crawl sync
  /// callback) are reserved by [`crate::registry::crawl`] so allocation starts at 4.
  #[must_use]
  pub const fn new() -> Self {
    Self {
      next: 4,
      free: [0; FREE_IDS],
      free_len: 0,
    }
  }

  pub fn alloc(&mut self) -> Result<u32, WireError> {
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

  pub fn release(&mut self, id: u32) {
    if id < 4 || id >= self.next || id > MAX_ID {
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

pub struct Ctx<'a> {
  io: &'a Io,
  ids: &'a mut IdAlloc,
  fds: &'a mut FdQueue<MAX_FDS>,
}

impl Ctx<'_> {
  pub fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    self.io.send(bytes, fds)
  }

  pub fn alloc(&mut self) -> Result<u32, WireError> {
    self.ids.alloc()
  }

  pub fn release_id(&mut self, id: u32) {
    self.ids.release(id);
  }

  pub fn pop_fd(&mut self) -> Option<OwnedFd> {
    self.fds.pop()
  }
}

pub struct Connection<const N: usize = DEFAULT_RX_CAP> {
  io: Io,
  ids: IdAlloc,
  fds: FdQueue<MAX_FDS>,
  rx: Rx<N>,
}

impl<const N: usize> Connection<N> {
  #[must_use]
  pub fn from_io(io: Io) -> Self {
    Self {
      io,
      ids: IdAlloc::new(),
      fds: FdQueue::new(),
      rx: Rx::new(),
    }
  }

  #[must_use]
  pub fn as_raw_fd(&self) -> RawFd {
    self.io.socket_fd.as_raw_fd()
  }

  pub fn alloc_id(&mut self) -> Result<u32, WireError> {
    self.ids.alloc()
  }

  pub fn send(&self, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> Result<(), WireError> {
    self.io.send(bytes, fds)
  }

  #[must_use]
  pub fn buffered(&self) -> usize {
    self.rx.buffered()
  }

  pub fn fill(&mut self) -> Result<(), WireError> {
    self.rx.fill(&self.io, &mut self.fds)
  }

  pub fn split(&mut self) -> (&mut Rx<N>, Ctx<'_>) {
    (
      &mut self.rx,
      Ctx {
        io: &self.io,
        ids: &mut self.ids,
        fds: &mut self.fds,
      },
    )
  }
}

impl<const N: usize> AsFd for Connection<N> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.io.as_fd()
  }
}

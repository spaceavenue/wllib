//! Error types returned by the protocol.
//!
//! Only either a [`WireError`] or a [`MessageError`] enum is actually returned. Specifics about
//! their variants can be found in their documentation.

use crate::wire::{Message, MessageError};

mod private {
  pub trait Sealed {}
  impl<T> Sealed for Result<T, rustix::io::Errno> {}
}

/// A failed syscall.
///
/// This type is technically a thin wrapper around a [`rustix::io::Errno`], but also carries the
/// name of the specific call that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysError {
  /// A fixed name for the failing syscall (e.g. `"socket"`).
  pub call: &'static str,
  /// The OS-provided error number/return code the syscall failed with.
  pub errno: rustix::io::Errno,
}

impl SysError {
  /// Constructs [`SysError`] for a `call` with a given `err`.
  #[must_use]
  pub fn from_errno(call: &'static str, errno: rustix::io::Errno) -> Self {
    Self { call, errno }
  }
}

#[cfg(feature = "fmt")]
impl core::error::Error for SysError {}

#[cfg(feature = "fmt")]
impl core::fmt::Display for SysError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    let SysError { call, errno } = self;
    write!(f, "a syscall used by transport failed: {call} ({errno})")
  }
}

/// An extension trait to create a [`WireError::Sys`] from a [`rustix::io::Errno`].
pub trait SysResultExt<T>: private::Sealed {
  /// Creates a [`WireError::Sys`] from a [`rustix::io::Errno`] with the `call` attached.
  ///
  /// # Errors
  ///
  /// Returns the [`WireError::Sys`] with `call` and the [`rustix::io::Errno`] if there was one.
  fn syserr(self, call: &'static str) -> Result<T, WireError>;
}

impl<T> SysResultExt<T> for Result<T, rustix::io::Errno> {
  #[inline]
  fn syserr(self, call: &'static str) -> Result<T, WireError> {
    self.map_err(|errno| WireError::Sys(SysError { call, errno }))
  }
}

/// Max length of a message body kept for diagnostics. Longer messages are truncated.
const MESSAGE_CAP: usize = 128;

/// A parsed `wl_display::error` event.
///
/// The server returns a message when this occurs. You can access it via the
/// [`ProtocolError::message`] method.
///
/// Note that receiving this is usually fatal.
#[derive(Clone, Copy, Debug)]
pub struct ProtocolError {
  /// Misbehaving object's ID.
  pub object_id: u32,
  /// Protocol-defined error code.
  pub code: u32,
  message: [u8; MESSAGE_CAP],
  message_len: usize,
}

impl ProtocolError {
  pub(crate) fn parse(msg: &Message<'_>) -> Result<Self, MessageError> {
    let mut r = msg.args();
    let object_id = r.u32()?;
    let code = r.u32()?;

    let mut message = [0u8; MESSAGE_CAP];
    let mut message_len = 0;
    if let Ok(text) = r.str() {
      let mut end = MESSAGE_CAP.min(text.len());
      while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
      }
      let kept = text.get(..end).unwrap_or("");
      if let Some(dst) = message.get_mut(..kept.len()) {
        dst.copy_from_slice(kept.as_bytes());
        message_len = kept.len();
      }
    }

    Ok(Self {
      object_id,
      code,
      message,
      message_len,
    })
  }

  /// The compositor's explanation as an `&str`.
  #[must_use]
  pub fn message(&self) -> &str {
    self
      .message
      .get(..self.message_len)
      .and_then(|b| core::str::from_utf8(b).ok())
      .unwrap_or("")
  }
}

#[cfg(feature = "fmt")]
impl core::error::Error for ProtocolError {}

#[cfg(feature = "fmt")]
impl core::fmt::Display for ProtocolError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    write!(
      f,
      "fatal protocol error from compositor: object: {}, code: {}, message: {}",
      self.object_id,
      self.code,
      self.message()
    )
  }
}

/// Errors that can occur in the transport/protocol layer.
#[derive(Clone, Copy, Debug)]
pub enum WireError {
  /// A syscall used by the transport failed.
  Sys(SysError),
  /// The compositor sent a `wl_display::error` event, a fatal protocol violation. The
  /// connection should be treated as dead once this is observed.
  Protocol(ProtocolError),
  /// An incoming message was malformed or an outgoing one couldn't be encoded.
  Parse(MessageError),
  /// The provided socket path was invalid or exceeded the maximum Unix socket path length.
  InvalidPath,
  /// The buffer was too small for framing messages.
  BufferTooSmall,
  /// A message was larger than its buffer: an incoming one than the receive buffer, or a request
  /// than the send buffer.
  MessageTooLarge,
  /// More file descriptors were passed to `send` than one `sendmsg` can carry.
  TooManyFds,
  /// The compositor sent more file descriptors than the queue holds.
  FdOverflow,
  /// No released id is available for reuse and the client-side object id space is exhausted.
  IdsExhausted,
  /// The compositor closed the connection (`recv` returned EOF).
  ConnectionClosed,
}

impl WireError {
  /// Help text for a [`WireError`] variant.
  #[must_use]
  pub fn help(self) -> &'static str {
    match self {
      WireError::Sys(..) => "a syscall used by transport failed",
      WireError::Protocol(..) => "fatal protocol error from compositor",
      WireError::Parse(message_error) => MessageError::help(message_error),
      WireError::InvalidPath => "socket path invalid or exceeds maximum Unix socket path length",
      WireError::BufferTooSmall => "receive buffer too small to frame messages",
      WireError::MessageTooLarge => "message exceeds the send or receive buffer capacity",
      WireError::TooManyFds => {
        "more file descriptors passed to `send` than one `sendmsg` can carry"
      }
      WireError::FdOverflow => "compositor sent more file descriptors than the queue holds",
      WireError::IdsExhausted => "no valid client object Id available",
      WireError::ConnectionClosed => "connection closed by the compositor",
    }
  }
}

#[cfg(feature = "fmt")]
impl core::error::Error for WireError {}

#[cfg(feature = "fmt")]
impl core::fmt::Display for WireError {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      WireError::Sys(sys_error) => write!(f, "{sys_error}"),
      WireError::Protocol(protocol_error) => write!(f, "{protocol_error}"),
      WireError::Parse(message_error) => write!(f, "{message_error}"),
      _ => write!(f, "{}", Self::help(*self)),
    }
  }
}

impl From<MessageError> for WireError {
  fn from(value: MessageError) -> Self {
    Self::Parse(value)
  }
}

impl From<SysError> for WireError {
  fn from(value: SysError) -> Self {
    Self::Sys(value)
  }
}

impl From<ProtocolError> for WireError {
  fn from(value: ProtocolError) -> Self {
    Self::Protocol(value)
  }
}

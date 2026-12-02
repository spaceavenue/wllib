//! Error types for the transport/protocol layer.

use crate::wire::{Message, MessageError};

/// A failed syscall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SysError {
  /// A fixed name for the failing syscall (e.g. `"socket"`).
  pub call: &'static str,
  /// The OS-provided error number/return code the syscall failed with.
  pub errno: i32,
}

impl SysError {
  /// Constructs [`Self`] for a `call` with a given `err`.
  #[must_use]
  pub fn from_errno(call: &'static str, err: rustix::io::Errno) -> Self {
    Self {
      call,
      errno: err.raw_os_error(),
    }
  }
}

/// An extension trait to construct a [`WireError::Sys`] from a [`rustix::io::Errno`].
pub trait SysResultExt<T> {
  fn syserr(self, call: &'static str) -> Result<T, WireError>;
}

impl<T> SysResultExt<T> for Result<T, rustix::io::Errno> {
  #[inline]
  fn syserr(self, call: &'static str) -> Result<T, WireError> {
    self.map_err(|e| WireError::Sys(SysError::from_errno(call, e)))
  }
}

/// Max length of a message body kept for diagnostics. Longer messages are truncated.
pub const MESSAGE_CAP: usize = 128;

/// A parsed `wl_display::error` event.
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
      let kept = clip_to_char_boundary(text, MESSAGE_CAP);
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

  /// The compositor's explanation as an `&str`, truncated to [`MESSAGE_CAP`] bytes.
  #[must_use]
  pub fn message(&self) -> &str {
    self
      .message
      .get(..self.message_len)
      .and_then(|b| core::str::from_utf8(b).ok())
      .unwrap_or("")
  }
}

fn clip_to_char_boundary(text: &str, cap: usize) -> &str {
  let mut end = cap.min(text.len());
  while !text.is_char_boundary(end) {
    end = end.saturating_sub(1);
  }
  text.get(..end).unwrap_or("")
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
  /// An incoming message was larger than the receive buffer.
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

impl From<MessageError> for WireError {
  fn from(value: MessageError) -> Self {
    Self::Parse(value)
  }
}

#![forbid(unsafe_code)]
#![deny(clippy::indexing_slicing)]
#![deny(clippy::arithmetic_side_effects)]

//! Wire-format encoding/decoding for the Wayland protocol.
//!
//! Message format:
//!     4-byte sender/target object id
//!     2-byte opcode
//!     2-byte message size, including 8-byte header
//!     argument data, padded to 4-byte alignment
//! All integers are native-endian.

use core::ffi::CStr;

pub const HEADER_LEN: usize = 8;

/// Errors that may be produced while message parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageError {
  /// Size < 8 or not a multiple of 4
  BadSize,
  /// Argument runs past end of message body
  Truncated,
  /// No NUL, interior NUL, bad UTF-8 or null where non-null required.
  BadString,
  /// Unread bytes after last argument
  TrailingData,
  /// Writer capacity exceeded.
  Overflow,
  /// The message expected a file descriptor but none came.
  MissingFd,
}

fn pad4(n: usize) -> Result<usize, MessageError> {
  n.checked_add(3)
    .map(|v| v & !3)
    .ok_or(MessageError::Truncated)
}

/// Get the next complete `Message` from `buf`, along with the rest of the `buf`.
/// `Ok(None)` signifies there are no complete messages yet, an an error signifies a malformed
/// buffer/header.
pub fn next_message(buf: &[u8]) -> Result<Option<(Message<'_>, &[u8])>, MessageError> {
  let Some(&hdr) = buf.first_chunk::<HEADER_LEN>() else {
    return Ok(None);
  };

  let header = Header::decode(hdr)?;
  let Some((msg, rest)) = buf.split_at_checked(usize::from(header.size)) else {
    return Ok(None);
  };

  let body = msg.get(HEADER_LEN..).ok_or(MessageError::BadSize)?;
  Ok(Some((Message { header, body }, rest)))
}

/// A fixed-point value in 24.8 format.
///
/// This has a sign bit, 23 bits of integer precision and 8 bits of decimal precision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fixed(i32);

impl Fixed {
  /// Get the underlying `i32` value.
  pub const fn raw(self) -> i32 {
    self.0
  }

  /// Create a fixed-point value from a raw `i32`.
  pub const fn from_raw(fixed: i32) -> Self {
    Self(fixed)
  }

  /// Convert the fixed-point value to an `i32`. Rounds towards negative infinity.
  pub const fn to_int(self) -> i32 {
    self.0 >> 8
  }

  /// Convert an `i32` to a fixed-point value.
  pub const fn from_int(val: i32) -> Self {
    Self(val << 8)
  }
}

/// 8-byte message header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
  pub object_id: u32,
  pub opcode: u16,
  pub size: u16,
}

impl Header {
  /// Decode a `Header` out of the given bytes.
  pub fn decode(buf: [u8; HEADER_LEN]) -> Result<Self, MessageError> {
    let object_id = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let next_word = u32::from_ne_bytes([buf[4], buf[5], buf[6], buf[7]]);
    let size = (next_word >> 16) as u16;
    let opcode = (next_word & 0xffff) as u16;
    if size < 8 || size % 4 != 0 {
      return Err(MessageError::BadSize);
    }
    Ok(Self {
      object_id,
      opcode,
      size,
    })
  }

  /// Encode a `Header` into a byte slice.
  #[must_use]
  pub fn encode(&self) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    out[..4].copy_from_slice(&self.object_id.to_ne_bytes());
    let next_word = (u32::from(self.size) << 16) | u32::from(self.opcode);
    out[4..].copy_from_slice(&next_word.to_ne_bytes());
    out
  }
  #[must_use]
  pub fn new(object_id: u32, opcode: u16, size: u16) -> Self {
    Self {
      object_id,
      opcode,
      size,
    }
  }
}

/// A wire message borrowed from the receive buffer.
#[derive(Copy, Clone)]
pub struct Message<'a> {
  pub header: Header,
  body: &'a [u8],
}

impl<'a> Message<'a> {
  /// Create a [`Reader`] to read arguments from a [`Message`].
  #[must_use]
  pub fn args(&self) -> Reader<'a> {
    Reader { buf: self.body }
  }
}

/// A cursor for reading values from raw message bytes.
#[derive(Copy, Clone)]
pub struct Reader<'a> {
  buf: &'a [u8],
}

impl<'a> Reader<'a> {
  fn take(&mut self, n: usize) -> Result<&'a [u8], MessageError> {
    let (head, tail) = self
      .buf
      .split_at_checked(n)
      .ok_or(MessageError::Truncated)?;
    self.buf = tail;
    Ok(head)
  }

  /// Reads an `u32` from the message.
  pub fn u32(&mut self) -> Result<u32, MessageError> {
    let bytes = self
      .take(4)?
      .first_chunk::<4>()
      .ok_or(MessageError::Truncated)?;
    Ok(u32::from_ne_bytes(*bytes))
  }

  /// Reads an `i32` from the message.
  pub fn i32(&mut self) -> Result<i32, MessageError> {
    self.u32().map(u32::cast_signed)
  }

  /// Reads a `fixed` from the message.
  pub fn fixed(&mut self) -> Result<Fixed, MessageError> {
    self.i32().map(Fixed::from_raw)
  }

  /// Reads an `array` from the message.
  pub fn array(&mut self) -> Result<&'a [u8], MessageError> {
    let len = self.u32()? as usize;
    let data = self.take(pad4(len)?)?;
    data.get(..len).ok_or(MessageError::Truncated)
  }

  /// Returns either a `string` (as `Ok(&str)`), a "null" `string` (as `Ok(None)`) or an error
  /// if the `string` is invalid.
  /// Useful when not receiving a `string` is acceptable, for instance.
  pub fn opt_str(&mut self) -> Result<Option<&'a str>, MessageError> {
    let len = self.u32()? as usize;
    if len == 0 {
      return Ok(None);
    }
    let data = self.take(pad4(len)?)?;
    let (nul, text) = data
      .get(..len)
      .ok_or(MessageError::Truncated)?
      .split_last()
      .ok_or(MessageError::BadString)?;
    if *nul != 0 || text.contains(&0) {
      return Err(MessageError::BadString);
    }
    core::str::from_utf8(text)
      .map(Some)
      .map_err(|_| MessageError::BadString)
  }

  /// Returns either a `string` or an error if the `string` is invalid.
  pub fn str(&mut self) -> Result<&'a str, MessageError> {
    self.opt_str()?.ok_or(MessageError::BadString)
  }

  /// Finish reading the buffer. Returns an error if there is data left to be read.
  pub fn finish(&mut self) -> Result<(), MessageError> {
    if self.buf.is_empty() {
      Ok(())
    } else {
      Err(MessageError::TrailingData)
    }
  }
}

/// Fixed capacity `Message` encoder. Errors are only surfaced by `finish()`, which allows for
/// chaining writes.
pub struct Writer<const N: usize> {
  buf: [u8; N],
  len: usize,
  object_id: u32,
  opcode: u16,
  err: Option<MessageError>,
}

impl<const N: usize> Writer<N> {
  /// Construct a new writer for the given `object_id` and `opcode`.
  #[must_use]
  pub fn new(object_id: u32, opcode: u16) -> Self {
    const { assert!(N >= HEADER_LEN && N <= u16::MAX as usize) };
    Self {
      buf: [0; N],
      len: HEADER_LEN,
      object_id,
      opcode,
      err: None,
    }
  }

  fn fail(&mut self, e: MessageError) {
    self.err.get_or_insert(e);
  }

  fn reserve(&mut self, n: usize) -> Option<&mut [u8]> {
    if self.err.is_some() {
      return None;
    }

    let Some(end) = self.len.checked_add(n) else {
      self.fail(MessageError::Overflow);
      return None;
    };

    if end > N {
      self.fail(MessageError::Overflow);
      return None;
    }

    let start = core::mem::replace(&mut self.len, end);
    self.buf.get_mut(start..end)
  }

  fn bytes_arg(&mut self, data: &[u8], nul: bool) -> &mut Self {
    // slice len <= isize::MAX, it's fine
    #[allow(clippy::arithmetic_side_effects)]
    let wire_len = data.len() + usize::from(nul);

    let Ok(len32) = u32::try_from(wire_len) else {
      self.fail(MessageError::Overflow);
      return self;
    };

    let Ok(padded) = pad4(wire_len) else {
      self.fail(MessageError::Overflow);
      return self;
    };

    self.u32(len32);

    if let Some(dst) = self.reserve(padded)
      && let Some((head, _)) = dst.split_at_mut_checked(data.len())
    {
      head.copy_from_slice(data);
    }

    self
  }

  /// Writes a `u32` to the message.
  pub fn u32(&mut self, v: u32) -> &mut Self {
    if let Some(dst) = self.reserve(4) {
      dst.copy_from_slice(&v.to_ne_bytes());
    }
    self
  }

  /// Writes a `i32` to the message.
  pub fn i32(&mut self, v: i32) -> &mut Self {
    self.u32(v.cast_unsigned())
  }

  /// Writes a `fixed` to the message.
  pub fn fixed(&mut self, v: Fixed) -> &mut Self {
    self.i32(v.0)
  }

  /// Writes an `array` to the message.
  pub fn array(&mut self, data: &[u8]) -> &mut Self {
    self.bytes_arg(data, false)
  }

  /// Writes a `string` to the message.
  pub fn str(&mut self, data: &str) -> &mut Self {
    if data.as_bytes().contains(&0) {
      self.fail(MessageError::BadString);
      return self;
    }
    self.bytes_arg(data.as_bytes(), true)
  }

  /// Writes a `CStr` to the message.
  pub fn cstr(&mut self, data: &CStr) -> &mut Self {
    self.bytes_arg(data.to_bytes(), true)
  }

  /// Writes a "null string" `string` to the message.
  pub fn null_str(&mut self) -> &mut Self {
    self.u32(0)
  }

  /// Writes a `string` to the message if `data` is `Some`, or a "null string" `string` if it is
  /// `None`.
  pub fn opt_str(&mut self, data: Option<&str>) -> &mut Self {
    let Some(data) = data else {
      return self.null_str();
    };
    self.str(data)
  }

  /// Finish writing the message. Returns the message as a slice, or the error caught thus far (if
  /// any).
  pub fn finish(&mut self) -> Result<&[u8], MessageError> {
    if let Some(e) = self.err {
      return Err(e);
    }

    let size = u16::try_from(self.len).map_err(|_| MessageError::Overflow)?;
    let header = Header {
      object_id: self.object_id,
      opcode: self.opcode,
      size,
    };

    if let Some(h) = self.buf.first_chunk_mut::<HEADER_LEN>() {
      *h = header.encode();
    }

    self.buf.get(..self.len).ok_or(MessageError::Overflow)
  }
}

use crate::error::{ProtocolError, WireError};
use crate::protocols::wl_display::{self, DISPLAY_ID};
use crate::transport::{Connection, Ctx};
use crate::wire::Message;

/// Implement to receive protocol events once the registry crawl is done.
///
/// `msg` contains the connection's borrowed receive buffer. Read through it using
/// ['Message::args'].
///
/// `cx` allows sending requests, allocating ids and taking received FDs while
/// `msg` is borrowed.
pub trait EventHandler {
  fn handle_event(&mut self, cx: &mut Ctx<'_>, msg: Message<'_>) -> Result<(), WireError>;
}

pub(crate) fn check_display_err(msg: &Message<'_>) -> Result<(), WireError> {
  if msg.header.object_id == DISPLAY_ID && msg.header.opcode == wl_display::event::ERROR {
    Err(WireError::Protocol(ProtocolError::parse(&msg)?))
  } else {
    Ok(())
  }
}

/// Dispatch all buffered message without blocking. Returns number of messages dispatched.
pub fn dispatch_pending<const N: usize, H: EventHandler>(
  conn: &mut Connection<N>,
  handler: &mut H,
) -> Result<usize, WireError> {
  let (rx, mut cx) = conn.split();
  let mut count = 0;
  while let Some(msg) = rx.next_message()? {
    check_display_err(&msg)?;
    handler.handle_event(&mut cx, msg)?;
    count += 1;
  }

  Ok(count)
}

/// Block until at least one message has been dispatched. Messages already buffered are dispatched
/// first.
pub fn dispatch_once<const N: usize, H: EventHandler>(
  conn: &mut Connection<N>,
  handler: &mut H,
) -> Result<(), WireError> {
  loop {
    if dispatch_pending(conn, handler)? > 0 {
      return Ok(());
    }
    conn.fill()?;
  }
}

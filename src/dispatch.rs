use crate::error::{ProtocolError, WireError};
use crate::protocols::wl_callback;
use crate::protocols::wl_display::{self, DISPLAY_ID};
use crate::transport::{Connection, Ctx};
use crate::wire::{Message, Writer};

/// Implement to receive protocol events once the registry crawl is done.
///
/// `msg` contains the connection's borrowed receive buffer. Read through it using
/// [`Message::args`].
///
/// `cx` allows sending requests, allocating ids and taking received FDs while `msg` is borrowed.
pub trait EventHandler {
  fn handle_event(&mut self, cx: &mut Ctx<'_>, msg: Message<'_>) -> Result<(), WireError>;
}

/// Handle events addressed to `wl_display` itself.
pub(crate) fn handle_display_event(cx: &mut Ctx<'_>, msg: &Message<'_>) -> Result<bool, WireError> {
  if msg.header.object_id != DISPLAY_ID {
    return Ok(false);
  }
  match msg.header.opcode {
    wl_display::event::ERROR => Err(WireError::Protocol(ProtocolError::parse(msg)?)),
    wl_display::event::DELETE_ID => {
      cx.release_id(msg.args().u32()?);
      Ok(true)
    }
    _ => Ok(false),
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
    if handle_display_event(&mut cx, &msg)? {
      continue;
    }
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

/// Send a `wl_display::sync` and dispatch events until the compositor answers it.
///
/// Once this returns, the compositor will have handled every request sent before the call. Any
/// events generated will have been passed to `handler`. This can be used to learn whether a request
/// was accepted or an intial burst of events has ended, for example.
///
/// Events buffered after the answer stay queued for the next dispatch call.
pub fn roundtrip<const N: usize, H: EventHandler>(
  conn: &mut Connection<N>,
  handler: &mut H,
) -> Result<(), WireError> {
  let callback_id = conn.alloc_id()?;
  let mut w = Writer::<12>::new(DISPLAY_ID, wl_display::request::SYNC);
  w.u32(callback_id);
  conn.send(w.finish()?, &[])?;

  loop {
    {
      let (rx, mut cx) = conn.split();
      while let Some(msg) = rx.next_message()? {
        if handle_display_event(&mut cx, &msg)? {
          continue;
        }
        if msg.header.object_id == callback_id && msg.header.opcode == wl_callback::event::DONE {
          return Ok(());
        }
        handler.handle_event(&mut cx, msg)?;
      }
    }
    conn.fill()?;
  }
}

//! Methods related to dispatching events back to the client.
//!
//! These methods all relate to receiving events from the server. The primary (and only) interface
//! for event handling is the [`EventHandler`] trait, with its [`EventHandler::handle_event`]
//! method.
//!
//! The other three methods: [`dispatch_once`], [`dispatch_pending`] and [`roundtrip`] all receive
//! raw events from the server as [`Message`]s that are then passed to the handler implementation.
//! Refer to their documentation for more information on their specifics.
//!
//! An example implementation for a daemon involves simply calling [`dispatch_once`] in a loop,
//! with the logic of your program being in your handler implementation. Check if there was an
//! `Event` (protocol specific) and match on the variants.

use crate::error::{ProtocolError, WireError};
use crate::object::DISPLAY_ID;
use crate::protocols::wl_callback::Event as CallbackEvent;
use crate::protocols::wl_display::{Event, Requests};
use crate::transport::{Buffer, Connection, Ctx};
use crate::wire::Message;

/// Implement to receive protocol events once the registry crawl is done.
pub trait EventHandler {
  /// Handle events received from the compositor. This method is called
  ///
  /// `msg` contains the connection's borrowed receive buffer. Read it using [`Message::args`].
  ///
  /// `cx` allows sending requests, allocating ids and taking received FDs while `msg` is borrowed.
  #[allow(clippy::missing_errors_doc)]
  fn handle_event<T: Buffer>(
    &mut self,
    cx: &mut Ctx<'_, T>,
    msg: Message<'_>,
  ) -> Result<(), WireError>;
}

/// Handle events addressed to `wl_display` itself.
pub(crate) fn handle_display_event<T: Buffer>(
  cx: &mut Ctx<'_, T>,
  msg: &Message<'_>,
) -> Result<bool, WireError> {
  if msg.header.object_id != DISPLAY_ID.raw() {
    return Ok(false);
  }
  let Some(event) = Event::parse(msg, cx)? else {
    return Ok(false);
  };

  match event {
    Event::Error { .. } => Err(WireError::Protocol(ProtocolError::parse(msg)?)),
    Event::DeleteId { id } => {
      cx.release_id(id);
      Ok(true)
    }
  }
}

/// Dispatch all buffered message without blocking. Returns number of messages dispatched.
///
/// This doesn't read the socket, and it doesn't send queued requests either. Call
/// [`Connection::flush`] before you wait on the socket yourself.
///
/// # Errors
///
/// This function can error if the event dispatch fails, if the message received is malformed or too
/// large, or if the Fd queue is full.
pub fn dispatch_pending<T: Buffer, R: Buffer, H: EventHandler>(
  conn: &mut Connection<T, R>,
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
/// first. Queued requests are sent before it waits.
///
/// # Errors
///
/// This function can error if the event dispatch fails, if the message received is malformed or too
/// large, or if the Fd queue is full.
pub fn dispatch_once<T: Buffer, R: Buffer, H: EventHandler>(
  conn: &mut Connection<T, R>,
  handler: &mut H,
) -> Result<(), WireError> {
  loop {
    if dispatch_pending(conn, handler)? > 0 {
      return Ok(());
    }
    conn.fill()?;
  }
}

/// Send a `wl_display::sync` request and dispatch events until the compositor answers it.
///
/// Once this returns, the compositor will have handled every request sent before the call. Any
/// events generated will have been passed to `handler`. Events buffered after the answer stay
/// queued for the next dispatch call.
///
/// This can be used to learn whether a request was accepted or an intial burst of events has ended,
/// for example.
///
/// # Errors
///
/// Returns an error if sending the `wl_display::sync` request fails, filling the protocol's Fd
/// queue fails, or the event handler returns an error.
pub fn roundtrip<T: Buffer, R: Buffer, H: EventHandler>(
  conn: &mut Connection<T, R>,
  handler: &mut H,
) -> Result<(), WireError> {
  let (_, mut cx) = conn.split();
  let callback = cx.display().sync(&mut cx)?;

  loop {
    {
      let (rx, mut cx) = conn.split();
      while let Some(msg) = rx.next_message()? {
        if handle_display_event(&mut cx, &msg)? {
          continue;
        }
        if msg.header.object_id == callback.raw()
          && let Some(CallbackEvent::Done { .. }) = CallbackEvent::parse(&msg, &mut cx)?
        {
          return Ok(());
        }
        handler.handle_event(&mut cx, msg)?;
      }
    }
    conn.fill()?;
  }
}

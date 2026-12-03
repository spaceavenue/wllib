use crate::dispatch::{EventHandler, handle_display_event};
use crate::error::WireError;
use crate::object::{DISPLAY_ID, Id, Interface, REGISTRY_ID, SYNC_CALLBACK_ID};
use crate::protocols::{wl_callback, wl_display, wl_registry};
use crate::transport::{Connection, Ctx};
use crate::wire::Writer;

/// Implement to receive each advertised global during [`crawl`].
/// Example implementation: match on `interface` and call [`Connection::alloc_id()`] and [`bind`] to
/// claim the ones you want.
pub trait GlobalHandler {
  fn on_global(
    &mut self,
    cx: &mut Ctx<'_>,
    name: u32,
    interface: &str,
    version: u32,
  ) -> Result<(), WireError>;
}

/// Binds and send a `wl_registry::bind(name, interface, version, new_id)` request for a typed
/// object implementing [`Interface`].
///
/// # Errors
///
/// This function can error if allocating an ID or the bind call fails.
pub fn bind_typed<I: Interface>(
  cx: &mut Ctx<'_>,
  name: u32,
  advertised: u32,
  wanted: u32,
) -> Result<(Id<I>, u32), WireError> {
  let version = clamp_version(wanted, advertised).min(I::VERSION);
  let id = Id::from_raw(cx.alloc()?);
  bind(cx, name, I::NAME, version, id.raw())?;
  Ok((id, version))
}

/// Build and send a `wl_registry::bind(name, interface, version, new_id)` request.
///
/// `version` should already be clamped to what the compositor advertised — see
/// [`clamp_version`].
pub fn bind(
  cx: &Ctx<'_>,
  name: u32,
  interface: &str,
  version: u32,
  new_id: u32,
) -> Result<(), WireError> {
  let mut w = Writer::<128>::new(REGISTRY_ID, wl_registry::request::BIND);
  w.u32(name).str(interface).u32(version).u32(new_id);
  cx.send(w.finish()?, &[])
}

/// Clamp a desired bind version down to what the compositor advertised.
#[must_use]
pub fn clamp_version(wanted: u32, advertised: u32) -> u32 {
  wanted.min(advertised)
}

/// Crawl the registry to receive globals advertised by the compositor.
/// Globals are sent to `[GlobalHandler::on_global]`.
/// Any interleaved events are sent to `[EventHandler::handle_event]`.
pub fn crawl<const N: usize, H: GlobalHandler + EventHandler>(
  conn: &mut Connection<N>,
  handler: &mut H,
) -> Result<(), WireError> {
  // create registry object with id 2
  let mut w = Writer::<16>::new(DISPLAY_ID, wl_display::request::GET_REGISTRY);
  w.u32(REGISTRY_ID);
  conn.send(w.finish()?, &[])?;

  // sync call to make sure registry globals are sent
  let mut w = Writer::<16>::new(DISPLAY_ID, wl_display::request::SYNC);
  w.u32(SYNC_CALLBACK_ID);
  conn.send(w.finish()?, &[])?;

  // iterate over all protocol messages received in this packet.
  loop {
    {
      let (rx, mut cx) = conn.split();
      while let Some(msg) = rx.next_message()? {
        if handle_display_event(&mut cx, &msg)? {
          continue;
        }
        let h = msg.header;
        if h.object_id == REGISTRY_ID && h.opcode == wl_registry::event::GLOBAL {
          let mut r = msg.args();
          let name = r.u32()?;
          let interface = r.str()?;
          let version = r.u32()?;
          r.finish()?;

          handler.on_global(&mut cx, name, interface, version)?;
        } else if h.object_id == SYNC_CALLBACK_ID && h.opcode == wl_callback::event::DONE {
          return Ok(());
        } else {
          // any other event can show up here interleaved with registry/sync traffic. forward it to
          // the `EventHandler` the caller already defines for dispatch.
          handler.handle_event(&mut cx, msg)?;
        }
      }
    }
    conn.fill()?;
  }
}

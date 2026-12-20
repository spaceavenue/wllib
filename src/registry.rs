//! Methods related to `wl_registry` requests and events handling.
//!
//! `wl_registry` serves as the interface for registering "global" Ids for objects with the server.
//! Only once an Id is registered can we actually start doing things with an object, like sending
//! requests and receiving events.
//!
//! This module sees to it that said Ids are allocated properly and returned to the user. The core
//! means of doing this are [`GlobalHandler`] trait by implementing its
//! [`GlobalHandler::on_global`] method, and the [`bind`] and [`bind_typed`] methods which do the
//! actual object Id binding.
//!
//! The difference between the two bind methods is that [`bind`] operates on "raw" Ids, which are
//! just u32 values. They were used in v0.1.0 of this library and have been largely superseded by
//! the "typed" [`Id`]s that [`bind_typed`] operated on that are generated programatically at
//! compile time. It is recommended you use the new API, but we won't judge.

use crate::dispatch::{EventHandler, roundtrip};
use crate::error::WireError;
use crate::object::{Id, Interface};
use crate::protocols::wl_registry;
use crate::protocols::wl_registry::{Event, WlRegistry};
use crate::transport::{Buffer, Connection, Ctx};
use crate::wire::Writer;

/// Implement to receive each advertised global during [`crawl`].
pub trait GlobalHandler {
  /// Receive advertised global objects after a `wl_registry::crawl`. See [`crawl`] to send the
  /// request itself.
  ///
  /// Example implementation: match on `interface` and call [`bind_typed`] to claim the ones you
  /// want.
  #[allow(clippy::missing_errors_doc)]
  fn on_global<T: Buffer>(
    &mut self,
    cx: &mut Ctx<'_, T>,
    name: u32,
    interface: &str,
    version: u32,
  ) -> Result<(), WireError>;
}

/// Binds and send a `wl_registry::bind` request for a typed object implementing [`Interface`].
///
/// The version used to actually bind the object is also returned in case version-specific behaviour
/// is desired.
///
/// # Errors
///
/// Returns an error if allocating an Id or the `wl_registry::bind` request fails.
pub fn bind_typed<I: Interface, T: Buffer>(
  cx: &mut Ctx<'_, T>,
  registry: Id<WlRegistry>,
  name: u32,
  advertised: u32,
  wanted: u32,
) -> Result<(Id<I>, u32), WireError> {
  let version = wanted.min(advertised).min(I::VERSION);
  let id = Id::from_raw(cx.alloc()?);
  bind(cx, registry, name, I::NAME, version, id.raw())?;
  Ok((id, version))
}

/// Build and send a `wl_registry::bind` request.
///
/// `version` should already be clamped to what the compositor advertised. See
/// [`clamp_version`].
///
/// # Errors
///
/// This function can error if the `wl_registry::bind` request fails.
pub fn bind<T: Buffer>(
  cx: &mut Ctx<'_, T>,
  registry: Id<WlRegistry>,
  name: u32,
  interface: &str,
  version: u32,
  new_id: u32,
) -> Result<(), WireError> {
  cx.send_with(128, &[], |w| {
    Writer::new(w, registry.raw(), wl_registry::request::BIND)
      .u32(name)
      .str(interface)
      .u32(version)
      .u32(new_id)
      .finish()
  })
}

/// Clamp a desired bind version down to what the compositor advertised.
#[must_use]
pub fn clamp_version(wanted: u32, advertised: u32) -> u32 {
  wanted.min(advertised)
}

struct CrawlAdapter<'a, T> {
  inner: &'a mut T,
  registry: Id<WlRegistry>,
}

impl<H: GlobalHandler + EventHandler> EventHandler for CrawlAdapter<'_, H> {
  fn handle_event<T: Buffer>(
    &mut self,
    cx: &mut Ctx<'_, T>,
    msg: crate::wire::Message<'_>,
  ) -> Result<(), WireError> {
    if msg.header.object_id == self.registry.raw()
      && let Some(Event::Global {
        name,
        interface,
        version,
      }) = Event::parse(&msg, cx)?
    {
      return self.inner.on_global(cx, name, interface, version);
    }
    self.inner.handle_event(cx, msg)
  }
}

/// Crawl the registry to receive globals advertised by the compositor.
///
/// Callers must get the `Id<WlRegistry>` first, using `WlDisplay.get_registry`.
///
/// Globals are sent to `[GlobalHandler::on_global]`. Any interleaved events are sent to
/// `[EventHandler::handle_event]`.
///
/// # Errors
///
/// Returns an error if sending the `wl_display::sync` request fails, filling the protocol's Fd
/// queue fails, or the event handler returns an error.
pub fn crawl<T: Buffer, R: Buffer, H: GlobalHandler + EventHandler>(
  conn: &mut Connection<T, R>,
  registry: Id<WlRegistry>,
  handler: &mut H,
) -> Result<(), WireError> {
  let mut adapter = CrawlAdapter {
    inner: handler,
    registry,
  };
  roundtrip(conn, &mut adapter)
}

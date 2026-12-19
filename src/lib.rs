#![no_std]
#![allow(clippy::result_large_err)]

//! A `no_std`, no alloc client-side Wayland library.
//!
//! Messages are built and parsed in fixed-size buffers. Protocol bindings are generated from the
//! XML at compile time. Nothing here allocates unless you turn on the `alloc` feature.
//!
//! A client usually goes like this:
//!
//! 1. Open the socket with [`Io::connect`](transport::Io::connect) and wrap it in a
//!    [`Connection`](transport::Connection).
//! 2. Ask the display for the registry with
//!    [`get_registry`](protocols::wl_display::Requests::get_registry).
//! 3. Call [`crawl`](registry::crawl). Your [`GlobalHandler`](registry::GlobalHandler) is told
//!    about each global, and you [`bind_typed`](registry::bind_typed) the ones you need.
//! 4. Send requests using the `Requests` trait of each interface.
//! 5. Call [`dispatch_once`](dispatch::dispatch_once) in a loop and handle events in your
//!    [`EventHandler`](dispatch::EventHandler). Use [`roundtrip`](dispatch::roundtrip) when you
//!    need to know that the compositor has processed all events upto this point.
//!
//! See the README for a full written out example of the the above.
//!
//! # Protocols
//!
//! The bindings live in [`protocols`] and are generated from XML at compile time. The core protocol
//! is always active. `stable`, `staging`, `unstable` and `wlr` categories are Cargo features. The
//! last three enable `stable` since they often depend on its interfaces. For your own XML, there's
//! [`protocol!`].
//!
//! # Other features
//!
//! - `alloc` adds `transport::HeapConnection`, a connection whose receive buffer grows as needed
//!   instead of being a fixed array. It needs a global allocator in your binary.
//! - `fmt` implements [`Display`](core::fmt::Display) and [`Error`](core::error::Error) for the
//!   error types, so they work with `write!` and `?` in your own error handling.
//!
//! Neither is on by default.
//!
//! # Errors
//!
//! Most things that fail return a [`WireError`](error::WireError). The message reader and writer
//! in [`wire`] return a [`MessageError`](wire::MessageError) instead.

// generated protocol code calls this crate `::wllib` when it's expanded here too.
extern crate self as wllib;

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod dispatch;
pub mod error;
pub mod object;
pub mod protocols;
pub mod registry;
pub mod transport;
pub mod wire;

pub use bitflags;
/// Expand the XML definition of a Wayland protocol into Rust bindings. Each interface in the
/// XML file definition gets one `pub mod`. See the [`wlgen`] crate for more info.
///
/// # Usage:
/// ```ignore
/// // An XML file the invoking crate provides relative to its Cargo manifest directory:
/// wllib::protocol!("protocols/my-protocol.xml");
/// ```
pub use wlgen::protocol;

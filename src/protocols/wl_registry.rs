//! `wl_registry`.

pub mod request {
  pub const BIND: u16 = 0;
}

pub mod event {
  pub const GLOBAL: u16 = 0;
  pub const GLOBAL_REMOVE: u16 = 1;
}

pub use crate::object::REGISTRY_ID;

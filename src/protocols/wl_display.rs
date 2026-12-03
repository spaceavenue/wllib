//! `wl_display`.

pub mod request {
  pub const SYNC: u16 = 0;
  pub const GET_REGISTRY: u16 = 1;
}

pub mod event {
  pub const ERROR: u16 = 0;
  pub const DELETE_ID: u16 = 1;
}

pub use crate::object::DISPLAY_ID;

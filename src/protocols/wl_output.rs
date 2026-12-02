//! `wl_output`.

pub mod request {
  pub const RELEASE: u16 = 0; // since v3
}

pub mod event {
  pub const GEOMETRY: u16 = 0;
  pub const MODE: u16 = 1;
  pub const DONE: u16 = 2; // since v2
  pub const SCALE: u16 = 3; // since v2
  pub const NAME: u16 = 4; // since v4
  pub const DESCRIPTION: u16 = 5; // since v4
}

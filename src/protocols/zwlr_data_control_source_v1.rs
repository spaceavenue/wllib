//! `zwlr_data_control_source_v1`.

pub mod request {
  pub const OFFER: u16 = 0;
  pub const DESTROY: u16 = 1;
}

pub mod event {
  pub const SEND: u16 = 0;
  pub const CANCELLED: u16 = 1;
}

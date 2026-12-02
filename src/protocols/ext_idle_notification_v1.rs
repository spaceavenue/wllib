//!`ext_idle_notification_v1`.

pub mod request {
  pub const DESTROY: u16 = 0;
}
pub mod event {
  pub const IDLED: u16 = 0;
  pub const RESUMED: u16 = 1;
}

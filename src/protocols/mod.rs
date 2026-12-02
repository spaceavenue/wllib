//! Named opcode constants for every Wayland interface this project speaks, split into
//! `request`/`event` sub-modules.
//!
//! Every constant here was cross-checked against the upstream protocol XML.
//! - core interfaces: <https://github.com/wayland-mirror/wayland> `protocol/wayland.xml`
//! - wlr-* extensions: <https://github.com/swaywm/wlr-protocols>  `unstable/*.xml`
//! - ext-*/xdg-output staging protocols: <https://github.com/wayland-mirror/wayland-protocols>

pub mod ext_idle_notification_v1;
pub mod ext_idle_notifier_v1;
pub mod wl_callback;
pub mod wl_compositor;
pub mod wl_display;
pub mod wl_output;
pub mod wl_registry;
pub mod wl_seat;
pub mod wl_shm;
pub mod wl_shm_pool;
pub mod wl_surface;
pub mod zwlr_data_control_device_v1;
pub mod zwlr_data_control_manager_v1;
pub mod zwlr_data_control_offer_v1;
pub mod zwlr_data_control_source_v1;
pub mod zwlr_gamma_control_manager_v1;
pub mod zwlr_gamma_control_v1;
pub mod zwlr_layer_shell_v1;
pub mod zwlr_layer_surface_v1;
pub mod zxdg_output_manager_v1;
pub mod zxdg_output_v1;

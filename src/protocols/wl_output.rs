//! `wl_output`: a compositor output region (a monitor). Reports its geometry, modes and scale.

use crate::error::WireError;
use crate::object::{Id, Interface};
use crate::transport::Ctx;
use crate::wire::{Message, Writer};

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

/// Flags of the `mode` event's `flags` bitfield.
pub mod mode {
  /// Current mode of the output.
  pub const CURRENT: u32 = 1;
  /// Preferred mode of the output.
  pub const PREFERRED: u32 = 2;
}

/// Marker type for `wl_output` objects, used as `Id<WlOutput>`.
pub struct WlOutput;

impl Interface for WlOutput {
  const NAME: &'static str = "wl_output";
  const VERSION: u32 = 4;
}

impl Id<WlOutput> {
  /// Destructor. Tells the compositor the client is done with this output. Needs version >= 3.
  pub fn release(self, cx: &mut Ctx<'_>) -> Result<(), WireError> {
    let mut w = Writer::<8>::new(self.raw(), request::RELEASE);
    cx.send(w.finish()?, &[])
  }
}

/// An event sent by the compositor on a `wl_output`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
  /// Static properties of the output. Sent on bind, and again whenever they change.
  /// The state described here is only applied once `Done` arrives.
  Geometry {
    /// X position within the global compositor space.
    x: i32,
    /// Y position within the global compositor space.
    y: i32,
    /// Width of the output in millimeters.
    physical_width: i32,
    /// Height of the output in millimeters.
    physical_height: i32,
    /// Subpixel orientation of the output.
    subpixel: Subpixel,
    /// Textual description of the manufacturer.
    make: &'a str,
    /// Textual description of the model.
    model: &'a str,
    /// Transformation applied to buffer contents during presentation.
    transform: Transform,
  },
  /// Advertises a mode of the output. Sent once per mode, `flags` marks the current/preferred one.
  Mode {
    /// Bitfield of `mode::CURRENT` and `mode::PREFERRED`.
    flags: u32,
    /// Width of the mode in hardware units.
    width: i32,
    /// Height of the mode in hardware units.
    height: i32,
    /// Vertical refresh rate in mHz.
    refresh: i32,
  },
  /// All properties of the output have been sent. Since version 2.
  Done,
  /// Scaling factor of the output, an integer. Since version 2.
  Scale {
    /// Scaling factor.
    factor: i32,
  },
  /// Name of the output, such as `DP-1`, stable for the output's lifetime. Since version 4.
  Name(&'a str),
  /// Human-readable description of the output. Since version 4.
  Description(&'a str),
}

impl<'a> Event<'a> {
  /// Decodes a `wl_output` event. Returns `Ok(None)` for an unknown opcode in this version.
  pub fn parse(msg: &Message<'a>, _cx: &mut Ctx<'_>) -> Result<Option<Event<'a>>, WireError> {
    let mut r = msg.args();
    match msg.header.opcode {
      event::GEOMETRY => {
        let event = Some(Self::Geometry {
          x: r.i32()?,
          y: r.i32()?,
          physical_width: r.i32()?,
          physical_height: r.i32()?,
          subpixel: Subpixel::from_raw(r.u32()?),
          make: r.str()?,
          model: r.str()?,
          transform: Transform::from_raw(r.u32()?),
        });
        r.finish()?;
        Ok(event)
      }
      event::MODE => {
        let event = Some(Self::Mode {
          flags: r.u32()?,
          width: r.i32()?,
          height: r.i32()?,
          refresh: r.i32()?,
        });
        r.finish()?;
        Ok(event)
      }
      event::DONE => {
        r.finish()?;
        Ok(Some(Self::Done))
      }
      event::SCALE => {
        let factor = r.i32()?;
        r.finish()?;
        Ok(Some(Self::Scale { factor }))
      }
      event::NAME => {
        let str = r.str()?;
        r.finish()?;
        Ok(Some(Self::Name(str)))
      }
      event::DESCRIPTION => {
        let str = r.str()?;
        r.finish()?;
        Ok(Some(Self::Description(str)))
      }
      _ => Ok(None),
    }
  }
}

/// Subpixel geometry of the output.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subpixel {
  /// Unknown geometry.
  #[default]
  Unknown = 0,
  /// No geometry.
  None = 1,
  /// Horizontal RGB.
  HorizontalRgb = 2,
  /// Horizontal BGR.
  HorizontalBgr = 3,
  /// Vertical RGB.
  VerticalRgb = 4,
  /// Vertical BGR.
  VerticalBgr = 5,
}

impl Subpixel {
  /// Converts a wire value.
  pub const fn from_raw(raw: u32) -> Self {
    match raw {
      0 => Self::Unknown,
      1 => Self::None,
      2 => Self::HorizontalRgb,
      3 => Self::HorizontalBgr,
      4 => Self::VerticalRgb,
      5 => Self::VerticalBgr,
      _ => Self::Unknown,
    }
  }
}

/// Transformation applied to buffer contents when presented on the output.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transform {
  /// No transform.
  #[default]
  Normal = 0,
  /// 90 degrees counter-clockwise.
  _90 = 1,
  /// 180 degrees counter-clockwise.
  _180 = 2,
  /// 270 degrees counter-clockwise.
  _270 = 3,
  /// 180 degree flip around a vertical axis.
  Flipped = 4,
  /// Flip and rotate 90 degrees counter-clockwise.
  Flipped90 = 5,
  /// Flip and rotate 180 degrees counter-clockwise.
  Flipped180 = 6,
  /// Flip and rotate 270 degrees counter-clockwise.
  Flipped270 = 7,
  /// An unknown value that is not part of the protocol.
  Unknown,
}

impl Transform {
  /// Converts a wire value.
  pub const fn from_raw(raw: u32) -> Self {
    match raw {
      0 => Self::Normal,
      1 => Self::_90,
      2 => Self::_180,
      3 => Self::_270,
      4 => Self::Flipped,
      5 => Self::Flipped90,
      6 => Self::Flipped180,
      7 => Self::Flipped270,
      _ => Self::Unknown,
    }
  }
}

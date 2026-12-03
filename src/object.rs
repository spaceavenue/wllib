use core::fmt::Debug;
use core::hash::Hash;
use core::marker::PhantomData;

/// The well-known, fixed ID for the `wl_display` object.
pub const DISPLAY_ID: u32 = 1;
/// The well-known, fixed ID for the `wl_registry` object.
pub const REGISTRY_ID: u32 = 2;
/// The well-known, fixed ID for the `wl_callback` object.
pub const SYNC_CALLBACK_ID: u32 = 3;

/// Defines a Wayland protocol interface.
pub trait Interface {
  /// The name of the Interface.
  const NAME: &'static str;
  /// The maximum documented version of the interface.
  const VERSION: u32;
}

/// An object ID.
#[repr(transparent)]
pub struct Id<I> {
  id: u32,
  _data: PhantomData<fn() -> I>,
}

impl<I> Id<I> {
  /// Returns the raw id.
  pub const fn raw(self) -> u32 {
    self.id
  }

  /// Get the underlying id. Returns `0` if `id == None`.
  pub const fn option_raw(id: Option<Id<I>>) -> u32 {
    let Some(id) = id else {
      return 0;
    };
    id.id
  }

  /// Create a new object id from a raw `id`.
  pub const fn from_raw(id: u32) -> Self {
    Self {
      id,
      _data: PhantomData,
    }
  }

  /// Create a new object id from a raw `id`. Returns `None` if `id == 0`.
  pub const fn try_from_raw(id: u32) -> Option<Id<I>> {
    if id == 0 {
      return None;
    }
    Some(Self {
      id,
      _data: PhantomData,
    })
  }
}

impl<I> From<Id<I>> for u32 {
  fn from(id: Id<I>) -> Self {
    id.id
  }
}

impl<I> Clone for Id<I> {
  fn clone(&self) -> Self {
    *self
  }
}

impl<I> Copy for Id<I> {}

impl<I> PartialEq for Id<I> {
  fn eq(&self, other: &Self) -> bool {
    self.id == other.id
  }
}

impl<I> Eq for Id<I> {}

impl<I> Debug for Id<I> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("Id").field("id", &self.id).finish()
  }
}

impl<I> Hash for Id<I> {
  fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
    self.id.hash(state);
    self._data.hash(state);
  }
}

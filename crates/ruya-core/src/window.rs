//! Windows as the core sees them: an opaque id (an `HWND` on Windows).

use serde::{Deserialize, Serialize};

/// A top-level window, as an opaque id (C#: `nint` handle). 0 is "none".
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WindowId(pub isize);

impl WindowId {
    pub const NONE: WindowId = WindowId(0);

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

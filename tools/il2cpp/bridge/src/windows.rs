//! Backwards-compatible Windows API facade. Runtime logic is shared with Android.
pub use crate::runtime::*;
#[cfg(any(windows, target_os = "android"))]
#[allow(unused_imports)]
pub(crate) use crate::runtime::{lua, tcp};

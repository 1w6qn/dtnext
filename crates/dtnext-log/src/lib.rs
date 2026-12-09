//! Shared diagnostic logging. Gameplay WAL, captures, progress protocols and CLI
//! results are separate data streams and must not be sent through this module.
mod config;
mod record;

pub use config::{Color, Config, Console, Format};
pub use record::{level, sanitize, strip_controls, tail, Level, Record, REDACTED};

#[cfg(feature = "runtime")]
mod runtime;
#[cfg(feature = "runtime")]
mod sink;
#[cfg(feature = "runtime")]
pub use runtime::{cli, diagnostic, init, report_error, validate_config, Guard};
#[cfg(feature = "runtime")]
pub use tracing::{debug, error, info, trace, warn};
#[cfg(feature = "runtime")]
pub use sink::Appender;

#[cfg(feature = "runtime")]
#[macro_export]
macro_rules! diagnostic {
    ($($arg:tt)*) => {
        {
            let message = $crate::sanitize(&format!($($arg)*));
            match $crate::level(&message) {
                Some($crate::Level::Error) => $crate::error!(target: module_path!(), "{message}"),
                Some($crate::Level::Warn) => $crate::warn!(target: module_path!(), "{message}"),
                Some($crate::Level::Debug) => $crate::debug!(target: module_path!(), "{message}"),
                Some($crate::Level::Trace) => $crate::trace!(target: module_path!(), "{message}"),
                _ => $crate::info!(target: module_path!(), "{message}"),
            }
        }
    };
}
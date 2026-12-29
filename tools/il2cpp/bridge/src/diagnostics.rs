use std::sync::{Mutex, OnceLock};
use dtnext_log::{Appender, Config, Level};

static FILE: Mutex<Option<Appender>> = Mutex::new(None);
static FAILED: OnceLock<()> = OnceLock::new();

pub(crate) fn log(target: &str, message: &str) {
    let message = dtnext_log::sanitize(message);
    let result = (|| -> std::io::Result<()> {
        let mut state = FILE.lock().unwrap_or_else(|error| error.into_inner());
        if state.is_none() {
            #[cfg(target_os = "android")]
            let directory = crate::android::data_dir().join("logs");
            #[cfg(not(target_os = "android"))]
            let directory = std::env::current_exe()?
                .parent()
                .ok_or_else(|| std::io::Error::other("host directory unavailable"))?
                .join("dtnext-recordings/logs");
            let config = Config {
                file: Some(directory.join(format!("bridge-{}.log", std::process::id()))),
                ..Default::default()
            };
            *state = Some(Appender::new(&config, "bridge")?);
        }
        state.as_mut().unwrap().write(
            dtnext_log::level(&message).unwrap_or(Level::Info),
            target,
            &message,
        )
    })();
    if let Err(error) = result {
        if FAILED.set(()).is_ok() {
            dtnext_log::report_error("bridge-log", &error);
        }
    }
    #[cfg(target_os = "android")]
    crate::android::log(&message);
}

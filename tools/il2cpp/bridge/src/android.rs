//! Explicit Android client bootstrap. Loading the library alone does not start it.
//!
//! The embedding application supplies its private files directory. No Android
//! process name, package id, account data or writable system path is guessed.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 18791;

pub fn validate_port(port: u16) -> Result<()> {
    if port < 1024 {
        bail!("Android bridge port must be in 1024..=65535");
    }
    Ok(())
}

pub fn validate_token(token: &str) -> Result<()> {
    if !(32..=256).contains(&token.len())
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        bail!("Bridge token must contain 32..=256 ASCII letters, digits, '-' or '_'");
    }
    Ok(())
}

/// Resolve an explicit application files directory before any worker starts.
pub fn resolve_data_dir(files: &Path) -> Result<PathBuf> {
    if !files.is_absolute() {
        bail!("Android files directory must be absolute");
    }
    let files = files
        .canonicalize()
        .context("Resolve application files directory")?;
    if !files.is_dir() || files.parent().is_none() {
        bail!("Android files directory must be an existing non-root directory");
    }
    let directory = files.join("dtnext");
    if let Ok(meta) = directory.symlink_metadata() {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            bail!("Android bridge data path must be a real directory");
        }
    }
    Ok(directory)
}

/// Capabilities describe implementations, not completion of an in-game test.
pub fn capabilities() -> Value {
    json!({
        "platform": std::env::consts::OS,
        "architecture": std::env::consts::ARCH,
        "nativeRuntime": cfg!(any(windows, target_os = "android")),
        "luaPlugins": cfg!(any(windows, target_os = "android")),
        "touchOverlay": cfg!(target_os = "android"),
        "keyboardShortcuts": cfg!(windows),
        "nativeTcpCapture": cfg!(windows),
        "nativeHgsdkCapture": cfg!(windows),
        "nativeStringReplacement": cfg!(windows),
        "maaOnlineImport": cfg!(windows),
        "authenticatedTcp": true,
    })
}

pub fn startup_status() -> Value {
    #[cfg(target_os = "android")]
    {
        status()
    }
    #[cfg(not(target_os = "android"))]
    {
        Value::Null
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;
    use crate::{host::Host, ops::Bridge, runtime::RuntimeHost};
    use std::ffi::{c_char, CStr, CString};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    struct Config {
        directory: PathBuf,
        endpoint: String,
        token: String,
    }
    static CONFIG: OnceLock<Config> = OnceLock::new();
    static STATE: Mutex<Value> = Mutex::new(Value::Null);
    static START: Mutex<()> = Mutex::new(());

    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(priority: i32, tag: *const c_char, text: *const c_char) -> i32;
    }
    extern "C" {
        fn geteuid() -> u32;
    }

    pub fn log(text: &str) {
        // Never pass arbitrary content as a printf format string.
        if let Ok(text) = CString::new(dtnext_log::sanitize(text)) {
            unsafe {
                __android_log_write(4, b"DTNextBridge\0".as_ptr().cast(), text.as_ptr());
            }
        }
    }

    pub fn data_dir() -> PathBuf {
        CONFIG
            .get()
            .expect("Android bridge must be started with an application files directory")
            .directory
            .clone()
    }

    fn set_state(phase: &str, error: Option<String>) {
        let config = CONFIG.get();
        *STATE.lock().unwrap_or_else(|p| p.into_inner()) = json!({
            "phase": phase,
            "endpoint": config.map(|c| c.endpoint.as_str()),
            "dataDir": config.map(|c| c.directory.to_string_lossy().into_owned()),
            "error": error,
        });
    }

    pub fn status() -> Value {
        let state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        if state.is_null() {
            json!({"phase":"stopped"})
        } else {
            state.clone()
        }
    }

    fn private_directory(path: &Path) -> Result<()> {
        if !path.exists() {
            std::fs::DirBuilder::new().mode(0o700).create(path)?;
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_dir() || meta.file_type().is_symlink() || meta.uid() != unsafe { geteuid() } {
            bail!("Bridge directory must be owned by the application uid");
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }

    fn token(directory: &Path, supplied: Option<&str>) -> Result<String> {
        let path = directory.join("bridge-token");
        if let Ok(meta) = path.symlink_metadata() {
            if !meta.is_file()
                || meta.file_type().is_symlink()
                || meta.uid() != unsafe { geteuid() }
                || meta.len() > 256
                || meta.permissions().mode() & 0o077 != 0
            {
                bail!(
                    "Existing bridge-token must be a private regular file owned by the application"
                );
            }
            let value = std::fs::read_to_string(&path)?;
            validate_token(&value)?;
            if supplied.is_some_and(|candidate| candidate != value) {
                bail!("A different bridge token already exists; restart with the stored token");
            }
            return Ok(value);
        }
        let value = match supplied {
            Some(value) => {
                validate_token(value)?;
                value.to_owned()
            }
            None => {
                let mut bytes = [0u8; 32];
                std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
                crate::ops::hex_encode(&bytes)
            }
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let pending = directory.join(format!(".bridge-token-{}-{stamp}", std::process::id()));
        let persist = (|| -> Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&pending)?;
            file.write_all(value.as_bytes())?;
            file.sync_all()?;
            // Atomic, no-replace publication. Failed writes never leave a partial
            // credential at the authoritative path, nor overwrite an existing one.
            std::fs::hard_link(&pending, &path).context("Publish private bridge token")?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&pending);
        persist?;
        Ok(value)
    }

    pub fn start(files: &Path, port: u16, supplied_token: Option<&str>) -> Result<()> {
        let _guard = START.lock().unwrap_or_else(|p| p.into_inner());
        validate_port(port)?;
        if let Some(value) = supplied_token {
            validate_token(value)?;
        }
        let directory = resolve_data_dir(files)?;
        let endpoint = format!("tcp://127.0.0.1:{port}");
        if let Some(config) = CONFIG.get() {
            if config.directory != directory
                || config.endpoint != endpoint
                || supplied_token.is_some_and(|value| value != config.token)
            {
                bail!(
                    "Android bridge is already configured for a different directory, port or token"
                );
            }
            if status()["phase"] != "error" {
                return Ok(());
            }
        } else {
            private_directory(&directory)?;
            let value = token(&directory, supplied_token)?;
            CONFIG
                .set(Config {
                    directory,
                    endpoint,
                    token: value,
                })
                .map_err(|_| anyhow::anyhow!("Android bridge configuration raced"))?;
        }
        set_state("waiting-for-runtime", None);
        let result = std::thread::Builder::new()
            .name("dtnext-android".into())
            .spawn(|| {
                if let Err(error) = run() {
                    log(&format!("Android bridge failed: {error:#}"));
                    set_state("error", Some(format!("{error:#}")));
                }
            });
        if let Err(error) = result {
            set_state("error", Some(error.to_string()));
            return Err(error.into());
        }
        Ok(())
    }

    fn run() -> Result<()> {
        let started = Instant::now();
        let host = loop {
            match RuntimeHost::attach() {
                Ok(host) if host.info().domain_ready => break host,
                Ok(_) | Err(_) if started.elapsed() < Duration::from_secs(120) => {
                    std::thread::sleep(Duration::from_millis(500))
                }
                Ok(_) => bail!("IL2CPP domain did not become ready within 120 seconds"),
                Err(error) => return Err(error.context("Attach Android IL2CPP runtime")),
            }
        };
        let config = CONFIG
            .get()
            .context("Android bridge configuration missing")?;
        let listener = std::net::TcpListener::bind(config.endpoint.trim_start_matches("tcp://"))?;
        crate::android_native::loaded_module("libdobby.so")
            .context("Preload libdobby.so before starting the bridge")?;
        crate::plugin::start_default();
        set_state("serving", None);
        log("Android bridge attached; authenticated loopback endpoint is ready");
        crate::pipe::serve_tcp_listener_authenticated(
            Bridge::new(host),
            listener,
            u64::MAX,
            Duration::from_secs(5),
            &config.token,
        )
    }

    /// C loader entry point. Null token generates a private persistent token.
    /// Returns zero for accepted/idempotent startup; readiness is asynchronous.
    ///
    /// # Safety
    /// Non-null arguments must be valid NUL-terminated UTF-8 strings.
    #[no_mangle]
    pub unsafe extern "C" fn il2cpp_bridge_android_start(
        files: *const c_char,
        port: u16,
        auth: *const c_char,
    ) -> i32 {
        let result = std::panic::catch_unwind(|| -> Result<()> {
            if files.is_null() {
                bail!("Application files directory is required");
            }
            let files = CStr::from_ptr(files).to_str()?;
            let auth = if auth.is_null() {
                None
            } else {
                Some(CStr::from_ptr(auth).to_str()?)
            };
            start(Path::new(files), port, auth)
        });
        match result {
            Ok(Ok(())) => 0,
            Ok(Err(error)) => {
                log(&format!("Android bridge start rejected: {error:#}"));
                -1
            }
            Err(_) => {
                log("Android bridge start panicked");
                -1
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn JNI_OnLoad(_: *mut jni::sys::JavaVM, _: *mut std::ffi::c_void) -> i32 {
        jni::sys::JNI_VERSION_1_6
    }

    #[no_mangle]
    pub extern "system" fn Java_org_doctoratenext_bridge_Bridge_nativeStart(
        mut env: jni::JNIEnv,
        _: jni::objects::JClass,
        files: jni::objects::JString,
        port: jni::sys::jint,
    ) -> jni::sys::jstring {
        let result = (|| -> Result<()> {
            let port: u16 = port.try_into().context("Port must fit in 16 bits")?;
            let files: String = env.get_string(&files)?.into();
            start(Path::new(&files), port, None)
        })();
        match result {
            Ok(()) => std::ptr::null_mut(),
            Err(error) => match env.new_string(format!("{error:#}")) {
                Ok(message) => message.into_raw(),
                Err(_) => {
                    let _ = env.throw_new(
                        "java/lang/IllegalStateException",
                        "Android bridge startup failed",
                    );
                    std::ptr::null_mut()
                }
            },
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::{data_dir, log, start, status};

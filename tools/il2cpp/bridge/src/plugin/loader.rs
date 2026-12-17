//! Native plugins use the same versioned C ABI on Windows (.dll) and Android (.so).
//! Published modules remain loaded until process exit, including after shutdown.
use std::path::Path;

#[cfg(any(windows, unix))]
mod native {
    use std::ffi::{c_char, c_void};
    use std::path::Path;
    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    #[cfg(unix)]
    #[link(name = "dl")]
    extern "C" {
        fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
        fn dlsym(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    pub const EXTENSION: &str = if cfg!(windows) { "dll" } else { "so" };
    pub unsafe fn open(path: &Path) -> *mut c_void {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            LoadLibraryW(name.as_ptr())
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
                return std::ptr::null_mut();
            };
            // RTLD_NOW | RTLD_LOCAL: resolve imports before init, keep symbols private.
            dlopen(name.as_ptr(), 2)
        }
    }
    pub unsafe fn symbol(module: *mut c_void, name: *const c_char) -> *mut c_void {
        #[cfg(windows)]
        {
            GetProcAddress(module, name)
        }
        #[cfg(unix)]
        {
            dlsym(module, name)
        }
    }
}

#[cfg(any(windows, unix))]
fn candidates(dir: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let root = dir.canonicalize()?;
    let mut result = Vec::new();
    for entry in std::fs::read_dir(&root)? {
        let entry = entry?;
        let path = entry.path();
        // Never follow a plugin symlink outside the selected private directory.
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|e| e.to_str()) != Some(native::EXTENSION)
        {
            continue;
        }
        let canonical = path.canonicalize()?;
        if canonical.parent() == Some(root.as_path()) {
            result.push(canonical);
        }
    }
    result.sort();
    Ok(result)
}

#[cfg(any(windows, unix))]
pub unsafe fn load_dynamic(host: &std::sync::Arc<crate::plugin::PluginHost>, dir: &Path) {
    use std::ffi::c_char;
    #[cfg(target_os = "android")]
    {
        let private_root = crate::android::data_dir().canonicalize();
        let is_directory = dir
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink());
        let expected = private_root.map(|root| root.join("plugins")).ok();
        if !is_directory || dir.canonicalize().ok() != expected {
            host.log("Android 插件必须位于应用私有 plugins 目录（不允许符号链接）");
            return;
        }
    }
    let paths = match candidates(dir) {
        Ok(paths) => paths,
        Err(error) => {
            host.log(&format!("插件目录不可读 {}：{error}", dir.display()));
            return;
        }
    };
    for path in paths {
        let module = native::open(&path);
        if module.is_null() {
            host.log(&format!("插件加载失败：{}", path.display()));
            continue;
        }
        // Retain failed modules too: a constructor/init may have published callbacks.
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("plugin");
        let name_fn = native::symbol(module, c"il2cpp_plugin_name".as_ptr());
        let name = if name_fn.is_null() {
            fallback.to_string()
        } else {
            let function: unsafe extern "C" fn() -> *const c_char = std::mem::transmute(name_fn);
            let pointer = function();
            if pointer.is_null() {
                fallback.to_string()
            } else {
                std::ffi::CStr::from_ptr(pointer)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let init = native::symbol(module, c"il2cpp_plugin_init".as_ptr());
        if init.is_null() {
            host.log(&format!("插件 {name} 没有导出 il2cpp_plugin_init，跳过"));
            continue;
        }
        let init: unsafe extern "C" fn(*const crate::plugin::PluginApi) -> i32 =
            std::mem::transmute(init);
        let code = init(host.api());
        if code != 0 {
            host.log(&format!("插件 {name} 初始化返回 {code}，视为失败"));
            continue;
        }
        let shutdown = native::symbol(module, c"il2cpp_plugin_shutdown".as_ptr());
        if !shutdown.is_null() {
            host.add_dynamic_shutdown(std::mem::transmute(shutdown));
        }
        host.add_dynamic(name.clone());
        host.log(&format!("插件已加载：{name}（{}）", path.display()));
    }
}

#[cfg(not(any(windows, unix)))]
pub unsafe fn load_dynamic(_host: &std::sync::Arc<crate::plugin::PluginHost>, _dir: &Path) {}

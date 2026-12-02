//! Dedicated worker executable only. No automatic DLL/plugin registration.
//! Keeps the original Unity implementation, while rejecting network and child
//! process entry points inside this one process before loading UnityPlayer.
use super::{api, lua, patch_code, resolve, WinHost};
use crate::Host;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Ptr = *mut c_void;
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(path: *const u16) -> Ptr;
    fn GetModuleHandleW(path: *const u16) -> Ptr;
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcess() -> Ptr;
    fn TerminateProcess(process: Ptr, code: u32) -> i32;
    fn SetLastError(code: u32);
    fn SetDllDirectoryW(path: *const u16) -> i32;
    fn SetDefaultDllDirectories(flags: u32) -> i32;
    fn AddDllDirectory(path: *const u16) -> Ptr;
    fn MoveFileExW(source: *const u16, destination: *const u16, flags: u32) -> i32;
    fn AddVectoredExceptionHandler(
        first: u32,
        callback: unsafe extern "system" fn(*const ExceptionPointers) -> i32,
    ) -> Ptr;
    fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut Ptr) -> i32;
    fn GetModuleFileNameW(module: Ptr, name: *mut u16, size: u32) -> u32;
}
#[repr(C)]
struct ExceptionRecord {
    code: u32,
    flags: u32,
    record: Ptr,
    address: Ptr,
    number: u32,
    unused: u32,
    information: [usize; 15],
}
#[repr(C)]
struct ExceptionPointers {
    record: *const ExceptionRecord,
    context: Ptr,
}
static EXCEPTIONS: AtomicUsize = AtomicUsize::new(0);
unsafe extern "system" fn exception_trace(pointers: *const ExceptionPointers) -> i32 {
    if pointers.is_null() || (*pointers).record.is_null() {
        return 0;
    }
    let record = &*(*pointers).record;
    if record.code != 0xc0000005 || EXCEPTIONS.fetch_add(1, Ordering::Relaxed) > 24 {
        return 0;
    }
    if let Some(config) = CONFIG.get() {
        let mut module = std::ptr::null_mut();
        GetModuleHandleExW(2 | 4, record.address as *const u16, &mut module);
        let mut name = [0u16; 1024];
        let length = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
        let line = json!({"code":format!("{:x}",record.code),"address":format!("{:x}",record.address as usize),
            "module":String::from_utf16_lossy(&name[..length.min(name.len())]),
            "rva":format!("{:x}",(record.address as usize).wrapping_sub(module as usize)),
            "thread":GetCurrentThreadId(),"mainThread":config.main_thread});
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config.report.with_extension("exceptions.jsonl"))
        {
            let _ = writeln!(file, "{line}");
        }
    }
    0
}
static BLOCKED_NETWORK: AtomicUsize = AtomicUsize::new(0);
static BLOCKED_CHILD: AtomicUsize = AtomicUsize::new(0);
static WSA_ERROR: AtomicUsize = AtomicUsize::new(0);
static PUMP: AtomicUsize = AtomicUsize::new(0);
static VM_READY: AtomicUsize = AtomicUsize::new(0);
static LUA_ROOT: AtomicU32 = AtomicU32::new(0);
static MAIN_STEPS: AtomicUsize = AtomicUsize::new(0);
static CONFIG: OnceLock<Config> = OnceLock::new();
static LUA_API: OnceLock<(WinHost, u64)> = OnceLock::new();
static SUPERVISOR: OnceLock<std::thread::Thread> = OnceLock::new();
static REPORT: Mutex<Option<Value>> = Mutex::new(None);
struct Config {
    script: String,
    report: PathBuf,
    main_thread: u32,
    owned_process_exit: bool,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StageManifest {
    schema_version: u64,
    engine_ready: bool,
    company_name: String,
    product_name: String,
    output: PathBuf,
    game_dir: PathBuf,
    files: Vec<StageFile>,
    identity_changes: Value,
    #[serde(default)]
    runtime_version_check: Value,
    #[serde(default)]
    player_runtime_override: Value,
    #[serde(default)]
    native_bootstrap: Value,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StageFile {
    destination: PathBuf,
    staged_sha256: String,
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn dos_dll_search_alias(path: &str) -> Option<&str> {
    let alias = path.strip_prefix(r"\\?\")?;
    let bytes = alias.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\')
        .then_some(alias)
}
fn add_dll_search_directory(path: &Path) -> Result<Vec<u16>> {
    let text = path.to_str().context("non-Unicode DLL directory")?;
    let original = wide(text);
    if !unsafe { AddDllDirectory(original.as_ptr()) }.is_null() {
        return Ok(original);
    }
    let error = std::io::Error::last_os_error();
    // Wine 10 rejects verbatim DOS paths with ERROR_INVALID_PARAMETER, even
    // though the same canonicalized directory is accepted as D:\... . Keep
    // the canonical identity/hash checks above; retry only this spelling and
    // this specific error. Native Windows retains its successful first call.
    if error.raw_os_error() == Some(87) {
        if let Some(alias) = dos_dll_search_alias(text) {
            let alias = wide(alias);
            if !unsafe { AddDllDirectory(alias.as_ptr()) }.is_null() {
                return Ok(alias);
            }
            return Err(std::io::Error::last_os_error()).context("AddDllDirectory DOS alias");
        }
    }
    Err(error).context("AddDllDirectory canonical path")
}
fn load(name: &Path) -> Result<Ptr> {
    let module = unsafe { LoadLibraryW(wide(&name.to_string_lossy()).as_ptr()) };
    if module.is_null() {
        bail!(
            "LoadLibrary {}: {}",
            name.display(),
            std::io::Error::last_os_error()
        );
    }
    Ok(module)
}
fn sha256(path: &Path) -> Result<String> {
    let mut stream = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn verify_file(manifest: &StageManifest, directory: &Path, relative: &str) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    let path = directory.join(relative);
    anyhow::ensure!(
        std::fs::symlink_metadata(&path)?.file_attributes() & 0x400 == 0,
        "reparse point is not a staged file: {relative}"
    );
    let path = path.canonicalize()?;
    anyhow::ensure!(
        path.starts_with(directory),
        "file escapes stage: {relative}"
    );
    let entry = manifest
        .files
        .iter()
        .find(|entry| {
            entry
                .destination
                .canonicalize()
                .is_ok_and(|value| value == path)
        })
        .with_context(|| format!("missing stage file hash: {relative}"))?;
    anyhow::ensure!(
        entry.staged_sha256 == sha256(&path)?,
        "staged file hash differs: {relative}"
    );
    Ok(())
}
fn verify_identity(bytes: &[u8], changes: &Value) -> Result<()> {
    let changes = changes.as_array().context("identityChanges")?;
    for (field, original, expected) in [
        (
            "companyName",
            b"HyperGryph".as_slice(),
            b"DTNextLab_".as_slice(),
        ),
        (
            "productName",
            b"Arknights".as_slice(),
            b"DTWorker_".as_slice(),
        ),
    ] {
        let entries: Vec<_> = changes
            .iter()
            .filter(|entry| entry["field"] == field)
            .collect();
        anyhow::ensure!(
            entries.len() == 1,
            "one identity patch required for {field}"
        );
        let entry = entries[0];
        let offset = entry["lengthPrefixOffset"]
            .as_u64()
            .context("identity offset")? as usize;
        let end = offset
            .checked_add(4 + expected.len())
            .context("identity offset overflow")?;
        anyhow::ensure!(end <= bytes.len(), "identity offset outside file");
        anyhow::ensure!(
            entry["valueOffset"].as_u64() == Some((offset + 4) as u64)
                && entry["byteLength"].as_u64() == Some(expected.len() as u64),
            "identity layout differs"
        );
        let mut needle = (expected.len() as u32).to_le_bytes().to_vec();
        needle.extend_from_slice(expected);
        anyhow::ensure!(
            bytes[offset..end] == needle,
            "serialized {field} is not isolated"
        );
        anyhow::ensure!(
            bytes.windows(needle.len()).filter(|w| *w == needle).count() == 1,
            "serialized {field} is ambiguous"
        );
        let mut old = (original.len() as u32).to_le_bytes().to_vec();
        old.extend_from_slice(original);
        anyhow::ensure!(
            !bytes.windows(old.len()).any(|w| w == old),
            "original identity still present"
        );
    }
    Ok(())
}
fn verify_runtime_override(manifest: &StageManifest) -> Result<()> {
    if manifest.player_runtime_override.is_null() {
        return Ok(());
    }
    let versions = &manifest.runtime_version_check;
    anyhow::ensure!(
        versions["explicitOverride"] == true
            && versions["exactVersionMatch"] == true
            && versions["sourceDataVersion"].as_str().is_some_and(|v| !v.is_empty())
            && versions["sourceDataVersion"] == versions["playerVersion"],
        "explicit UnityPlayer requires an exact version preflight; restage with stage-worker.py (f1 and f1c1 are distinct)"
    );
    Ok(())
}
fn output_path(path: &Path, source: &Path) -> Result<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    let parent = path.parent().context("report parent")?.canonicalize()?;
    anyhow::ensure!(
        !parent.starts_with(source),
        "cannot write diagnostics into installed game"
    );
    let result = parent.join(path.file_name().context("report filename")?);
    for path in [
        &result,
        &result.with_extension("tmp"),
        &result.with_extension("exceptions.jsonl"),
        &result.with_extension("unity.log"),
    ] {
        anyhow::ensure!(
            !path.exists(),
            "diagnostic output already exists: {}",
            path.display()
        );
    }
    for ancestor in parent.ancestors() {
        anyhow::ensure!(
            std::fs::symlink_metadata(ancestor)?.file_attributes() & 0x400 == 0,
            "diagnostic parent contains a reparse point"
        );
    }
    Ok(result)
}
unsafe extern "system" fn reject_socket() -> usize {
    BLOCKED_NETWORK.fetch_add(1, Ordering::Relaxed);
    let address = WSA_ERROR.load(Ordering::Relaxed);
    if address != 0 {
        let set: unsafe extern "system" fn(i32) = std::mem::transmute(address);
        set(10013);
    }
    SetLastError(10013);
    usize::MAX
}
unsafe extern "system" fn reject_network() -> usize {
    BLOCKED_NETWORK.fetch_add(1, Ordering::Relaxed);
    SetLastError(5);
    0
}
unsafe extern "system" fn reject_child() -> usize {
    BLOCKED_CHILD.fetch_add(1, Ordering::Relaxed);
    SetLastError(5);
    0
}
fn replace(module: Ptr, name: &str, callback: usize) -> Result<()> {
    let target = unsafe { resolve(module, name)? };
    let mut jump = vec![0x48, 0xb8];
    jump.extend_from_slice(&(callback as u64).to_le_bytes());
    jump.extend_from_slice(&[0xff, 0xe0]);
    // Guard functions never call the replaced API or a trampoline. Their
    // mappings stay resident for the entire isolated process lifetime.
    unsafe { patch_code(target as usize, &jump) }
        .with_context(|| format!("install mandatory worker guard {name}"))
}
fn guards() -> Result<Vec<String>> {
    let winsock = load(Path::new("ws2_32.dll"))?;
    WSA_ERROR.store(
        unsafe { resolve(winsock, "WSASetLastError")? } as usize,
        Ordering::Relaxed,
    );
    let mut installed = Vec::new();
    for name in [
        "socket",
        "WSASocketA",
        "WSASocketW",
        "connect",
        "WSAConnect",
    ] {
        replace(winsock, name, reject_socket as *const () as usize)?;
        installed.push(format!("ws2_32!{name}"));
    }
    for (library, names) in [
        ("winhttp.dll", &["WinHttpSendRequest"][..]),
        (
            "wininet.dll",
            &[
                "HttpSendRequestA",
                "HttpSendRequestW",
                "HttpSendRequestExA",
                "HttpSendRequestExW",
                "InternetOpenUrlA",
                "InternetOpenUrlW",
            ][..],
        ),
    ] {
        let module = load(Path::new(library))?;
        for name in names {
            replace(module, name, reject_network as *const () as usize)?;
            installed.push(format!("{library}!{name}"));
        }
    }
    let kernel = load(Path::new("kernel32.dll"))?;
    for name in ["CreateProcessA", "CreateProcessW"] {
        replace(kernel, name, reject_child as *const () as usize)?;
        installed.push(format!("kernel32!{name}"));
    }
    Ok(installed)
}
fn persist_report(path: &Path, value: &Value) -> Result<()> {
    use std::io::Write;
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    drop(file);
    let moved = unsafe {
        MoveFileExW(
            wide(&temporary.to_string_lossy()).as_ptr(),
            wide(&path.to_string_lossy()).as_ptr(),
            1 | 8,
        )
    };
    anyhow::ensure!(
        moved != 0,
        "persist worker report: {}",
        std::io::Error::last_os_error()
    );
    Ok(())
}
fn save(phase: &str, status: &str, details: Value) -> bool {
    let Some(config) = CONFIG.get() else {
        return false;
    };
    let mut current = REPORT.lock().unwrap_or_else(|p| p.into_inner());
    let value = json!({
        "schemaVersion":1,"phase":phase,"status":status,"engineReady":false,
        "mainThreadId":config.main_thread,
        "shutdownMode":if config.owned_process_exit {"owned-process-after-task"} else {"unity-quit"},
        "blockedNetworkCalls":BLOCKED_NETWORK.load(Ordering::Relaxed),
        "blockedChildProcesses":BLOCKED_CHILD.load(Ordering::Relaxed),
        "details":details
    });
    let persisted = persist_report(&config.report, &value).is_ok();
    *current = Some(value);
    persisted
}
fn root_env(env: Ptr) -> Result<()> {
    let module = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
    let new: unsafe extern "C" fn(Ptr, bool) -> u32 =
        unsafe { std::mem::transmute(resolve(module, "il2cpp_gchandle_new")?) };
    let handle = unsafe { new(env, false) };
    anyhow::ensure!(handle != 0, "failed to retain worker LuaEnv");
    LUA_ROOT.store(handle, Ordering::Release);
    Ok(())
}
fn rooted_env() -> Result<Ptr> {
    let module = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
    let target: unsafe extern "C" fn(u32) -> Ptr =
        unsafe { std::mem::transmute(resolve(module, "il2cpp_gchandle_get_target")?) };
    let env = unsafe { target(LUA_ROOT.load(Ordering::Acquire)) };
    anyhow::ensure!(!env.is_null(), "worker LuaEnv root was lost");
    Ok(env)
}
fn lua_source_literal(source: &str) -> String {
    let mut equals = String::new();
    while source.contains(&format!("]{equals}]")) {
        equals.push('=');
    }
    // Lua discards the first newline in a long string. Supply that newline
    // ourselves so the script's first line and diagnostic line numbers survive.
    // A trailing newline also separates a final ']' in valid Lua source from
    // our closing delimiter; otherwise e.g. return ({7})[1] closes it early.
    format!("[{equals}[\n{source}\n]{equals}]")
}
/// Compile a text-only script into the isolated worker's resumable task.
/// Shared with the owned xLua regression so quoting is tested as executed.
pub fn script_start_source(source: &str) -> String {
    format!(
        "__DTNEXT_WORKER_RUNTIME.start(assert(load({}, '@isolated-worker', 't', _ENV)))",
        lua_source_literal(source)
    )
}
fn checked_invoke(host: &WinHost, class: u64, name: &str, object: Option<u64>) -> Result<()> {
    let result = host
        .invoke(class, name, 0, object, &[])?
        .context("missing managed method")?;
    if let Some(error) = result.exception {
        bail!("{name}: {error}");
    }
    Ok(())
}
fn on_main_thread() -> Result<bool> {
    let config = CONFIG.get().context("worker config")?;
    let thread = unsafe { GetCurrentThreadId() };
    if thread != config.main_thread {
        bail!("pump ran on unexpected thread {thread}");
    }
    let &(ref host, class) = if let Some(runtime) = LUA_API.get() {
        runtime
    } else {
        let host = WinHost::attach()?;
        let class = host
            .find_class(None, "XLua", "LuaEnv")?
            .context("XLua.LuaEnv")?;
        LUA_API.get_or_init(|| (host, class))
    };
    let env = if LUA_ROOT.load(Ordering::Acquire) == 0 {
        save("mainThread", "running", json!({"threadId":thread}));
        let env = host.new_object(class)?;
        root_env(env as Ptr)?;
        checked_invoke(host, class, ".ctor", Some(env))?;
        save("lua", "running", json!({"threadId":thread}));
        lua::eval_now(
            env as Ptr,
            &format!(
                "__DTNEXT_WORKER_RUNTIME = (function()\n{}\nend)()",
                include_str!("../../lua/worker/runtime.lua")
            ),
            "worker-runtime",
        )?;
        lua::eval_now(
            env as Ptr,
            &script_start_source(&config.script),
            "worker-start",
        )?;
        env as Ptr
    } else {
        rooted_env()?
    };
    checked_invoke(host, class, "Tick", Some(env as u64))?;
    let step = MAIN_STEPS.fetch_add(1, Ordering::AcqRel) + 1;
    let result = lua::eval_now(
        env,
        "return __DTNEXT_WORKER_RUNTIME.step()",
        "worker-main-thread-step",
    )?;
    anyhow::ensure!(
        result.get(1).and_then(|s| s.parse::<usize>().ok()) == Some(step),
        "invalid worker step response: {result:?}"
    );
    let state = result.first().map(String::as_str).unwrap_or("");
    if state == "yield" {
        // Resource/scene loading can take many engine frames. Keep the latest
        // progress bounded without writing a report on every frame.
        if step <= 3 || step % 60 == 0 {
            let progress: Vec<String> = result
                .iter()
                .skip(2)
                .take(4)
                .map(|value| value.chars().take(256).collect())
                .collect();
            save(
                "probe",
                "running",
                json!({"mainThreadSteps":step,
                "progress":progress,"threadId":thread}),
            );
        }
        return Ok(false);
    }
    anyhow::ensure!(state == "done", "unknown worker step response: {result:?}");
    let persisted = save(
        "probe",
        "passed",
        json!({"results":&result[2..],"mainThreadSteps":step,"threadId":thread}),
    );
    anyhow::ensure!(persisted, "completed task report could not be persisted");
    if config.owned_process_exit {
        // One job owns this entire process. The supervisor observes PUMP=2
        // only after this callback returns and the completed report is saved.
        return Ok(true);
    }
    // This requests shutdown from the real engine main thread.
    let app = host
        .find_class(None, "UnityEngine", "Application")?
        .context("Application")?;
    let quit = host
        .invoke(app, "Quit", 1, None, &[crate::Arg::I4(0)])?
        .context("Application.Quit(Int32)")?;
    anyhow::ensure!(
        quit.exception.is_none(),
        "Application.Quit: {:?}",
        quit.exception
    );
    Ok(true)
}
unsafe extern "C" fn pump(_: usize, _: usize, _: usize, _: usize) {
    if PUMP
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let result = std::panic::catch_unwind(on_main_thread);
    let state = match result {
        Ok(Ok(true)) => 2,
        Ok(Ok(false)) => 0,
        Ok(Err(error)) => {
            save("probe", "failed", json!({"error":format!("{error:#}")}));
            3
        }
        Err(_) => {
            save("probe", "failed", json!({"error":"Rust callback panic"}));
            3
        }
    };
    PUMP.store(state, Ordering::Release);
    if state >= 2 {
        if let Some(thread) = SUPERVISOR.get() {
            thread.unpark();
        }
    }
}
unsafe extern "C" fn vm_entered(_: usize, _: usize, _: usize, _: usize) {
    // Unity's first exported managed invocation is a positive readiness
    // boundary. Never poll domain/class APIs merely because the DLL is mapped.
    VM_READY.store(1, Ordering::Release);
}
fn install_pump() -> Result<()> {
    let host = WinHost::attach()?;
    let api = api().context("IL2CPP API")?;
    let _registration = super::scope_api(&api)?;
    let class = host
        .find_class(None, "UnityEngine", "UnitySynchronizationContext")?
        .context("UnitySynchronizationContext")?;
    // Publication can immediately invoke the main-thread callback. Do not
    // write an initialization phase after publishing: it could overwrite a
    // terminal probe report already written by that callback.
    save("pump", "installing", json!({}));
    super::install_static4_trace_hook(
        class as Ptr,
        "ExecuteTasks",
        0,
        pump,
        true,
        "isolated-worker-pump",
    )?
    .context("UnitySynchronizationContext.ExecuteTasks")?;
    Ok(())
}
pub fn run(
    self_test: bool,
    script: Option<&Path>,
    report: &Path,
    timeout: u64,
    owned_process_exit: bool,
) -> Result<()> {
    // A worker is deliberately a new executable, not a mode enabled by the
    // normal bridge DLL, game plugin config or an environment variable.
    let installed_guards = guards()?;
    if self_test {
        let winsock = load(Path::new("ws2_32.dll"))?;
        let socket: unsafe extern "system" fn(i32, i32, i32) -> usize =
            unsafe { std::mem::transmute(resolve(winsock, "socket")?) };
        anyhow::ensure!(unsafe { socket(2, 1, 6) } == usize::MAX, "socket guard");
        anyhow::ensure!(
            BLOCKED_NETWORK.load(Ordering::Relaxed) > 0,
            "guard not called"
        );
        let http = load(Path::new("winhttp.dll"))?;
        let send: unsafe extern "system" fn() -> usize =
            unsafe { std::mem::transmute(resolve(http, "WinHttpSendRequest")?) };
        anyhow::ensure!(unsafe { send() } == 0, "HTTP guard");
        let kernel = load(Path::new("kernel32.dll"))?;
        let create: unsafe extern "system" fn() -> usize =
            unsafe { std::mem::transmute(resolve(kernel, "CreateProcessW")?) };
        anyhow::ensure!(unsafe { create() } == 0, "child process guard");
        anyhow::ensure!(
            BLOCKED_CHILD.load(Ordering::Relaxed) == 1,
            "child guard not called"
        );
        println!(
            "{}",
            json!({"status":"passed","engineReady":false,"engineLoaded":false,"guards":installed_guards,
            "blockedNetworkCalls":BLOCKED_NETWORK.load(Ordering::Relaxed),
            "blockedChildProcesses":BLOCKED_CHILD.load(Ordering::Relaxed)})
        );
        return Ok(());
    }
    let exe = std::env::current_exe()?.canonicalize()?;
    let directory = exe.parent().context("worker directory")?.to_path_buf();
    anyhow::ensure!(
        exe.file_name().is_some_and(|n| n == "worker.exe"),
        "stage as worker.exe first"
    );
    let manifest = directory.join("stage-manifest.json");
    let manifest: StageManifest =
        serde_json::from_slice(&std::fs::read(&manifest).context("run stage-worker.py first")?)?;
    anyhow::ensure!(
        manifest.schema_version == 1
            && !manifest.engine_ready
            && manifest.company_name == "DTNextLab_"
            && manifest.product_name == "DTWorker_",
        "invalid isolated stage manifest"
    );
    verify_runtime_override(&manifest)?;
    let staged = manifest.output.canonicalize()?;
    let source = manifest.game_dir.canonicalize()?;
    anyhow::ensure!(
        staged == directory && !directory.starts_with(&source),
        "refusing installed game or a different stage directory"
    );
    std::thread::scope(|scope| -> Result<()> {
        let assembly = scope.spawn(|| verify_file(&manifest, &directory, "GameAssembly.dll"));
        for file in [
            "worker.exe",
            "UnityPlayer.dll",
            "worker_Data/globalgamemanagers",
            "worker_Data/app.info",
            "worker_Data/RuntimeInitializeOnLoads.json",
            "worker_Data/level0",
        ] {
            verify_file(&manifest, &directory, file)?;
        }
        assembly
            .join()
            .map_err(|_| anyhow::anyhow!("GameAssembly hash verifier panicked"))?
    })?;
    let data = directory.join("worker_Data");
    verify_identity(
        &std::fs::read(data.join("globalgamemanagers"))?,
        &manifest.identity_changes,
    )?;
    let app = std::fs::read_to_string(data.join("app.info"))?;
    anyhow::ensure!(
        app.lines().eq(["DTNextLab_", "DTWorker_"]),
        "isolated application identity required"
    );
    let root = data.join("RuntimeInitializeOnLoads.json");
    let initialize: Value = serde_json::from_slice(&std::fs::read(root)?)?;
    let methods = initialize["root"]
        .as_array()
        .context("runtime initialize list")?;
    for method in methods {
        anyhow::ensure!(
            method["isUnityClass"] == true
                && method["nameSpace"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("UnityEngine")),
            "unapproved runtime initializer in staged data"
        );
    }
    let script = match script {
        Some(path) => {
            anyhow::ensure!(
                std::fs::metadata(path)?.len() <= 1024 * 1024,
                "worker script exceeds 1 MiB"
            );
            std::fs::read_to_string(path)?
        }
        None => include_str!("../../lua/worker/probe.lua").into(),
    };
    let report = if report.is_absolute() {
        report.to_path_buf()
    } else {
        std::env::current_dir()?.join(report)
    };
    let report = output_path(&report, &source)?;
    CONFIG
        .set(Config {
            script,
            report,
            main_thread: unsafe { GetCurrentThreadId() },
            owned_process_exit,
        })
        .map_err(|_| anyhow::anyhow!("worker already initialized"))?;
    unsafe {
        AddVectoredExceptionHandler(1, exception_trace);
    }
    save(
        "startup",
        "running",
        json!({"guards":installed_guards,"directory":directory,
            "runtimeVersionCheck":manifest.runtime_version_check}),
    );
    std::env::set_current_dir(&directory)?;
    let plugin = data.join("Plugins/x86_64");
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot")?).join("System32");
    std::env::set_var(
        "PATH",
        std::env::join_paths([directory.clone(), plugin.clone(), system])?,
    );
    unsafe {
        anyhow::ensure!(
            SetDefaultDllDirectories(0x1000) != 0,
            "SetDefaultDllDirectories"
        );
        let stage_search = add_dll_search_directory(&directory).context("stage DLL directory")?;
        add_dll_search_directory(&plugin).context("plugin DLL directory")?;
        SetDllDirectoryW(stage_search.as_ptr());
    }
    let start = Instant::now();
    let skip_pump = std::env::var_os("DTNEXT_WORKER_SKIP_PUMP").is_some();
    std::thread::spawn(move || {
        let _ = SUPERVISOR.set(std::thread::current());
        let mut installed = false;
        let mut error = String::new();
        while start.elapsed() < Duration::from_secs(timeout) {
            if owned_process_exit && PUMP.load(Ordering::Acquire) == 2 {
                unsafe {
                    TerminateProcess(GetCurrentProcess(), 0);
                }
                return;
            }
            if !installed
                && !skip_pump
                && VM_READY.load(Ordering::Acquire) != 0
                && !unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) }.is_null()
            {
                match install_pump() {
                    Ok(()) => installed = true,
                    Err(e) => error = format!("{e:#}"),
                }
            }
            if PUMP.load(Ordering::Acquire) == 3 {
                break;
            }
            let remaining = Duration::from_secs(timeout).saturating_sub(start.elapsed());
            std::thread::park_timeout(if installed || skip_pump {
                remaining
            } else {
                remaining.min(Duration::from_millis(10))
            });
        }
        if PUMP.load(Ordering::Acquire) != 3 {
            let last_report = REPORT.lock().unwrap_or_else(|p| p.into_inner()).clone();
            save(
                "timeout",
                "failed",
                json!({"error":error,"seconds":timeout,"probePassed":PUMP.load(Ordering::Acquire)==2,
                    "lastReport":last_report}),
            );
        }
        unsafe {
            TerminateProcess(GetCurrentProcess(), 124);
        }
    });
    // Some vendor players require their shipped native bootstrap module before
    // UnityMain. Only a staged local copy may participate; never search the
    // installed game directory or patch the vendor initialization code.
    let base = directory.join("ArknightsBase.dll");
    if manifest.native_bootstrap == "ArknightsBase.dll" {
        verify_file(&manifest, &directory, "ArknightsBase.dll")?;
        save(
            "nativeBootstrap",
            "loading",
            json!({"module":"ArknightsBase.dll"}),
        );
        let _ = load(&base)?;
    }
    if !skip_pump {
        let assembly = load(&directory.join("GameAssembly.dll"))?;
        let invoke = unsafe { resolve(assembly, "il2cpp_runtime_invoke")? };
        super::install_trace_hook_at(
            invoke as usize,
            "il2cpp_runtime_invoke",
            vm_entered,
            true,
            "worker-vm-ready",
        )?;
    }
    let player = load(&directory.join("UnityPlayer.dll"))?;
    save("unityMain", "entering", json!({}));
    let main: unsafe extern "system" fn(Ptr, Ptr, *mut u16, i32) -> i32 =
        unsafe { std::mem::transmute(resolve(player, "UnityMain")?) };
    let log = CONFIG
        .get()
        .context("worker configuration")?
        .report
        .with_extension("unity.log")
        .to_string_lossy()
        .replace('"', "");
    let mut command = wide(&format!(
        "-batchmode -nographics -silent-crashes -logFile \"{log}\""
    ));
    let code = unsafe {
        main(
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null_mut(),
            command.as_mut_ptr(),
            0,
        )
    };
    let passed = PUMP.load(Ordering::Acquire) == 2;
    if !passed {
        save("engineExit", "failed", json!({"exitCode":code}));
    }
    anyhow::ensure!(
        passed && code == 0,
        "Unity exited before successful probe (exit={code})"
    );
    Ok(())
}

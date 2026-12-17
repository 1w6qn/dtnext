use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    os::windows::{
        ffi::OsStringExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::{
    Foundation::{
        ERROR_INSUFFICIENT_BUFFER, FILETIME, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER},
    Networking::WinSock::AF_INET,
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::Threading::*,
};

pub(crate) fn plain(path: &Path) -> bool {
    path.ancestors().all(|part| {
        part.symlink_metadata()
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    })
}

pub(crate) fn processes(name: &str) -> Vec<u32> {
    let name = format!("{name}.exe");
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new());
    system
        .processes()
        .iter()
        .filter_map(|(id, p)| {
            p.name()
                .eq_ignore_ascii_case(std::ffi::OsStr::new(&name))
                .then_some(id.as_u32())
        })
        .collect()
}

pub(super) fn update_running() -> bool {
    // 仅检查旧版延后更新任务，不启动命令行解释器。
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new());
    let ids: Vec<_> = system
        .processes()
        .iter()
        .filter_map(|(id, p)| {
            let name = p.name().to_string_lossy().to_ascii_lowercase();
            matches!(name.as_str(), "pwsh.exe" | "powershell.exe").then_some(*id)
        })
        .collect();
    if ids.is_empty() {
        return false;
    }
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&ids),
        ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
    );
    ids.into_iter()
        .filter_map(|id| system.process(id))
        .any(|p| {
            p.cmd().iter().any(|arg| {
                arg.to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("hgsdk-update-after-exit.")
            })
        })
}

// 保留进程句柄直至请求完成，等待就绪期间不能把复用同一 PID 的进程认成本机服务。
pub(super) struct Process(OwnedHandle);
impl Process {
    pub(super) fn server(repo: &Path, pid: u32) -> Option<Self> {
        let process = Self::open(pid).ok()?;
        let path = process.path()?.canonicalize().ok()?;
        (path.starts_with(repo)
            && path
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("dtnext.exe"))
        .then_some(process)
    }

    pub(super) fn open(pid: u32) -> Result<Self> {
        let h = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if h.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(h) }))
    }
    pub(super) fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
    pub(super) fn path(&self) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        let mut size = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(self.0.as_raw_handle(), 0, buf.as_mut_ptr(), &mut size)
        };
        (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buf[..size as usize])))
    }
    pub(super) fn start_ticks(&self) -> Result<u64> {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        ensure!(
            unsafe {
                GetProcessTimes(
                    self.0.as_raw_handle(),
                    &mut start,
                    &mut end,
                    &mut kernel,
                    &mut user,
                )
            } != 0,
            "无法读取进程启动时间"
        );
        // .NET DateTime 的纪元比 FILETIME 早 1600 年，两者均用 100 ns。
        Ok(
            ((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
                + 504_911_232_000_000_000,
        )
    }
}

pub(crate) fn process_path(pid: u32) -> Option<PathBuf> {
    Process::open(pid).ok()?.path()
}

pub(crate) fn listening(port: u16, pid: u32) -> bool {
    if port == 0 || pid == 0 {
        return false;
    }
    let mut size = 0;
    for _ in 0..4 {
        if size > 4 * 1024 * 1024 {
            return false;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        let ptr = if data.is_empty() {
            std::ptr::null_mut()
        } else {
            data.as_mut_ptr().cast()
        };
        let code = unsafe {
            GetExtendedTcpTable(
                ptr,
                &mut size,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        let Some((&count, words)) = data.split_first() else {
            return false;
        };
        // MIB_TCPTABLE_OWNER_PID 的表头为行数，每行依次是状态、本地地址和端口、远端地址和端口、PID。
        return code == 0
            && (count as usize) <= words.len() / 6
            && words.chunks_exact(6).take(count as usize).any(|row| {
                row[0] == 2
                    && row[1].to_ne_bytes() == [127, 0, 0, 1]
                    && u16::from_be(row[2] as u16) == port
                    && row[5] == pid
            });
    }
    false
}

struct Lock(OwnedHandle);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.as_raw_handle());
        }
    }
}
pub(crate) fn mutex(name: &str, timeout_ms: u32) -> Result<impl Drop + use<>> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if h.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(h) };
    let status = unsafe { WaitForSingleObject(h, timeout_ms) };
    ensure!(
        matches!(status, WAIT_OBJECT_0 | WAIT_ABANDONED),
        "其他窗口正在使用该功能，请稍后再试。"
    );
    Ok(Lock(handle))
}

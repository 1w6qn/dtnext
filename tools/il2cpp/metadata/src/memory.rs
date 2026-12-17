//! 外部进程内存访问（Windows）：不注入，用 `OpenProcess` + `ReadProcessMemory` /
//! `WriteProcessMemory` 直接读写目标进程。
//!
//! 这是运行时桥的第一种形态：先在「进程外」验证「模块基址 → RVA → 内存」这条链
//! 是通的，再决定要不要把同一套结构编进 DLL 注入（ACE 环境见 README 的风险说明）。
//!
//! 面向的典型用法：
//! - `ProcessMemory::open(pid)` 打开进程并枚举模块；
//! - `game_module("GameAssembly.dll")` 拿运行时基址；
//! - `read_at(module_base + rva, len)` / `write_at(...)` 读写具体地址；
//! - 字段读写 = 离线算出的 `fieldOffset` + 对象地址，见 [`ProcessMemory::read_field`]。

use crate::{Error, Result};
#[cfg(windows)]
use std::fmt;

#[cfg(windows)]
mod imp {
    use super::*;

    type Handle = isize;

    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_VM_READ: u32 = 0x0010;
    const PROCESS_VM_WRITE: u32 = 0x0020;
    const PROCESS_VM_OPERATION: u32 = 0x0008;
    const TH32CS_SNAPMODULE: u32 = 0x0000_0008;
    const TH32CS_SNAPMODULE32: u32 = 0x0000_0010;
    const INVALID_HANDLE_VALUE: Handle = -1;

    #[repr(C)]
    struct ModuleEntry32W {
        dw_size: u32,
        th32_module_id: u32,
        th32_process_id: u32,
        glblcnt_usage: u32,
        proccnt_usage: u32,
        mod_base_addr: usize,
        mod_base_size: u32,
        h_module: Handle,
        sz_module: [u16; 256],
        sz_exe_path: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn ReadProcessMemory(
            handle: Handle,
            base: *const u8,
            buffer: *mut u8,
            size: usize,
            read: *mut usize,
        ) -> i32;
        fn WriteProcessMemory(
            handle: Handle,
            base: *mut u8,
            buffer: *const u8,
            size: usize,
            written: *mut usize,
        ) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Module32FirstW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
        fn Module32NextW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
        fn GetLastError() -> u32;
    }

    /// 目标进程里的一个已加载模块。
    #[derive(Debug, Clone)]
    pub struct ProcessModule {
        pub name: String,
        pub base: u64,
        pub size: u32,
    }

    /// 通过 `OpenProcess` 拿到的目标进程句柄与模块表。
    pub struct ProcessMemory {
        pid: u32,
        handle: Handle,
        writable: bool,
        modules: Vec<ProcessModule>,
    }

    impl fmt::Debug for ProcessMemory {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("ProcessMemory")
                .field("pid", &self.pid)
                .field("modules", &self.modules.len())
                .field("writable", &self.writable)
                .finish()
        }
    }

    fn last_error(context: &str) -> Error {
        Error::Io {
            path: "<runtime>".to_string(),
            source: std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("{context}（GetLastError={}）", unsafe { GetLastError() }),
            ),
        }
    }

    fn wide_to_string(wide: &[u16]) -> String {
        let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    impl ProcessMemory {
        /// 打开进程并枚举模块。`writable` 为真时还会申请写权限。
        pub fn open(pid: u32, writable: bool) -> Result<ProcessMemory> {
            let mut access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
            if writable {
                access |= PROCESS_VM_WRITE | PROCESS_VM_OPERATION;
            }
            let handle = unsafe { OpenProcess(access, 0, pid) };
            if handle == 0 || handle == INVALID_HANDLE_VALUE {
                return Err(last_error("OpenProcess 失败（可能被反作弊拒绝）"));
            }
            let mut memory = ProcessMemory {
                pid,
                handle,
                writable,
                modules: Vec::new(),
            };
            memory.modules = enumerate_modules(pid)?;
            Ok(memory)
        }

        pub fn pid(&self) -> u32 {
            self.pid
        }

        pub fn modules(&self) -> &[ProcessModule] {
            &self.modules
        }

        /// 按名字（大小写不敏感）找模块。
        pub fn module(&self, name: &str) -> Option<&ProcessModule> {
            self.modules
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name))
        }

        /// 主模块之外，按后缀找（例如 `gameassembly.dll` 带完整路径时）。
        pub fn module_like(&self, needle: &str) -> Option<&ProcessModule> {
            self.modules.iter().find(|m| {
                m.name
                    .to_ascii_lowercase()
                    .contains(&needle.to_ascii_lowercase())
            })
        }

        pub fn read_at(&self, address: u64, size: usize) -> Result<Vec<u8>> {
            let mut buffer = vec![0u8; size];
            let mut read = 0usize;
            let ok = unsafe {
                ReadProcessMemory(
                    self.handle,
                    address as *const u8,
                    buffer.as_mut_ptr(),
                    size,
                    &mut read,
                )
            };
            if ok == 0 {
                return Err(last_error(&format!(
                    "ReadProcessMemory 失败：地址 {address:#x}、长度 {size}"
                )));
            }
            buffer.truncate(read);
            Ok(buffer)
        }

        pub fn read_u32(&self, address: u64) -> Result<u32> {
            let bytes = self.read_at(address, 4)?;
            Ok(u32::from_le_bytes(bytes[..4].try_into().expect("4 字节")))
        }

        pub fn read_i32(&self, address: u64) -> Result<i32> {
            Ok(self.read_u32(address)? as i32)
        }

        pub fn read_u64(&self, address: u64) -> Result<u64> {
            let bytes = self.read_at(address, 8)?;
            Ok(u64::from_le_bytes(bytes[..8].try_into().expect("8 字节")))
        }

        pub fn read_c_string(&self, address: u64, max_len: usize) -> Result<String> {
            let bytes = self.read_at(address, max_len)?;
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
        }

        pub fn write_at(&self, address: u64, bytes: &[u8]) -> Result<usize> {
            if !self.writable {
                return Err(Error::Io {
                    path: "<runtime>".to_string(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "ProcessMemory 打开时没有申请写权限（writable=false）",
                    ),
                });
            }
            let mut written = 0usize;
            let ok = unsafe {
                WriteProcessMemory(
                    self.handle,
                    address as *mut u8,
                    bytes.as_ptr(),
                    bytes.len(),
                    &mut written,
                )
            };
            if ok == 0 {
                return Err(last_error(&format!(
                    "WriteProcessMemory 失败：地址 {address:#x}、长度 {}",
                    bytes.len()
                )));
            }
            Ok(written)
        }

        /// 读字段：`object` 是对象地址，`field_offset` 由元数据/注册表离线算出。
        ///
        /// `value_size` 按字段类型给（4/8/…）；返回值是原始字节，调用方按类型解释。
        pub fn read_field(
            &self,
            object: u64,
            field_offset: i32,
            value_size: usize,
        ) -> Result<Vec<u8>> {
            if field_offset < 0 {
                return Err(Error::Io {
                    path: "<runtime>".to_string(),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "字段偏移为负"),
                });
            }
            self.read_at(object + field_offset as u64, value_size)
        }

        /// 写字段，语义与 [`ProcessMemory::read_field`] 对称。
        pub fn write_field(&self, object: u64, field_offset: i32, bytes: &[u8]) -> Result<usize> {
            if field_offset < 0 {
                return Err(Error::Io {
                    path: "<runtime>".to_string(),
                    source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "字段偏移为负"),
                });
            }
            self.write_at(object + field_offset as u64, bytes)
        }
    }

    impl Drop for ProcessMemory {
        fn drop(&mut self) {
            if self.handle != 0 {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    fn enumerate_modules(pid: u32) -> Result<Vec<ProcessModule>> {
        let snapshot =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
        if snapshot == 0 || snapshot == INVALID_HANDLE_VALUE {
            return Err(last_error("CreateToolhelp32Snapshot 失败"));
        }
        let mut entry: ModuleEntry32W = unsafe { std::mem::zeroed() };
        entry.dw_size = std::mem::size_of::<ModuleEntry32W>() as u32;
        let mut modules = Vec::new();
        let mut ok = unsafe { Module32FirstW(snapshot, &mut entry) };
        while ok != 0 {
            modules.push(ProcessModule {
                name: wide_to_string(&entry.sz_module),
                base: entry.mod_base_addr as u64,
                size: entry.mod_base_size,
            });
            ok = unsafe { Module32NextW(snapshot, &mut entry) };
        }
        unsafe {
            CloseHandle(snapshot);
        }
        if modules.is_empty() {
            return Err(last_error("模块枚举为空"));
        }
        Ok(modules)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    #[derive(Debug, Clone)]
    pub struct ProcessModule {
        pub name: String,
        pub base: u64,
        pub size: u32,
    }

    pub struct ProcessMemory;

    impl ProcessMemory {
        pub fn open(_pid: u32, _writable: bool) -> Result<ProcessMemory> {
            Err(Error::Io {
                path: "<runtime>".to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "ProcessMemory 只在 Windows 上实现",
                ),
            })
        }
    }
}

pub use imp::{ProcessMemory, ProcessModule};

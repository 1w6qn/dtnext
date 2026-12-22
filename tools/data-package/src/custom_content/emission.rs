mod native {
    use std::fmt::Write;

    use dtnext_data::CustomContentEntry;

    pub(super) const PAGE_SIZE: usize = 128;

    pub(super) fn probe(records: &[CustomContentEntry]) -> String {
        assert!(records.len() <= PAGE_SIZE);
        let mut script = String::from("local records = {\n");
        for entry in records {
            script.push_str("  {");
            lua_string(&mut script, &entry.table);
            script.push_str(", ");
            lua_string(&mut script, &entry.container);
            script.push_str(", ");
            lua_string(&mut script, &entry.id);
            script.push_str("},\n");
        }
        script.push_str("}\n");
        script.push_str(include_str!("../../custom-content/check-native.lua"));
        script
    }

    fn lua_string(script: &mut String, value: &str) {
        script.push('"');
        for byte in value.bytes() {
            match byte {
                b'"' => script.push_str("\\\""),
                b'\\' => script.push_str("\\\\"),
                b' '..=b'~' => script.push(char::from(byte)),
                _ => write!(script, "\\{byte:03}").unwrap(),
            }
        }
        script.push('"');
    }
}

mod publish {
    use std::{fs, io, path::Path};

    use anyhow::{bail, Context, Result};

    pub(super) fn directory(target: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let name = target.file_name().context("发布路径缺少目录名")?;
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent =
            fs::canonicalize(parent).with_context(|| format!("打开父目录 {}", parent.display()))?;
        let target = parent.join(name);
        match fs::symlink_metadata(&target) {
            Ok(_) => bail!("目标已存在：{}", target.display()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("检查目标 {}", target.display()));
            }
        }
        let prefix = if name.as_encoded_bytes().starts_with(b".") {
            "custom-content-"
        } else {
            ".custom-content-"
        };
        let staging = tempfile::Builder::new().prefix(prefix).tempdir_in(parent)?;
        write(staging.path())?;
        rename_new(staging.path(), &target)
            .with_context(|| format!("发布新目录 {}", target.display()))?;
        let _ = staging.keep();
        Ok(())
    }

    #[cfg(windows)]
    fn rename_new(source: &Path, target: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use std::{thread, time::Duration};
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
        };
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let source = wide(source);
        let destination = wide(target);
        let mut delays = [10, 20, 40, 80, 160, 320, 640].into_iter();
        loop {
            // flags=0 在移动时检查目标。刚写完的文件仍被占用时，Windows 也可能返回拒绝访问。
            if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } != 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if !matches!(
                error.raw_os_error().map(|n| n as u32),
                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            ) || !matches!(fs::symlink_metadata(target), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return Err(error);
            }
            let Some(delay) = delays.next() else {
                return Err(error);
            };
            thread::sleep(Duration::from_millis(delay));
        }
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "redox"
    ))]
    fn rename_new(source: &Path, target: &Path) -> io::Result<()> {
        use rustix::fs::{renameat_with, RenameFlags, CWD};
        Ok(renameat_with(
            CWD,
            source,
            CWD,
            target,
            RenameFlags::NOREPLACE,
        )?)
    }

    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "redox"
    )))]
    fn rename_new(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "本平台缺少独占目录重命名",
        ))
    }
}

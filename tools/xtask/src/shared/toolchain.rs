use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Result;

const LINKER: &str = "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER";

fn mingw_linker() -> Option<PathBuf> {
    if let Some(linker) = env::var_os(LINKER).filter(|s| !s.is_empty()) {
        return Some(linker.into());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    // MSYS2 的启动环境可能只把 ucrt64 或 usr 的 bin 放在 PATH 中。
    env::var_os("MSYS2_ROOT")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .chain(env::split_paths(&path).filter_map(|bin| {
            let prefix = bin.parent()?;
            let kind = prefix.file_name()?;
            if !bin.file_name()?.eq_ignore_ascii_case("bin")
                || !["mingw64", "ucrt64", "usr", "clang64"]
                    .iter()
                    .any(|name| kind.eq_ignore_ascii_case(name))
            {
                return None;
            }
            Some(prefix.parent()?.to_owned())
        }))
        .map(|root| root.join("mingw64/bin/gcc.exe"))
        .find(|gcc| gcc.is_file())
}

pub struct Workspace<'a> {
    repo: &'a Path,
    pub cargo: PathBuf,
    pub local: bool,
}

impl<'a> Workspace<'a> {
    pub fn discover(repo: &'a Path) -> Self {
        let cargo = repo.join("tmp/rust/cargo/bin/cargo.exe");
        let local = cfg!(windows) && cargo.is_file();
        let cargo = if local {
            cargo
        } else {
            env::var_os("CARGO").unwrap_or_else(|| "cargo".into()).into()
        };
        Self { repo, cargo, local }
    }

    pub fn configure(&self, cmd: &mut Command) -> Result<()> {
        if !cfg!(windows) {
            return Ok(());
        }
        let mut paths = Vec::new();
        if self.local {
            // xtask 或桌面端可能由另一套 rustup / MSVC 工具链启动。
            paths.push(self.cargo.parent().unwrap().to_owned());
            cmd.env("CARGO", &self.cargo)
                .env("CARGO_HOME", self.repo.join("tmp/rust/cargo"))
                .env("RUSTUP_HOME", self.repo.join("tmp/rust/rustup"))
                .env_remove("RUSTUP_TOOLCHAIN")
                .env_remove("RUSTC")
                .env_remove("RUSTC_WRAPPER")
                .env_remove("RUSTC_WORKSPACE_WRAPPER")
                .env_remove("CARGO_BUILD_TARGET");
            for key in ["TEMP", "TMP", "TMPDIR"] {
                cmd.env(key, self.repo.join("tmp/temp"));
            }
        }
        if let Some(linker) = mingw_linker() {
            if let Some(bin) = linker.parent().filter(|p| p.is_absolute()) {
                paths.push(bin.to_owned());
            }
            cmd.env(LINKER, linker);
        }
        if !paths.is_empty() {
            paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
            cmd.env("PATH", env::join_paths(paths)?);
        }
        Ok(())
    }
}

use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const TARGET: &str = "x86_64-pc-windows-msvc";

pub(crate) fn executable() -> PathBuf {
    crate::tool_catalog::required("gui").windows.to_path_buf()
}

fn local_path(path: &Path, label: &str) -> Result<String> {
    let resolved = path
        .canonicalize()
        .with_context(|| format!("{label} 路径不存在或不可读：{}", path.display()))?;
    let value = resolved.to_str().context("路径含无效字符")?;
    let value = value.strip_prefix(r"\\?\").unwrap_or(value);
    ensure!(
        matches!(
            value.as_bytes(),
            [b'D'..=b'Z' | b'd'..=b'z', b':', b'\\' | b'/', ..]
        ),
        "{label} 需要非 C 盘的本机路径。"
    );
    Ok(value.to_owned())
}

// GPUI 0.2.2 默认只探测一个固定的 Windows SDK 版本。
pub(crate) fn shader_compiler() -> Option<PathBuf> {
    if let Some(path) = env::var_os("GPUI_FXC_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    let path = env::var_os("PATH").unwrap_or_default();
    if let Some(fxc) = env::split_paths(&path)
        .map(|dir| dir.join("fxc.exe"))
        .find(|p| p.is_file())
    {
        return Some(fxc);
    }
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
    fs::read_dir(kits)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let version: [u32; 4] = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
                .try_into()
                .ok()?;
            let fxc = entry.path().join("x64/fxc.exe");
            fxc.is_file().then_some((version, fxc))
        })
        .max()
        .map(|(_, path)| path)
}

pub(crate) fn toolchain() -> PathBuf {
    env::var_os("DTNEXT_GPUI_TOOLCHAIN")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default())
                .join(format!(".rustup/toolchains/stable-{TARGET}/bin"))
        })
}

fn cargo(action: &str, offline: bool, plan: bool) -> Result<Command> {
    let repo = env::current_dir()?;
    let toolchain = toolchain();
    let cargo = toolchain.join("cargo.exe");
    let rustc = toolchain.join("rustc.exe");
    let scratch = repo.join("tmp/gpui-build");
    if !plan {
        ensure!(cfg!(windows), "GPUI 桌面版需要 Windows。");
        local_path(&repo, "GPUI 仓库")?;
        ensure!(
            cargo.is_file() && rustc.is_file(),
            "缺少 x64 MSVC Rust 工具链。请用 DTNEXT_GPUI_TOOLCHAIN 指向已有工具链的 bin 目录。"
        );
        fs::create_dir_all(&scratch)?;
    }
    let mut cmd = Command::new(cargo);
    cmd.env("CARGO_HOME", repo.join("tmp/rust/cargo"))
        .env("CARGO_TARGET_DIR", repo.join("target/gpui"))
        .env("RUSTC", rustc)
        .env("CARGO_HTTP_MULTIPLEXING", "false")
        .env("TEMP", &scratch)
        .env("TMP", &scratch)
        .env("TMPDIR", &scratch);
    if env::var_os("CARGO_BUILD_JOBS").is_none_or(|v| v.is_empty()) {
        cmd.env("CARGO_BUILD_JOBS", "4");
    }
    if let Some(compiler) = shader_compiler() {
        cmd.env("GPUI_FXC_PATH", compiler);
    }
    cmd.arg(action).args([
        "--manifest-path",
        "tools/gpui/Cargo.toml",
        "--target",
        TARGET,
    ]);
    if Path::new("tools/gpui/Cargo.lock").is_file() {
        cmd.arg("--locked");
    }
    if offline {
        cmd.arg("--offline");
    }
    Ok(cmd)
}

pub(crate) fn check(offline: bool, plan: bool) -> Result<()> {
    crate::execute(&mut cargo("check", offline, plan)?, plan)
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let mut build_only = false;
    let mut check_only = false;
    let mut offline = false;
    let mut plan = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("cargo xtask gui [--check | --build-only] [--offline] [--plan]");
                return Ok(());
            }
            "--build-only" => build_only = true,
            "--check" => check_only = true,
            "--offline" => offline = true,
            "--plan" => plan = true,
            _ => bail!("未知的 GUI 参数：{arg}。运行 cargo xtask gui --help 查看用法。"),
        }
    }
    if check_only {
        return check(offline, plan);
    }
    let mut bin = executable();
    if build_only || !bin.is_file() {
        let mut artifacts = crate::artifacts::build(&mut cargo("build", offline, plan)?, plan)?;
        if !plan {
            bin = artifacts
                .remove(crate::tool_catalog::required("gui").bin())
                .context("未找到 dtnext-gpui 构建产物")?;
        }
    } else if !plan {
        local_path(&env::current_dir()?, "GPUI 仓库")?;
    }
    if build_only {
        return Ok(());
    }
    crate::execute(&mut Command::new(bin), plan)
}

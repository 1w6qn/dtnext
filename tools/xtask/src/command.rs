use crate::{Workspace, execute};
use anyhow::{Context, Result, ensure};
use std::{env, fs, process::Command};

#[derive(Clone, Copy, Default, clap::Args)]
pub(crate) struct CargoOptions {
    /// 离线运行 Cargo
    #[arg(long)]
    pub offline: bool,
    /// 只列出命令
    #[arg(long)]
    pub plan: bool,
}

impl CargoOptions {
    pub fn add_offline(self, cmd: &mut Command) {
        if self.offline {
            cmd.arg("--offline");
        }
    }

    pub fn contract(self, args: &[&str]) -> Result<()> {
        let mut cmd = cargo()?;
        cmd.args(["run", "-q", "-p", "contract-gen"]);
        self.add_offline(&mut cmd);
        cmd.arg("--").args(args);
        if args.first() == Some(&"type-map")
            && !args
                .iter()
                .any(|s| *s == "--reference" || s.starts_with("--reference="))
            && let Some(path) = env::var_os("ARKNIGHTS_REF")
        {
            cmd.arg("--reference").arg(path);
        }
        execute(&mut cmd, self.plan)
    }
}

pub(crate) fn contract(args: &[String]) -> Result<()> {
    let mut options = CargoOptions::default();
    let mut forwarded = Vec::new();
    for arg in args.iter().map(String::as_str) {
        match arg {
            "--plan" => options.plan = true,
            "--offline" => options.offline = true,
            _ => forwarded.push(arg),
        }
    }
    options.contract(&forwarded)
}

pub(crate) fn git(args: &[&str]) -> Result<Vec<u8>> {
    let root = env::current_dir()?.to_string_lossy().replace('\\', "/");
    let output = Command::new("git")
        .args([
            "-c",
            &format!("safe.directory={root}"),
            "-c",
            "core.safecrlf=false",
        ])
        .args(args)
        .output()
        .context("无法启动 Git")?;
    ensure!(
        output.status.success(),
        "Git {} 失败，{}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

pub(crate) fn git_paths(output: &[u8]) -> Result<impl Iterator<Item = &str>> {
    Ok(std::str::from_utf8(output)?.split_terminator('\0'))
}

pub(crate) fn git_head() -> Result<String> {
    Ok(String::from_utf8(git(&["rev-parse", "--verify", "HEAD"])?)?
        .trim()
        .to_owned())
}

pub(crate) fn cargo() -> Result<Command> {
    Workspace::discover(&env::current_dir()?).cargo_command()
}

impl Workspace<'_> {
    pub(crate) fn cargo_command(&self) -> Result<Command> {
        let mut cmd = Command::new(&self.cargo);
        self.configure(&mut cmd)?;
        Ok(cmd)
    }
}

pub(crate) fn scratch_dir(prefix: &str) -> Result<tempfile::TempDir> {
    let root = env::current_dir()?.join("tmp");
    fs::create_dir_all(&root)?;
    Ok(tempfile::Builder::new().prefix(prefix).tempdir_in(root)?)
}

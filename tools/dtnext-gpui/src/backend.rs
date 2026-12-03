use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug)]
pub struct Release {
    pub id: String,
    pub client: String,
    pub assets: String,
    pub package: PathBuf,
}
#[derive(Deserialize)]
struct Manifest {
    package: String,
    client_version: String,
    res_version: String,
}
pub struct Releases {
    pub all: Vec<Release>,
    pub selected: usize,
    pub rejected: usize,
}

fn safe_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(x) | Prefix::VerbatimDisk(x) if x.to_ascii_uppercase() >= b'D'))
            && path.is_absolute()
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

pub fn local(path: &str) -> Result<PathBuf> {
    let path = Path::new(path.trim());
    ensure!(safe_path(path), "请选择非 C 盘的本地绝对路径。");
    let path = path.canonicalize().context("路径不存在或不可读")?;
    ensure!(safe_path(&path), "路径实际指向 C 盘或网络目录。");
    Ok(path)
}
fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn read_limit(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "文件超过读取上限");
    Ok(bytes)
}
pub fn read_json(path: &Path, limit: u64) -> Result<Value> {
    let bytes = read_limit(path, limit).with_context(|| format!("无法读取 {}", path.display()))?;
    Ok(
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .context("JSON 文件无效")?,
    )
}
pub fn releases(root: &Path) -> Result<Releases> {
    let current = read_json(&root.join("current.json"), 4096)
        .ok()
        .and_then(|v| v["release"].as_str().map(str::to_owned));
    let folder = root
        .join("releases")
        .canonicalize()
        .context("找不到 releases 目录")?;
    ensure!(
        folder.starts_with(root),
        "releases 目录必须位于资源根目录内"
    );
    let mut all = Vec::new();
    let mut rejected = 0;
    for entry in fs::read_dir(&folder)? {
        let Ok(entry) = entry else {
            rejected += 1;
            continue;
        };
        let id = entry.file_name().to_string_lossy().into_owned();
        if !hex64(&id) {
            continue;
        }
        let entry = entry.path();
        let result = (|| -> Result<Release> {
            ensure!(entry.symlink_metadata()?.file_type().is_dir());
            let bytes = read_limit(&entry.join("release.json"), 2 * 1024 * 1024)?;
            ensure!(format!("{:x}", Sha256::digest(&bytes)) == id);
            let m: Manifest = serde_json::from_slice(&bytes)?;
            ensure!(m.package.strip_prefix("pkg/").is_some_and(hex64));
            ensure!(
                (1..=80).contains(&m.res_version.len())
                    && m.res_version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            );
            ensure!(
                m.client_version.contains('.')
                    && m.client_version
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|x| x.is_ascii_digit()))
            );
            let package = entry.join(&m.package).canonicalize()?;
            ensure!(package.starts_with(&entry) && package.join("manifest.json").is_file());
            ensure!(entry.join("hot_update_list.json").is_file());
            Ok(Release {
                id,
                client: m.client_version,
                assets: m.res_version,
                package,
            })
        })();
        match result {
            Ok(r) => all.push(r),
            Err(_) => rejected += 1,
        }
    }
    all.sort_by(|a, b| b.assets.cmp(&a.assets).then(a.id.cmp(&b.id)));
    let selected = all
        .iter()
        .position(|r| Some(&r.id) == current.as_ref())
        .unwrap_or(0);
    Ok(Releases {
        all,
        selected,
        rejected,
    })
}

pub fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

pub fn app_command(repo: &Path, tool: &str) -> Result<Command> {
    let exe = repo.join(tool);
    ensure!(exe.is_file(), "缺少 {}，请先构建对应工具。", exe.display());
    Ok(command(&exe, repo))
}

pub fn subdirs(repo: &Path, parts: &[&str]) -> Result<PathBuf> {
    let mut parent = repo.to_owned();
    for part in parts {
        let next = parent.join(part);
        match fs::create_dir(&next) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        parent = next.canonicalize()?;
        ensure!(
            parent.is_dir() && parent.starts_with(repo),
            "报告目录不在本仓库中。"
        );
    }
    Ok(parent)
}
pub fn report_dir(repo: &Path, stem: &str) -> Result<PathBuf> {
    let parent = subdirs(repo, &["run", "native-gpui", "reports"])?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = parent.join(format!("{stem}-{stamp}-{}", std::process::id()));
    fs::create_dir(&root)?;
    Ok(root)
}

pub struct Solve<'a> {
    pub stage: &'a str,
    pub roster: &'a Path,
    pub levels: &'a Path,
    pub worker: &'a Path,
    pub scratch: &'a Path,
    pub goal: &'a str,
    pub budget: u16,
    pub seed: i32,
}
pub fn solve_args(r: &Release, s: &Solve, out: &Path) -> Result<Vec<OsString>> {
    ensure!(
        !s.stage.is_empty()
            && s.stage.len() <= 120
            && !s.stage.starts_with('-')
            && !s.stage.contains(['\r', '\n']),
        "请输入关卡编号或 stageId。"
    );
    ensure!(s.roster.is_file(), "请选择存档或名单 JSON。");
    ensure!(
        s.levels.is_file() || s.levels.is_dir(),
        "请选择 LevelData 文件或目录。"
    );
    ensure!(
        s.worker.join("worker.exe").is_file(),
        "请选择已准备好的独立原生 Worker。"
    );
    let m = read_json(&s.worker.join("stage-manifest.json"), 16 * 1024 * 1024)?;
    let worker_assets = m["localResources"]["streamingVersionId"]
        .as_str()
        .unwrap_or("未知");
    ensure!(
        worker_assets == r.assets,
        "Worker 资源版本 {worker_assets} 与所选发布 {} 不一致。",
        r.assets
    );
    ensure!(
        s.scratch.is_dir()
            && s.scratch.parent().is_some()
            && !s.scratch.starts_with(s.worker)
            && !s.worker.starts_with(s.scratch),
        "请选择独立的非 C 盘临时目录。"
    );
    ensure!(
        (1..=24).contains(&s.budget) && matches!(s.goal, "clear" | "perfect"),
        "无效的候选预算或目标。"
    );
    let budget = s.budget.to_string();
    let seed = s.seed.to_string();
    // Rust canonicalizes Windows paths as verbatim paths. The original Worker checks
    // manifest paths against ordinary drive paths; pass those only after validating
    // each path with local() above.
    let mut args = Vec::new();
    for (name, value) in [
        ("--stage", s.stage.to_owned()),
        ("--roster", crate::path_text(s.roster)),
        ("--levels", crate::path_text(s.levels)),
        ("--verify-with", crate::path_text(s.worker)),
        ("--package", crate::path_text(&r.package)),
        ("--goal", s.goal.to_owned()),
        ("--seed", seed),
        ("--max-evaluations", budget.clone()),
        ("--native-candidates", budget),
        ("--native-output", crate::path_text(out)),
    ] {
        args.push(name.into());
        args.push(value.into());
    }
    args.push("--json".into());
    Ok(args)
}

pub fn scratch_environment(cmd: &mut Command, dir: &Path) {
    for name in ["TEMP", "TMP", "TMPDIR", "DTNEXT_WORKER_SCRATCH"] {
        cmd.env(name, crate::path_text(dir));
    }
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONUTF8", "1");
}

pub enum Event {
    Line(String),
    Finished(Result<ExitStatus>),
    Cancelled,
}
pub struct Job {
    pub rx: mpsc::Receiver<Event>,
    pub cancel: Arc<AtomicBool>,
    supervisor: Option<thread::JoinHandle<()>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(task) = self.supervisor.take() {
            let _ = task.join();
        }
    }
}

pub fn start(mut cmd: Command, stdout_file: PathBuf) -> Job {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let supervisor = thread::spawn(move || {
        let result = (|| -> Result<_> {
            let stdout = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stdout_file)?;
            let mut stderr_file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(stdout_file.with_file_name("tool.log"))?;
            let mut process = cmd
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(Stdio::piped())
                .spawn()?;
            let stderr = process.stderr.take().context("日志管道不可用")?;
            let logger = tx.clone();
            let drain = thread::spawn(move || {
                for raw in BufReader::new(stderr)
                    .split(b'\n')
                    .map_while(std::result::Result::ok)
                {
                    use std::io::Write as _;
                    let _ = stderr_file
                        .write_all(&raw)
                        .and_then(|_| stderr_file.write_all(b"\n"));
                    let msg = String::from_utf8_lossy(&raw);
                    if logger
                        .send(Event::Line(msg.trim_end().chars().take(1800).collect()))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let status = loop {
                if let Some(status) = process.try_wait()? {
                    break Some(status);
                }
                if worker_cancel.load(Ordering::Relaxed) {
                    #[cfg(windows)]
                    {
                        let taskkill = PathBuf::from(
                            std::env::var_os("SystemRoot").context("SystemRoot 缺失")?,
                        )
                        .join("System32/taskkill.exe");
                        let success = command(&taskkill, Path::new("."))
                            .args(["/pid", &process.id().to_string(), "/t", "/f"])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()?
                            .success();
                        if !success && process.try_wait()?.is_none() {
                            bail!("无法取消求解进程");
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        process.kill()?;
                    }
                    process.wait()?;
                    break None;
                }
                thread::sleep(Duration::from_millis(120));
            };
            let _ = drain.join();
            Ok(status)
        })();
        let _ = tx.send(match result {
            Ok(Some(status)) => Event::Finished(Ok(status)),
            Ok(None) => Event::Cancelled,
            Err(e) => Event::Finished(Err(e)),
        });
    });
    Job {
        rx,
        cancel,
        supervisor: Some(supervisor),
    }
}

fn string<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("—")
}
pub fn solver_result(report: &Value) -> Result<Vec<String>> {
    ensure!(report["stageId"].is_string(), "求解器没有返回关卡结果");
    let native = &report["native"];
    let title = match string(report, "status") {
        "verified" if native["strictReplayed"] == true && native["status"] == "verified" => {
            "原生独立回放已达标"
        }
        "not-found" => "候选预算内未达标（不代表无解）",
        _ => "未能验证，不计为战败",
    };
    let mut out = vec![format!(
        "{} {} · {title}",
        string(report, "code"),
        string(report, "stageName")
    )];
    if native["gameResult"].is_number() {
        out.push(format!(
            "星级 {} · 生命 {}/{} · 漏敌 {}",
            native["battleRank"],
            native["remainingLife"],
            native["maxLife"],
            native["missedEnemies"]
        ));
    }
    if let Some(err) = native["error"].as_str() {
        out.push(err.chars().take(900).collect());
    }
    if let Some(squad) = report["squad"].as_array() {
        out.push("编队".into());
        for entry in squad {
            out.push(format!(
                "{} · {}",
                string(entry, "name"),
                string(entry, "skillName")
            ));
        }
    }
    if let Some(actions) = report["actions"].as_array() {
        out.push("操作时间线 · 秒 · 格子从左下角起算".into());
        for a in actions.iter().take(1024) {
            let name = a["name"].as_str().unwrap_or_else(|| string(a, "charId"));
            let action = match string(a, "type") {
                "deploy" => format!(
                    "部署 {name} ({}, {}) {}",
                    a["row"],
                    a["col"],
                    string(a, "facing")
                ),
                "skill" => format!("开技 {name} {}", string(a, "skillName")),
                "retreat" => format!("撤退 {name}"),
                typ => format!("{typ} {name}"),
            };
            out.push(format!(
                "{:8.3}  {action}",
                a["at"].as_f64().unwrap_or_default()
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn result_never_confuses_native_error_with_defeat() {
        let v = serde_json::json!({"stageId":"test","status":"unverified","native":{"error":"missing scene"}});
        let rows = solver_result(&v).unwrap();
        assert!(rows[0].contains("不计为战败"));
        assert_eq!(rows[1], "missing scene");
    }
    #[test]
    fn unconfirmed_solution_is_not_marked_verified() {
        let v = serde_json::json!({"stageId":"test","status":"verified","native":{"status":"verified"}});
        assert!(solver_result(&v).unwrap()[0].contains("未能验证"));
    }
}

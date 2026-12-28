#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Args, atomic, os::no_links};
use crate::{
    backend::{hex64, read_json},
    path_text,
    tool_catalog::{self, Tool},
    version_stamp::{self, STORE, digest},
};

mod build {
    use std::{
        fs,
        io::{BufRead, BufReader},
        path::{Path, PathBuf},
        process::Stdio,
        sync::LazyLock,
    };

    use anyhow::{Context, Result, ensure};
    use regex::Regex;
    use serde_json::Value;

    use super::{GROUPS, no_links, write};
    use crate::{
        backend, path_text,
        tool_catalog::{self, Tool},
        toolchain::Workspace,
        version_stamp,
    };

    pub(super) fn valid_version(version: &str) -> bool {
        static VERSION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?$").unwrap()
        });
        VERSION.is_match(version)
    }

    pub(super) fn valid_commit(commit: &str) -> bool {
        matches!(commit.len(), 40 | 64)
            && commit
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    fn source(repo: &Path) -> (Option<String>, bool) {
        let git = |args: &[&str]| {
            let out = backend::command(Path::new("git.exe"), repo)
                .arg("-c")
                .arg(format!(
                    "safe.directory={}",
                    path_text(repo).replace('\\', "/")
                ))
                .args(args)
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        let commit = git(&["rev-parse", "--verify", "HEAD"]).filter(|s| valid_commit(s));
        let dirty = commit.is_none()
            || git(&["status", "--porcelain", "--untracked-files=normal"])
                .is_none_or(|s| !s.is_empty());
        (commit, dirty)
    }

    fn stamp(
        repo: &Path,
        tool: &Tool,
        version: &str,
        commit: Option<&str>,
        dirty: bool,
    ) -> Result<()> {
        let path = repo.join(tool.windows);
        no_links(&path)?;
        let (data, paths) = version_stamp::local(repo, tool.id, &path, version, commit, dirty)?;
        for dest in paths {
            write(&dest, &data)?;
        }
        Ok(())
    }

    pub(super) fn run(repo: &Path, kind: &str) -> Result<Value> {
        ensure!(
            repo.join("Cargo.toml").is_file(),
            "请从完整源码目录构建服务与工具。"
        );
        let root = PathBuf::from(path_text(repo));
        let workspace = Workspace::discover(&root);
        let mut cargo = backend::command(&workspace.cargo, repo);
        cargo.args([
            "build",
            "--offline",
            "--locked",
            "--message-format=json-render-diagnostics",
        ]);
        tool_catalog::desktop_targets(&mut cargo, kind)?;
        workspace.configure(&mut cargo)?;
        cargo.env("CARGO_TARGET_DIR", root.join("target"));
        backend::scratch_environment(&mut cargo, &backend::subdirs(repo, &["tmp", "temp"])?);
        let (before, mut dirty) = source(repo);
        let mut child = cargo
            .stdout(Stdio::piped())
            .spawn()
            .context("无法启动 Cargo，请检查开发工具链")?;
        let reader = BufReader::new(child.stdout.take().context("无法读取 Cargo 输出")?);
        let mut artifacts = Vec::new();
        for line in reader.lines() {
            let line = line?;
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                eprintln!("{line}");
                continue;
            };
            if let Some(message) = event["message"]["rendered"].as_str() {
                eprint!("{message}");
            }
            if event["reason"] != "compiler-artifact" || event["fresh"] != false {
                continue;
            }
            let Some(version) = event["package_id"]
                .as_str()
                .and_then(|id| id.rsplit(['@', '#']).next())
                .filter(|s| valid_version(s))
            else {
                continue;
            };
            for path in event["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let path = Path::new(path);
                let Some(tool) = GROUPS.iter().flat_map(|g| g.tools()).find(|tool| {
                    path.file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case(tool.name()))
                }) else {
                    continue;
                };
                if fs::canonicalize(path).is_ok_and(|p| p == repo.join(tool.windows)) {
                    artifacts.push((tool, version.to_owned()));
                }
            }
        }
        ensure!(child.wait()?.success(), "构建失败，请查看本次构建日志。");
        if kind == "client-bridge" {
            dtnext_client_bridge::build_proxy(repo)?;
        }
        if !artifacts.is_empty() {
            let (after, changed) = source(repo);
            dirty |= changed || before != after;
            let commit = before.filter(|id| Some(id) == after.as_ref());
            for (tool, version) in artifacts {
                if let Err(error) = stamp(repo, &tool, &version, commit.as_deref(), dirty) {
                    eprintln!(
                        "未能标注 {} 的构建来源，版本目录仍显示文件指纹。{error:#}",
                        tool.id
                    );
                }
            }
        }
        Ok(Value::Null)
    }
}

struct Group {
    managed: bool,
    members: &'static [(&'static str, &'static str)],
}

// 首项是组标识，成员顺序也参与构建指纹。
const GROUPS: &[Group] = &[
    Group {
        managed: true,
        members: &[("server", "服务端"), ("data-package", "资源打包器")],
    },
    Group {
        managed: true,
        members: &[("base-plan", "基建规划器")],
    },
    Group {
        managed: true,
        members: &[("battle-plan", "离线战斗规划器")],
    },
    Group {
        managed: false,
        members: &[("bridge-cli", "客户端桥工具")],
    },
    Group {
        managed: false,
        members: &[("bridge-dll", "客户端桥 DLL（构建产物）")],
    },
    Group {
        managed: false,
        members: &[("gui", "Windows 桌面控制台")],
    },
];

fn component(id: &str) -> Result<(&'static Group, Tool)> {
    let group = GROUPS
        .iter()
        .find(|g| g.members.iter().any(|&(member, _)| member == id))
        .context("无法识别工具类型")?;
    Ok((group, tool_catalog::required(id)))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Artifact {
    id: String,
    name: String,
    sha256: String,
    size: u64,
    version: Option<String>,
    commit: Option<String>,
    dirty: Option<bool>,
    built_at: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema: u32,
    component: String,
    build_id: String,
    created_at: Option<String>,
    files: Vec<Artifact>,
}

fn fingerprint(group: &str, files: &[Artifact]) -> String {
    let mut hash = Sha256::new();
    hash.update(format!("schema=1\ncomponent={group}\n"));
    for file in files {
        hash.update(format!("{}={}\n", file.id, file.sha256));
    }
    format!("{:x}", hash.finalize())
}

fn object(path: &Path) -> Result<Value> {
    no_links(path)?;
    let value = read_json(path, 128 * 1024)?;
    ensure!(value.is_object(), "无法读取版本对象：{}", path_text(path));
    Ok(value)
}

fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    no_links(path)?;
    fs::create_dir_all(path.parent().context("版本目录无效")?)?;
    atomic(path, &serde_json::to_vec(value)?)
}

fn artifact(repo: &Path, tool: &Tool) -> Result<Option<Artifact>> {
    let path = repo.join(tool.windows);
    no_links(&path)?;
    if !path.try_exists()? || !path.is_file() {
        return Ok(None);
    }
    let (size, sha256) = digest(&path)?;
    let mut file = Artifact {
        id: tool.id.into(),
        name: tool.name().into(),
        sha256,
        size,
        version: None,
        commit: None,
        dirty: None,
        built_at: None,
    };
    // 来源标注缺失或陈旧时仍展示真实的二进制指纹。
    for stamp in version_stamp::paths(repo, &file.id, &path, &file.sha256) {
        let Ok(v) = object(&stamp) else { continue };
        if v["schema"] == 1
            && v["id"] == file.id
            && v["sha256"] == file.sha256
            && v["size"] == size
            && v["dirty"].is_boolean()
            && v["version"].as_str().is_some_and(build::valid_version)
            && (v["commit"].is_null() || v["commit"].as_str().is_some_and(build::valid_commit))
            && v["builtAt"].as_str().is_some_and(|s| {
                (10..=40).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || b":T.Z+-".contains(&b))
            })
        {
            file.version = v["version"].as_str().map(str::to_owned);
            file.commit = v["commit"].as_str().map(str::to_owned);
            file.dirty = v["dirty"].as_bool();
            file.built_at = v["builtAt"].as_str().map(str::to_owned);
            break;
        }
    }
    Ok(Some(file))
}

impl Group {
    fn id(&self) -> &'static str {
        self.members[0].0
    }

    fn tools(&self) -> impl Iterator<Item = Tool> {
        self.members
            .iter()
            .map(|&(id, _)| tool_catalog::required(id))
    }

    fn stock(&self, repo: &Path) -> Result<Option<Manifest>> {
        let mut files = Vec::new();
        for tool in self.tools() {
            let Some(file) = artifact(repo, &tool)? else {
                return Ok(None);
            };
            files.push(file);
        }
        Ok(Some(Manifest {
            schema: 1,
            component: self.id().into(),
            build_id: fingerprint(self.id(), &files),
            created_at: None,
            files,
        }))
    }

    fn pointer(&self, repo: &Path) -> PathBuf {
        repo.join(STORE)
            .join("active")
            .join(format!("{}.json", self.id()))
    }

    fn selected(&self, repo: &Path) -> Result<Option<String>> {
        if !self.managed {
            return Ok(None);
        }
        let path = self.pointer(repo);
        no_links(&path)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let choice = object(&path)?;
        ensure!(
            choice["schema"] == 1 && choice["component"] == self.id(),
            "构建选择记录与组件不匹配"
        );
        let id = choice["buildId"]
            .as_str()
            .filter(|id| hex64(id))
            .context("构建指纹无效")?;
        Ok(Some(id.into()))
    }

    fn archives(&self, repo: &Path) -> PathBuf {
        repo.join(STORE).join("archives").join(self.id())
    }

    fn archived(&self, repo: &Path, id: &str, verify: bool) -> Result<Manifest> {
        ensure!(hex64(id), "归档版本 ID 无效。");
        let dir = self.archives(repo).join(id);
        let manifest: Manifest =
            serde_json::from_value(object(&dir.join("manifest.json"))?).context("归档清单无效")?;
        ensure!(
            manifest.schema == 1
                && manifest.component == self.id()
                && manifest.build_id == id
                && manifest.files.len() == self.members.len(),
            "归档清单与所选构建不匹配"
        );
        for (file, tool) in manifest.files.iter().zip(self.tools()) {
            ensure!(
                file.name == tool.name()
                    && file.id == tool.id
                    && file.size > 0
                    && hex64(&file.sha256),
                "归档包含不受支持的文件。"
            );
            let path = dir.join(tool.name());
            no_links(&path)?;
            let meta = path.metadata()?;
            ensure!(
                meta.is_file() && meta.len() == file.size,
                "归档文件大小不匹配：{}",
                tool.name()
            );
            if verify {
                let (size, hash) = digest(&path)?;
                ensure!(
                    hash == file.sha256 && size == file.size,
                    "归档文件哈希不匹配：{}",
                    tool.name()
                );
            }
        }
        ensure!(
            fingerprint(self.id(), &manifest.files) == id,
            "归档版本指纹不匹配。"
        );
        Ok(manifest)
    }

    fn history(&self, repo: &Path) -> Result<Vec<Manifest>> {
        let dir = self.archives(repo);
        let mut results = Vec::new();
        if !self.managed {
            return Ok(results);
        }
        no_links(&dir)?;
        if dir.is_dir() {
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let Some(id) = entry.file_name().into_string().ok().filter(|id| hex64(id)) else {
                    continue;
                };
                match self.archived(repo, &id, false) {
                    Ok(manifest) => results.push(manifest),
                    Err(e) => eprintln!("已跳过归档 {id}：{e:#}"),
                }
            }
            results.sort_by(|a, b| a.build_id.cmp(&b.build_id));
        }
        Ok(results)
    }

    fn archive(&self, repo: &Path, expected: &str) -> Result<()> {
        let mut stock = self
            .stock(repo)?
            .context("缺少此版本所需的本机工具；请先完整构建。")?;
        ensure!(stock.build_id == expected, "构建产物已变化，请刷新后重试。");
        let root = self.archives(repo);
        let dir = root.join(&stock.build_id);
        no_links(&dir)?;
        if dir.try_exists()? {
            self.archived(repo, &stock.build_id, true)?;
            return Ok(());
        }
        fs::create_dir_all(&root)?;
        let stage = tempfile::Builder::new()
            .prefix(".stage-")
            .tempdir_in(root)?;
        for (tool, file) in self.tools().zip(&stock.files) {
            let dest = stage.path().join(tool.name());
            fs::copy(repo.join(tool.windows), &dest)?;
            let (size, hash) = digest(&dest)?;
            ensure!(
                hash == file.sha256 && size == file.size && size > 0,
                "归档时构建产物已变化。"
            );
        }
        stock.created_at = Some(chrono::Utc::now().to_rfc3339());
        write(&stage.path().join("manifest.json"), &stock)?;
        fs::rename(stage.path(), dir)?;
        Ok(())
    }

    fn change(&self, repo: &Path, expected: &str, selection: Option<&str>) -> Result<()> {
        let selected = self.selected(repo)?;
        let stock = if selected.is_none() || selection.is_none() {
            self.stock(repo)?
        } else {
            None
        };
        let current = selected
            .as_deref()
            .or_else(|| stock.as_ref().map(|m| m.build_id.as_str()));
        ensure!(
            current.unwrap_or("none") == expected,
            "当前版本已变化。请刷新后重新确认。"
        );
        let pointer = self.pointer(repo);
        if let Some(id) = selection {
            self.archived(repo, id, true)?;
            write(
                &pointer,
                &json!({"schema":1,"component":self.id(),"buildId":id}),
            )?;
        } else {
            ensure!(stock.is_some(), "默认构建不完整，无法恢复。");
            if selected.is_some() {
                fs::remove_file(pointer)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn tool_binary(repo: &Path, id: &str) -> Result<PathBuf> {
    let (group, tool) = component(id)?;
    if let Some(build) = group.selected(repo)? {
        group.archived(repo, &build, true)?;
        return Ok(group.archives(repo).join(build).join(tool.name()));
    }
    let path = repo.join(tool.windows);
    no_links(&path)?;
    Ok(path)
}

fn catalogue(repo: &Path) -> Result<Value> {
    let mut rows = Vec::new();
    for group in GROUPS {
        let stock = group.stock(repo)?;
        let archives = group.history(repo)?;
        let choice = group.selected(repo);
        let selected = choice.as_ref().ok().and_then(Option::as_deref);
        let selection_id = choice.is_ok().then(|| {
            selected
                .or_else(|| stock.as_ref().map(|m| m.build_id.as_str()))
                .unwrap_or("none")
        });
        let archived = selected
            .map(|id| {
                archives
                    .iter()
                    .find(|m| m.build_id == id)
                    .context("所选归档缺失或无效")
            })
            .transpose();
        let issue = choice
            .as_ref()
            .err()
            .or_else(|| archived.as_ref().err())
            .map(|e| format!("{e:#}"));
        let active = if issue.is_some() {
            None
        } else {
            archived.ok().flatten().or(stock.as_ref())
        };
        for &(id, label) in group.members {
            rows.push(json!({
                "id":id, "label":label, "managed":group.managed && group.id() == id,
                "selected":selected.is_some(), "selectionId":selection_id,
                "active":active, "installed":stock, "archives":archives, "issue":issue,
            }));
        }
    }
    Ok(json!({"schema":1, "components":rows}))
}

pub(super) fn maintenance(args: &Args) -> Result<Value> {
    build::run(args.repo(), args.req("Kind")?)
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let repo = args.repo();
    let action = args.req("Action")?;
    if action == "list" {
        return catalogue(repo);
    }
    let (group, tool) = component(args.req("Component")?)?;
    ensure!(
        group.managed && group.id() == tool.id,
        "此组件不可独立切换。服务端和资源打包器应一起切换。"
    );
    let store = repo.join(STORE);
    let lock = store.join("catalogue.lock");
    no_links(&lock)?;
    fs::create_dir_all(store)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    options.share_mode(0);
    let _lease = options
        .open(lock)
        .context("另一个版本管理操作正在运行，请稍后重试。")?;
    match action {
        "archive" => group.archive(repo, args.req("BuildId")?)?,
        "activate" => group.change(
            repo,
            args.req("ExpectedActiveId")?,
            Some(args.req("BuildId")?),
        )?,
        "default" => group.change(repo, args.req("ExpectedActiveId")?, None)?,
        _ => bail!("未知版本操作"),
    }
    catalogue(repo)
}

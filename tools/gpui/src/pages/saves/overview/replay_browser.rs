//! 录像选择和回执绑定；只读，不替换游戏资源。
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RecordKey {
    pub stage: String,
    pub record: String,
    pub uid: String,
    pub origin: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub slot: String,
    pub path: PathBuf,
    pub service: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Export,
    Verify(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub key: RecordKey,
    pub scope: Scope,
    pub directory: PathBuf,
    pub action: Action,
}

#[derive(Default)]
pub(super) struct Browser {
    pub selected: Option<RecordKey>,
    pub pending: Option<Request>,
    pub ready: Option<Ready>,
    pub check: Option<(PathBuf, bool)>,
}

pub(super) struct Ready {
    pub request: Request,
    pub hash: String,
}

impl Ready {
    pub fn path(&self) -> PathBuf {
        self.request.directory.join("journal.json")
    }
}

impl Browser {
    pub fn select(&mut self, key: RecordKey) {
        if self.selected.as_ref() != Some(&key) {
            self.pending = None;
            self.ready = None;
            self.check = None;
            self.selected = Some(key);
        }
    }

    pub fn pending(&self, scope: &Scope, directory: &Path) -> Result<&Request> {
        self.pending
            .as_ref()
            .filter(|req| {
                &req.scope == scope
                    && req.directory == directory
                    && self.selected.as_ref() == Some(&req.key)
            })
            .context("回执已过期，未更改当前录像选择")
    }

    pub fn finish_resources(
        &mut self,
        scope: &Scope,
        directory: &Path,
        root: &Path,
        receipt: &Value,
        success: bool,
    ) -> Result<bool> {
        // Reject an obsolete directory/selection before mutating any guidance.
        let verified = self
            .pending(scope, directory)?
            .accept_resources(root, receipt, success)?;
        self.check = Some((root.to_path_buf(), verified));
        self.pending = None;
        Ok(verified)
    }

    pub fn ready(&self, scope: &Scope) -> Result<&Ready> {
        self.ready
            .as_ref()
            .filter(|r| &r.request.scope == scope && self.selected.as_ref() == Some(&r.request.key))
            .context("没有可打开的当前录像，请重新提取")
    }
}

impl Request {
    pub fn accept_export(&self, receipt: &Value) -> Result<Ready> {
        ensure!(
            self.action == Action::Export
                && receipt["status"] == "exported"
                && receipt["stageId"] == self.key.stage
                && receipt["recordId"] == self.key.record
                && receipt["uid"] == self.key.uid,
            "录像回执的关卡、记录或玩家与选择不符"
        );
        if self.scope.service.is_some() {
            ensure!(receipt["source"] == "live", "运行态录像回执来源不符");
        } else {
            ensure!(
                receipt["seq"].is_u64() && receipt["origin"] == self.key.origin,
                "快照录像来源不符"
            );
        }
        let path = receipt["path"].as_str().context("录像回执缺少文件路径")?;
        let hash = receipt["journalSha256"]
            .as_str()
            .filter(|h| crate::backend::hex64(h))
            .context("录像回执缺少 Journal 指纹")?;
        let expected = self.directory.join("journal.json");
        ensure!(
            crate::backend::local(path)? == expected
                && expected.symlink_metadata()?.file_type().is_file(),
            "录像文件不属于本次提取"
        );
        let ready = Ready {
            request: self.clone(),
            hash: hash.into(),
        };
        ready.read()?;
        Ok(ready)
    }

    pub fn accept_resources(&self, root: &Path, receipt: &Value, success: bool) -> Result<bool> {
        ensure!(
            self.action == Action::Verify(root.to_path_buf()),
            "资源目录已变化，请重新核对"
        );
        if !success {
            ensure!(receipt["ok"] == false, "资源核对结果不可读");
            return Ok(false);
        }
        let identity =
            ExactRelease::of(&self.key.origin).context("录像没有可核对的原始发布身份")?;
        let actual = &receipt["release"];
        ensure!(
            receipt["ok"] == true
                && actual["verified"] == true
                && actual["releaseId"] == identity.id
                && receipt["contentHash"] == identity.hash
                && actual["clientVersion"] == self.key.origin["release"]["clientVersion"]
                && actual["resVersion"] == self.key.origin["release"]["resVersion"],
            "资源包与开战时身份不一致"
        );
        Ok(true)
    }
}

impl Ready {
    pub fn read(&self) -> Result<Value> {
        let path = self.path();
        ensure!(
            path.symlink_metadata()?.file_type().is_file() && path.canonicalize()? == path,
            "Journal 已移动或指向其他文件"
        );
        let bytes = crate::backend::read_limit(&path, 16 * 1024 * 1024)?;
        ensure!(
            dtnext_data::resources::sha256(&bytes) == self.hash,
            "Journal 已变化，请重新提取"
        );
        let value: Value = dtnext_json::from_slice(&bytes)?;
        let journal = value.get("journal").unwrap_or(&value);
        ensure!(
            journal["metadata"]["stageId"] == self.request.key.stage
                && journal["logs"].is_array()
                && journal["squad"].is_array(),
            "Journal 关卡或结构不符"
        );
        Ok(value)
    }
}

pub(super) struct ExactRelease<'a> {
    pub id: &'a str,
    pub hash: &'a str,
}

impl<'a> ExactRelease<'a> {
    pub fn of(origin: &'a Value) -> Option<Self> {
        let hash = origin["contentHash"]
            .as_str()
            .filter(|h| crate::backend::hex64(h))?;
        let id = origin["release"]["releaseId"]
            .as_str()
            .filter(|id| crate::backend::hex64(id))?;
        origin["customContentHash"]
            .is_null()
            .then_some(Self { id, hash })
    }

    pub fn manifest(&self, root: &Path) -> PathBuf {
        root.join("releases").join(self.id).join("release.json")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Guidance {
    Unknown,
    PackageOnly,
    Custom,
    Unscanned,
    Missing,
    Unchecked,
    Verified,
    Failed,
}

impl Browser {
    pub fn guidance(&self, origin: &Value, root: Option<&Path>) -> Guidance {
        let Some(identity) = ExactRelease::of(origin) else {
            return if !origin["customContentHash"].is_null() {
                Guidance::Custom
            } else if origin["contentHash"].is_string() {
                Guidance::PackageOnly
            } else {
                Guidance::Unknown
            };
        };
        let Some(root) = root else {
            return Guidance::Unscanned;
        };
        match identity.manifest(root).try_exists() {
            Ok(false) => Guidance::Missing,
            Err(_) => Guidance::Failed,
            Ok(true) => match self.check.as_ref().filter(|(dir, _)| dir == root) {
                Some((_, true)) => Guidance::Verified,
                Some((_, false)) => Guidance::Failed,
                None => Guidance::Unchecked,
            },
        }
    }
}

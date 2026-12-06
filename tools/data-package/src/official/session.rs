//! 官服会话：uid / secret / seqnum 请求头，序号先落盘再发送。
//!
//! 会话文件是可移植的 JSON：`{ "uid": "...", "secret": "...", "seqnum": 1,
//! "base_url": "https://ak-gs-gf.hypergryph.com" }`，`base_url` 可省略。
//! 传输结果不确定时留下 `pending_seqnum`，要求用户重新登录，绝不自动重放旧序号。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE};
use reqwest::Url;
use serde_json::{json, Value};

use super::{
    nonnegative_integer, GAME_API, MAX_RESPONSE_BYTES, MAX_SESSION_BYTES, UNITY_VERSION, USER_AGENT,
};

struct SessionLock {
    _file: File,
}

pub(crate) struct Session {
    path: PathBuf,
    document: Value,
    base_url: Url,
    uid: HeaderValue,
    secret: HeaderValue,
    seqnum: u64,
    _lock: SessionLock,
}

impl Session {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .context("官服会话路径缺少文件名")?
            .to_string_lossy();
        let lock_path = path.with_file_name(format!("{name}.lock"));
        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .context("创建官服会话锁文件失败")?;
        fs2::FileExt::try_lock_exclusive(&lock_file)
            .context("无法独占官服会话；该会话正被其它进程使用")?;
        // OS 文件锁随句柄关闭自动释放，进程崩溃不需要手工删除锁文件。
        let lock = SessionLock { _file: lock_file };
        let mut bytes = Vec::new();
        File::open(path)
            .context("读取官服会话文件失败")?
            .take(MAX_SESSION_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("读取官服会话文件失败")?;
        if bytes.len() as u64 > MAX_SESSION_BYTES {
            bail!("官服会话文件超过 64 KiB");
        }
        let document: Value = serde_json::from_slice(&bytes).context("官服会话不是有效 JSON")?;
        let object = document.as_object().context("官服会话必须是 JSON 对象")?;
        if object.contains_key("pending_seqnum") {
            bail!(
                "官服会话有未确认请求；请重新登录以取得新的 uid/secret/seqnum 后再同步"
            );
        }
        let uid = object
            .get("uid")
            .and_then(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_u64().map(|uid| uid.to_string()))
            })
            .filter(|value| !value.is_empty())
            .context("官服会话缺少有效 uid")?;
        let secret = object
            .get("secret")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .context("官服会话缺少 secret")?;
        let seqnum = object
            .get("seqnum")
            .and_then(nonnegative_integer)
            .context("官服会话 seqnum 必须是非负整数或十进制字符串")?;
        let base = match object.get("base_url") {
            Some(value) => value.as_str().context("base_url 必须是字符串")?,
            None => GAME_API,
        };
        let base_url = Url::parse(base).context("官服会话 base_url 非法")?;
        if !matches!(base_url.scheme(), "https" | "http")
            || base_url.host_str().is_none()
            || !base_url.username().is_empty()
            || base_url.password().is_some()
            || base_url.query().is_some()
            || base_url.fragment().is_some()
            || !matches!(base_url.path(), "" | "/")
        {
            bail!("base_url 必须是无路径、凭据、查询或片段的 HTTP(S) 源站 URL");
        }
        let mut uid = HeaderValue::from_str(&uid).context("官服会话 uid 不能用作 HTTP 头")?;
        let mut secret =
            HeaderValue::from_str(secret).context("官服会话 secret 不能用作 HTTP 头")?;
        uid.set_sensitive(true);
        secret.set_sensitive(true);
        Ok(Self {
            path: path.to_path_buf(),
            document,
            base_url,
            uid,
            secret,
            seqnum,
            _lock: lock,
        })
    }

    /// 写入一份新会话（登录产物）；旧文件的权限沿用，便于收紧到仅本机可读。
    pub(crate) fn write(path: &Path, document: &Value) -> Result<()> {
        let name = path.file_name().context("官服会话路径缺少文件名")?;
        let temporary = path.with_file_name(format!(
            "{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id()
        ));
        let bytes = serde_json::to_vec_pretty(document).context("编码官服会话失败")?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context("创建官服会话临时文件失败；确认是否遗留同名 .tmp 文件")?;
        let result = (|| {
            if let Ok(meta) = fs::metadata(path) {
                file.set_permissions(meta.permissions())?;
            }
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, path)?;
            Ok::<(), anyhow::Error>(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.context("写入官服会话失败")
    }

    fn save(&self) -> Result<()> {
        let name = self.path.file_name().context("官服会话文件名缺失")?;
        let temporary = self.path.with_file_name(format!(
            "{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id()
        ));
        let bytes = serde_json::to_vec_pretty(&self.document).context("编码官服会话失败")?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context("创建官服会话临时文件失败；确认是否遗留同名 .tmp 文件")?;
        let result = (|| {
            file.set_permissions(fs::metadata(&self.path)?.permissions())?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.path)?;
            Ok::<(), anyhow::Error>(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.context("持久化官服序号失败；停止同步，未发布资源")
    }

    pub(crate) fn post(&mut self, client: &Client, path: &str, body: Value) -> Result<Value> {
        let reserved = self.seqnum.checked_add(1).context("官服 seqnum 已溢出")?;
        let request = client
            .post(self.base_url.join(path).context("官服端点 URL 非法")?)
            .header("uid", self.uid.clone())
            .header("secret", self.secret.clone())
            .header("seqnum", self.seqnum.to_string())
            .header("X-Unity-Version", UNITY_VERSION)
            .header(USER_AGENT, USER_AGENT)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "*/*")
            .body(serde_json::to_vec(&body)?)
            .build()
            .with_context(|| format!("构造官服请求失败：{path}"))?;

        // 先持久化预留，再发送。超时/断连或进程崩溃后不能自动重放旧 seqnum。
        self.document["pending_seqnum"] = json!(self.seqnum);
        self.document["seqnum"] = json!(reserved);
        self.save()?;
        self.seqnum = reserved;
        let response = client.execute(request).map_err(|error| {
            anyhow::anyhow!(
                "官服请求失败：{path}（{}）；序号已预留，请重新登录后重试",
                error.without_url()
            )
        })?;
        let status = response.status();
        let returned = response
            .headers()
            .get("seqnum")
            .map(|value| {
                value
                    .to_str()
                    .ok()
                    .and_then(|value| value.parse::<u64>().ok())
                    .context("官服响应 seqnum 非法；保留未确认请求标记")
            })
            .transpose()?;
        if let Some(next) = returned {
            // 旧同步器将响应 seqnum 直接用于下次请求，不再次 +1。
            if next < reserved {
                bail!("官服响应序号未推进：{path}；保留未确认请求标记，请重新登录");
            }
            self.seqnum = next;
            self.document["seqnum"] = json!(next);
            self.document
                .as_object_mut()
                .context("官服会话对象丢失")?
                .remove("pending_seqnum");
            self.save()?;
        }
        if !status.is_success() {
            bail!("官服 HTTP {}：{path}；未重试", status.as_u16());
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("读取官服响应失败：{path}；未重试"))?;
        if bytes.len() as u64 > MAX_RESPONSE_BYTES {
            bail!("官服响应超过 32 MiB：{path}");
        }
        let value: Value =
            serde_json::from_slice(&bytes).with_context(|| format!("官服响应不是 JSON：{path}"))?;
        let object = value
            .as_object()
            .with_context(|| format!("官服响应必须是对象：{path}"))?;
        for field in ["code", "statusCode"] {
            if let Some(code) = object.get(field) {
                if !matches!(nonnegative_integer(code), Some(0 | 200)) {
                    // 不回显响应正文，其中可能含账号信息或服务端凭据。
                    bail!("官服返回业务错误（{field}）：{path}；未重试");
                }
            }
        }
        if returned.is_none() {
            // 兼容旧协议没有 seqnum 响应头的成功载荷；失败时始终保留 pending。
            self.document
                .as_object_mut()
                .context("官服会话对象丢失")?
                .remove("pending_seqnum");
            self.save()?;
        }
        Ok(value)
    }
}

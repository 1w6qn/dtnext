//! 用户显式提供官服会话时获取只读资源快照，不执行登录或账号写操作。
//!
//! 协议依据：DoctorateTs/scripts/official-api.ts 与
//! app/ops/admin/official-ops.ts 的 OfficialSession；商店字段依据
//! docs/research/official-shop-payloads.md 和 shop-read-spec.md。
//! 返回的是抓取账号当时可见的商品快照，不声称是官方完整商品配置。
//! REP/Social/GP 的库存或可见性依赖账号，LMTGS 由本地规则生成，均不导入。
//! AllProductList 属于 U8 认证域，不能使用这里的 GS secret 获取。

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use dtnext_data::Package;
use reqwest::blocking::Client;
use reqwest::header::{HeaderValue, CONTENT_TYPE, USER_AGENT};
use reqwest::Url;
use serde_json::{json, Map, Value};

const GAME_API: &str = "https://ak-gs-gf.hypergryph.com";
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SESSION_BYTES: u64 = 64 * 1024;

struct SessionLock {
    _file: File,
}

struct Session {
    path: PathBuf,
    document: Value,
    base_url: Url,
    uid: HeaderValue,
    secret: HeaderValue,
    seqnum: u64,
    _lock: SessionLock,
}

fn nonnegative_integer(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

impl Session {
    fn open(path: &Path) -> Result<Self> {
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
            .context("无法独占官服会话；该会话正被其它更新进程使用")?;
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
                "官服会话有未确认请求；请取得新的 uid/secret/seqnum 并移除 pending_seqnum 后再同步"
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

    fn post(&mut self, client: &Client, path: &str, body: Value) -> Result<Value> {
        let reserved = self.seqnum.checked_add(1).context("官服 seqnum 已溢出")?;
        let request = client
            .post(self.base_url.join(path).context("官服端点 URL 非法")?)
            .header("uid", self.uid.clone())
            .header("secret", self.secret.clone())
            .header("seqnum", self.seqnum.to_string())
            .header("X-Unity-Version", "2017.4.39f1")
            .header(
                USER_AGENT,
                "Dalvik/2.1.0 (Linux; U; Android 6.0.1; X Build/V417IR)",
            )
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(30))
            .body(serde_json::to_vec(&body)?)
            .build()
            .with_context(|| format!("构造官服请求失败：{path}"))?;

        // 先持久化预留，再发送。超时/断连或进程崩溃后不能自动重放旧 seqnum。
        self.document["pending_seqnum"] = json!(self.seqnum);
        self.document["seqnum"] = json!(reserved);
        self.save()?;
        self.seqnum = reserved;
        let response = client.execute(request).map_err(|error| {
            anyhow!(
                "官服请求失败：{path}（{}）；序号已预留，请刷新会话后重试",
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
                bail!("官服响应序号未推进：{path}；保留未确认请求标记，请刷新会话");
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
            bail!("官服 HTTP {}：{path}；未重试或发布资源", status.as_u16());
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
                    bail!("官服返回业务错误（{field}）：{path}；未重试或发布资源");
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

fn active_pools(package: Option<&Package>) -> Result<Vec<String>> {
    let Some(package) = package else {
        return Ok(Vec::new());
    };
    let keys = package
        .keys("gacha_table", "GachaPoolClient")
        .context("内容包缺少 gacha_table.GachaPoolClient 索引，不能同步寻访详情")?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
    let mut pools = Vec::new();
    for key in keys {
        let Some(record) = package.record("gacha_table", "GachaPoolClient", &key) else {
            continue;
        };
        let (Some(open), Some(end)) = (record.i64("OpenTime"), record.i64("EndTime")) else {
            continue;
        };
        if open > now || end <= now {
            continue;
        }
        // 当前官方 schema 没有此字段，旧官方同步器固定请求 ALL=0；
        // GachaDetailData.cs 的非零值是自选前/后分组，不猜测其状态。
        if record.i64("GachaObjGroupType").unwrap_or(0) != 0 {
            bail!("开放卡池 {key} 使用尚未支持的 GachaObjGroupType，停止发布");
        }
        let pool_id = record
            .str("GachaPoolId")
            .filter(|id| !id.is_empty())
            .with_context(|| format!("开放卡池 {key} 缺少 GachaPoolId"))?;
        if pool_id != key {
            bail!("开放卡池索引与 GachaPoolId 不一致：{key}");
        }
        pools.push(pool_id.to_owned());
    }
    pools.sort();
    pools.dedup();
    Ok(pools)
}

/// 获取经确认的官服商店视图与当前开放池详情；任一失败均不返回部分批次。
///
/// session JSON：`{ "uid":"...", "secret":"...", "seqnum":1,
/// "base_url":"https://ak-gs-gf.hypergryph.com" }`，其中 base_url 可省略。
/// 文件会原子写回序号；调用期间不得让其它客户端使用同一会话。
/// 传输结果不确定时留下 pending_seqnum，要求用户刷新会话，绝不自动重放。
/// 返回的 key 可直接写入配置库；无内容包或无开放池时保留原详情，不返回空覆盖。
pub fn fetch(
    client: &Client,
    session_path: &Path,
    package: Option<&Package>,
) -> Result<BTreeMap<String, Value>> {
    let pools = active_pools(package)?;
    let mut session = Session::open(session_path)?;
    let mut resources = BTreeMap::new();
    // 仅保留已确认的资源字段；delta/newFlag/lastClick 等玩家字段不会进入配置库。
    let endpoints: &[(&str, &str, &[(&str, bool)])] = &[
        (
            "High",
            "/shop/getHighGoodList",
            &[("goodList", true), ("progressGoodList", false)],
        ),
        (
            "Classic",
            "/shop/getClassicGoodList",
            &[("goodList", true), ("progressGoodList", false)],
        ),
        (
            "Low",
            "/shop/getLowGoodList",
            &[("goodList", true), ("groups", true), ("groupsInfo", true)],
        ),
        ("EPGS", "/shop/getEPGSGoodList", &[("goodList", true)]),
        ("Skin", "/shop/getSkinGoodList", &[("goodList", true)]),
        (
            "Furni",
            "/shop/getFurniGoodList",
            &[("goods", true), ("groups", true)],
        ),
        ("Cash", "/shop/getCashGoodList", &[("goodList", true)]),
        ("Extra", "/shop/getExtraGoodList", &[("goodList", true)]),
    ];
    for (name, path, fields) in endpoints {
        let body = if *name == "Skin" {
            json!({ "charIdList": [] })
        } else {
            json!({})
        };
        let value = session.post(client, path, body)?;
        let mut snapshot = Map::new();
        for (field, array) in *fields {
            let item = value
                .get(*field)
                .filter(|item| {
                    if *array {
                        item.is_array()
                    } else {
                        item.is_object()
                    }
                })
                .with_context(|| format!("官服商店响应缺少有效 {field}：{path}"))?;
            snapshot.insert((*field).to_owned(), item.clone());
        }
        if *name == "Low" {
            for field in ["shopEndTime", "type"] {
                let item = value
                    .get(field)
                    .filter(|item| item.is_i64())
                    .with_context(|| format!("官服商店响应缺少整数 {field}：{path}"))?;
                snapshot.insert(field.to_owned(), item.clone());
            }
        }
        resources.insert(format!("shop/{name}GoodList.json"), Value::Object(snapshot));
    }
    if !pools.is_empty() {
        let mut details = Map::new();
        for pool_id in pools {
            let value = session.post(
                client,
                "/gacha/getPoolDetail",
                json!({ "poolId": pool_id, "gachaObjGroupType": 0 }),
            )?;
            if let Some(group) = value.get("gachaObjGroupType") {
                if nonnegative_integer(group) != Some(0) {
                    bail!("官服卡池 {pool_id} 返回尚未支持的 gachaObjGroupType");
                }
            }
            let detail = value
                .get("detailInfo")
                .filter(|value| {
                    value.is_object() && value.get("availCharInfo").is_some_and(Value::is_object)
                })
                .with_context(|| format!("官服卡池 {pool_id} 缺少有效 detailInfo/availCharInfo"))?;
            details.insert(pool_id, detail.clone());
        }
        resources.insert(
            "gacha/gacha_detail_table.json".to_owned(),
            json!({ "details": details }),
        );
    }
    Ok(resources)
}

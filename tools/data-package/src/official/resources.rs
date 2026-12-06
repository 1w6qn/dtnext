//! 用户显式提供官服会话时获取只读资源快照，不执行登录或账号写操作。
//!
//! 协议依据：DoctorateTs/scripts/official-api.ts 与
//! app/ops/admin/official-ops.ts 的 OfficialSession；商店字段依据
//! docs/research/official-shop-payloads.md 和 shop-read-spec.md。
//! 返回的是抓取账号当时可见的商品快照，不声称是官方完整商品配置。
//! REP/Social/GP 的库存或可见性依赖账号，LMTGS 由本地规则生成，均不导入。
//! AllProductList 属于 U8 认证域，不能使用这里的 GS secret 获取。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use reqwest::blocking::Client;
use serde_json::{json, Map, Value};

use super::{nonnegative_integer, Session};

/// 内容包里当前开放的一个寻访池。
pub(crate) struct Pool {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) open: i64,
    pub(crate) end: i64,
}

/// 按内容包的 `gacha_table.GachaPoolClient` 列出此刻开放的寻访池。
pub(crate) fn open_pools(package: &Package) -> Result<Vec<Pool>> {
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
        pools.push(Pool {
            id: pool_id.to_owned(),
            name: record.str("GachaPoolName").unwrap_or(pool_id).to_owned(),
            open,
            end,
        });
    }
    pools.sort_by(|a, b| a.id.cmp(&b.id));
    pools.dedup_by(|a, b| a.id == b.id);
    Ok(pools)
}

fn active_pools(package: Option<&Package>) -> Result<Vec<String>> {
    let Some(package) = package else {
        return Ok(Vec::new());
    };
    Ok(open_pools(package)?
        .into_iter()
        .map(|pool| pool.id)
        .collect())
}

/// 获取经确认的官服商店视图与当前开放池详情；任一失败均不返回部分批次。
///
/// session JSON：`{ "uid":"...", "secret":"...", "seqnum":1,
/// "base_url":"https://ak-gs-gf.hypergryph.com" }`，其中 base_url 可省略。
/// 文件会原子写回序号；调用期间不得让其它客户端使用同一会话。
/// 传输结果不确定时留下 pending_seqnum，要求用户刷新会话，绝不自动重放。
/// 返回的 key 可直接写入配置库；无内容包或无开放池时保留原详情，不返回空覆盖。
pub(crate) fn fetch(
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

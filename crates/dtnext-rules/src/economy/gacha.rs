//! 高级寻访（headhunting）：/gacha/advancedGacha、/gacha/tenAdvancedGacha、
//! /gacha/getPoolDetail、/gacha/choosePoolUp、/gacha/getFreeChar。
//!
//! 语义对照参考实现 D:/develop/DoctorateTs/app/game/modules/gacha/（logic.ts + gacha.ts +
//! limit-gacha.ts + kernel/util/gacha-up-list.ts）：
//! - 消耗：单抽 Diamond→合成玉 600（BOOT 池 380）/ 单抽券 / 限定免费次数 / 道具；
//!   十连 Diamond→6000（BOOT 3800）/ 十连券 / 单抽券×10 / 中坚券 / 组合券或道具列表。
//!   先校验余额再扣费，非法券种与空消耗一律 400（防免费抽）。
//! - 限定十连券：内容包 gacha_table.LimitTenGachaItem（ItemId→EndTime）按当前 LIMITED 池
//!   LMTGSID 后缀（LMTGS_COIN_<n> ↔ 券 id 后缀）匹配；十连 useTkt=TenTicket 时优先扣持有
//!   的当期有效限定券，否则回退 TKT_GACHA_10；组合券 itemList 中的限定券须存在、未过期且
//!   与当前池匹配，且整单价值须覆盖 10 抽（防单抽券/道具少付白拿），非抽卡货币一律 400。
//! - 概率：六星基础 = 详情 availCharInfo 中 rarityRank=5 的 totalPercent（0.02）；
//!   连续 50 抽未出六星后每抽 +2%；一次性五星保底在累计抽数恰达 maxCnt（默认 10）、
//!   保底仍可用（avail）且本次未出五星及以上时升到五★。
//! - 保底账本：官方字段 gacha.normal[poolId].{cnt,maxCnt,rarity,avail} 保留原义
//!   （cnt 为累计抽数、只增不减；avail 为一次性五星保底是否可用）；
//!   DN 扩展字段 nonHit 记录「连续未出六星抽数」——官方由账号服务单独存放，
//!   旧按池值保留于 dnExt；v3 按官方延续文案分 standard/classic 或独立 pool 作用域，
//!   来源不明时保持兼容，真实六星后才建立可靠零基线，抽前来源与角色结果一同进 WAL。
//! - 新手池（BOOT_*）：gacha.newbee.{openFlag,cnt,poolId}，gachaTimes（官方 21）次上限，
//!   最后一抽强制六星；换池重新起算。
//! - 限定池：gacha.limit[poolId].{leastFree,poolCnt,recruitedFreeChar}；leastFree 按自然日
//!   从 freeGacha 表刷新（DN 扩展 freeDay 记日序）；每次抽卡 poolCnt+1；累计 300 抽后可领
//!   当期 UP 六星一次（getFreeChar），领取不入保底计数。
//! - 联动井：LinkageParam 解码进 PoolInfo；抽卡按 gacha.linkage[poolId][ruleId] 推进
//!   must6/must6Count/must6Char（老式 guaranteeTarget6Count=120 仅一次；新式
//!   LINKAGE_LOOP6_NEW5 用 loopTarget6Count 循环，命中目标后清零重计）；getPoolDetail
//!   透传外部详情表里的官方规则文案（缺文案的池按参数补一条兜底）。
//! - ATTAIN：首井计数 gacha.attain[poolId].attain6Count 在六星入队时推进，上限
//!   DynMeta.attainRare6Num（官方「首次 6★ 必为下列干员之一」的计数位）。
//! - 定选（SINGLE）：gacha.single[poolId].{singleEnsureCnt,singleEnsureUse,singleEnsureChar}；
//!   150 抽必得第一名 UP 六星、300 抽必得第二名；提前抽到 UP 六星即清零重计。
//! - 自选池：按 DynMeta.rarityPickCharDict 校验字典、档位、人数及一次确认；
//!   出货与详情共用 DynMeta.pickUpPerCharPercent / SpecialGachaPercentDict 的概率。
//! - 详情：详情表按 character_table 过滤掉当前版本不存在的干员；缺详情的池回退到
//!   「首个结构完整的详情」（仅 legacy 使用）；新请求缺该池详情时拒绝出货或返回详情。

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::item::{deduct, item_type_name, status_field};
use crate::RuleError;

#[path = "gacha_guarantee.rs"]
mod guarantee;

/// 内容包内的寻访表名与根类名。
pub const GACHA_TABLE: &str = "gacha_table";
/// 内容包内的规则类型枚举。
pub const RULE_TYPE_ENUM: &str = "enum__Torappu_GachaRuleType";
/// 详情表的默认相对路径（相对服务器工作目录）。
pub const GACHA_DETAIL_FILE: &str = "data/gacha/gacha_detail_table.json";

/// 合成玉道具 id（Diamond 抽卡消耗）。
const DIAMOND_SHARD_ID: &str = "4003";
/// 定选（SINGLE）池 150/300 抽必得计数门槛（getFreeChar 的限定井门槛已改为内容包 freeCount）。
/// 一次性五星保底默认抽数。
const DEFAULT_MAX_CNT: i64 = 10;
/// 六星稀有度下标。
const SIX_STAR: i64 = 5;
/// 五星稀有度下标。
const FIVE_STAR: i64 = 4;
/// 自选池兜底 UP 概率档（详情无静态 UP 时）。
const DEFAULT_UP_PERCENT: f64 = 0.35;
/// 抽卡类型枚举（对照客户端 GachaType）。
pub mod gacha_type {
    /// 合成玉。
    pub const DIAMOND: i64 = 0;
    /// 单抽券。
    pub const SINGLE_TICKET: i64 = 1;
    /// 十连券。
    pub const TEN_TICKET: i64 = 2;
    /// 限定池免费寻访次数。
    pub const LIMIT_SINGLE: i64 = 3;
    /// 使用道具。
    pub const USE_ITEM: i64 = 4;
    /// 单抽券×10 当十连。
    pub const TEN_SINGLE_TKT: i64 = 5;
    /// 中坚单抽券。
    pub const CLASSIC_SINGLE: i64 = 6;
    /// 中坚十连券。
    pub const CLASSIC_TEN: i64 = 7;
    /// 中坚单抽券×10 当十连。
    pub const CLASSIC_TEN_SINGLE: i64 = 8;
    /// 组合券十连（消耗 itemList）。
    pub const COMBINE_TEN: i64 = 9;
}

/// 内容包 `hg__internal__JObject` 字段是「Base64(动态 JSON 二进制)」：
/// 结构为 u32 总长 + 若干 (tag, key\0, value) 条目，tag：0x08 bool / 0x12 int64 /
/// 0x02 string（u32 长度，含结尾 NUL）/ 0x03 map / 0x04 list。这里只解码标量与字符串，
/// 遇到容器就停止（够 LinkageParam/LimitParam/DynMeta 的标量字段用）。
fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn value(ch: u8) -> Option<u8> {
        Some(match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        if ch == b'=' || ch.is_ascii_whitespace() {
            continue;
        }
        let v = value(ch)?;
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// 解码动态 JSON 二进制的标量字段。
fn decode_dynamic_json(bytes: &[u8]) -> Option<Map<String, Value>> {
    if bytes.len() < 4 {
        return None;
    }
    let total = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?) as usize;
    let end = total.min(bytes.len());
    let mut out = Map::new();
    let mut at = 4usize;
    while at < end {
        let tag = *bytes.get(at)?;
        at += 1;
        if tag == 0 {
            break;
        }
        let start = at;
        while at < end && bytes.get(at).copied() != Some(0) {
            at += 1;
        }
        let key = std::str::from_utf8(bytes.get(start..at)?).ok()?.to_string();
        at += 1;
        match tag {
            0x08 => {
                let flag = *bytes.get(at)? != 0;
                at += 1;
                out.insert(key, Value::Bool(flag));
            }
            0x12 => {
                let raw = u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?);
                at += 8;
                out.insert(key, json!(raw as i64));
            }
            0x02 => {
                let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
                at += 4;
                let slice = bytes.get(at..at + len)?;
                at += len;
                let text = slice
                    .iter()
                    .copied()
                    .take_while(|byte| *byte != 0)
                    .map(char::from)
                    .collect::<String>();
                out.insert(key, Value::String(text));
            }
            // 容器（map/list）：本函数只取标量，遇到容器即停止。
            _ => break,
        }
    }
    Some(out)
}

fn dynamic_map(rec: &dtnext_data::Record<'_>, field: &str) -> Option<Map<String, Value>> {
    let node = rec.table(field)?;
    let bytes = base64_decode(node.str("Base64")?)?;
    decode_dynamic_json(&bytes)
}

fn map_i64(map: Option<&Map<String, Value>>, key: &str) -> i64 {
    map.and_then(|map| map.get(key).and_then(Value::as_i64))
        .unwrap_or(0)
}

fn map_bool(map: Option<&Map<String, Value>>, key: &str) -> bool {
    map.and_then(|map| map.get(key).and_then(Value::as_bool))
        .unwrap_or(false)
}

fn map_str(map: Option<&Map<String, Value>>, key: &str) -> String {
    map.and_then(|map| map.get(key).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

/// 自选元数据包含嵌套的 rarityPickCharDict；旧标量解码器继续用于旧账本参数，
/// 避免改变未版本化 WAL 的历史解释。这里完整解码受长度及深度约束的 BSON。
fn dynamic_value(rec: &dtnext_data::Record<'_>, field: &str) -> Option<Value> {
    fn document(bytes: &[u8], array: bool, depth: usize) -> Option<(Value, usize)> {
        if depth > 16 {
            return None;
        }
        let size = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        if size < 5 || size > bytes.len() || bytes[size - 1] != 0 {
            return None;
        }
        let bytes = &bytes[..size - 1];
        let mut at = 4;
        let mut map = Map::new();
        let mut list = Vec::new();
        while at < bytes.len() {
            let tag = *bytes.get(at)?;
            at += 1;
            let len = bytes.get(at..)?.iter().position(|byte| *byte == 0)?;
            let key = std::str::from_utf8(bytes.get(at..at + len)?).ok()?;
            at += len + 1;
            let value = match tag {
                0x01 => {
                    let value = f64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?);
                    at += 8;
                    serde_json::Number::from_f64(value).map(Value::Number)?
                }
                0x02 => {
                    let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
                    at += 4;
                    if len == 0 || *bytes.get(at + len - 1)? != 0 {
                        return None;
                    }
                    let text = std::str::from_utf8(bytes.get(at..at + len - 1)?).ok()?;
                    at += len;
                    Value::String(text.to_string())
                }
                0x03 | 0x04 => {
                    let (value, len) = document(bytes.get(at..)?, tag == 0x04, depth + 1)?;
                    at += len;
                    value
                }
                0x08 => {
                    let value = *bytes.get(at)? != 0;
                    at += 1;
                    Value::Bool(value)
                }
                0x0a => Value::Null,
                0x10 => {
                    let value = i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
                    at += 4;
                    json!(value)
                }
                0x12 => {
                    let value = i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?);
                    at += 8;
                    json!(value)
                }
                _ => return None,
            };
            if array {
                if key.parse::<usize>().ok()? != list.len() {
                    return None;
                }
                list.push(value);
            } else if map.insert(key.to_string(), value).is_some() {
                return None;
            }
        }
        Some((
            if array {
                Value::Array(list)
            } else {
                Value::Object(map)
            },
            size,
        ))
    }
    let node = rec.table(field)?;
    let bytes = base64_decode(node.str("Base64")?)?;
    document(&bytes, false, 0).map(|(value, _)| value)
}

#[derive(Debug)]
struct SelectionRank {
    rank: i64,
    candidates: Vec<String>,
    count: usize,
    /// 已选列表合计概率，直接来自 DynMeta / SpecialGachaPercentDict。
    percent: f64,
}

#[derive(Debug)]
struct BoundTicket {
    pool_id: String,
    end_time: i64,
    ten: bool,
}

/// 一个卡池的静态配置。
#[derive(Debug, Clone)]
pub struct PoolInfo {
    pub pool_id: String,
    /// 规则类型名（NORMAL/LIMITED/SINGLE/...；新手池恒 NEWBEE）。
    pub rule_type: String,
    pub open_time: i64,
    pub end_time: i64,
    /// 限定池凭证 id（LIMITED 每次抽卡附带 1 张）。
    pub lmtgsid: String,
    /// 新手池价格（合成玉）；非新手池为 0。
    pub price: i64,
    /// 新手池总次数；非新手池为 0。
    pub times: i64,
    /// 限定池保底（LimitParam.hasFreeChar）：是否有「N 抽赠送限定六星」。
    pub has_free_char: bool,
    /// 赠送门槛（LimitParam.freeCount，官方新限定池 300；老池为 0）。
    pub free_count: i64,
    /// 赠送目标干员（LimitParam.limitedCharId，官方就是当期限定六星）。
    pub limited_char_id: String,
    /// 联动规则 id（LinkageRuleId，联动池专用）。
    pub linkage_rule_id: String,
    /// 联动目标六星计数门槛（LinkageParam.guaranteeTarget6Count，官方 120）。
    pub guarantee_target_6_count: i64,
    /// 联动循环计数（LinkageParam.loopTarget6Count）。
    pub loop_target_6_count: i64,
    /// 联动目标六星（LinkageParam.guaranteeTarget6Char）。
    pub guarantee_target_6_char: String,
    /// 中坚/自选池主六星（DynMeta.main6RarityCharId）。
    pub main_6_rarity_char_id: String,
    /// 中坚/自选池副六星（DynMeta.sub6RarityCharId）。
    pub sub_6_rarity_char_id: String,
    /// ATTAIN 池六星数量（DynMeta.attainRare6Num）。
    pub attain_rare_6_num: i64,
}

/// 联动池 120 井的静态参数（内容包 LinkageParam 解码 + 详情 UP 六星回退）。
#[derive(Debug, Clone)]
struct LinkageWell {
    /// `gacha.linkage[poolId][ruleId]` 的 ruleId（LinkageRuleId）。
    rule_id: String,
    /// 井抽数：老式 guaranteeTarget6Count / 新式 loopTarget6Count。
    threshold: i64,
    /// 必得六星：guaranteeTarget6Char 优先，老式（该字段为空）回退详情 UP 六星。
    target: String,
    /// 新式循环井：命中后计数重置、继续累计（每 N 抽都能再井一次）。
    looping: bool,
}

/// freeGacha 表的一行（限定池每日免费次数）。
#[derive(Debug, Clone, Copy)]
pub struct FreeEntry {
    pub open_time: i64,
    pub end_time: i64,
    pub count: i64,
}

/// 寻访静态表（卡池配置 + 详情表）。进程内只读，由分片 Arc 共享。
pub struct GachaTables {
    pools: HashMap<String, PoolInfo>,
    free: HashMap<String, FreeEntry>,
    /// 限定十连券：ItemId → EndTime（gacha_table.LimitTenGachaItem）。
    limit_ten: HashMap<String, i64>,
    bound_tickets: HashMap<String, BoundTicket>,
    /// 精确限定商店档期：(卡池, 契约币) → EndTime；0 表示配置冲突。
    limited_coin_end: HashMap<(String, String), i64>,
    selections: HashMap<String, Vec<SelectionRank>>,
    details: Map<String, Value>,
    fallback: Option<Value>,
    all_operators: Option<Value>,
    unavailable_roster_fallbacks: HashSet<String>,
}

impl fmt::Debug for GachaTables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GachaTables")
            .field("pools", &self.pools.len())
            .field("free", &self.free.len())
            .field("limit_ten", &self.limit_ten.len())
            .field("details", &self.details.len())
            .field("has_fallback", &self.fallback.is_some())
            .finish()
    }
}

impl GachaTables {
    /// 从内容包读卡池配置；详情表从 detail_path 读（缺文件则只有回退能力）。
    pub fn load(package: &Package, detail_path: Option<&Path>) -> Self {
        let detail = detail_path.and_then(|path| {
            let text = std::fs::read_to_string(path).ok()?;
            serde_json::from_str::<Value>(&text).ok()
        });
        Self::load_with_detail(package, detail.as_ref())
    }

    /// 从内容包读卡池配置；`detail` 是 gacha_detail_table.json 的整个 root（`Some` 时取 ["details"]），
    /// 缺省/null 则只保留回退能力（与 `load(package, None)` 一致）。
    pub fn load_with_detail(package: &Package, detail: Option<&Value>) -> Self {
        let mut pools: HashMap<String, PoolInfo> = HashMap::new();
        let mut selections = HashMap::new();
        let mut special_percents = HashMap::new();
        if let Some(root) = package.root_record(GACHA_TABLE, "clz_Torappu_GachaData") {
            if let Some(list) = root.list("SpecialGachaPercentDict") {
                for index in 0..list.len() {
                    if let Some(entry) = list.table(index) {
                        if let (Some(rank), Some(percent)) = (entry.i64("Key"), entry.f32("Value"))
                        {
                            special_percents.insert(rank, f64::from(percent));
                        }
                    }
                }
            }
        }
        if let Some(keys) = package.keys(GACHA_TABLE, "GachaPoolClient") {
            for pool_id in keys {
                let Some(rec) = package.record(GACHA_TABLE, "GachaPoolClient", &pool_id) else {
                    continue;
                };
                let rule_type = match rec.i64("GachaRuleType").unwrap_or(0) {
                    0 => "NORMAL".to_string(),
                    value => package
                        .enum_name(RULE_TYPE_ENUM, value)
                        .unwrap_or("NORMAL")
                        .to_string(),
                };
                let limit = dynamic_map(&rec, "LimitParam");
                let linkage = dynamic_map(&rec, "LinkageParam");
                let dyn_meta = dynamic_map(&rec, "DynMeta");
                if matches!(rule_type.as_str(), "SPECIAL" | "BACKFLOW" | "FESCLASSIC") {
                    if let Some(meta) = dynamic_value(&rec, "DynMeta") {
                        let mut ranks = Vec::new();
                        for rank in [FIVE_STAR, SIX_STAR] {
                            let tier = format!("TIER_{}", rank + 1);
                            let candidates = string_list(
                                meta.get("rarityPickCharDict")
                                    .and_then(|map| map.get(&tier)),
                            )
                            .into_iter()
                            .filter(|id| char_rarity(package, id) == Some(rank))
                            .collect::<Vec<_>>();
                            // 官方自选规则：中坚甄选 2 个六星 / 3 个五星；定向与归航各 3 个。
                            let count = if rule_type == "FESCLASSIC" && rank == SIX_STAR {
                                2
                            } else {
                                3
                            };
                            let percent = if rule_type == "BACKFLOW" {
                                Some(if rank == SIX_STAR { 1.0 } else { 0.6 })
                            } else if rule_type == "FESCLASSIC" {
                                meta.get("pickUpPerCharPercent")
                                    .and_then(|map| map.get(&tier))
                                    .and_then(Value::as_f64)
                                    .map(|percent| percent * count as f64)
                            } else {
                                special_percents.get(&rank).copied()
                            };
                            if let Some(percent) = percent.filter(|percent| {
                                percent.is_finite() && *percent > 0.0 && *percent <= 1.0
                            }) {
                                if candidates.len() >= count {
                                    ranks.push(SelectionRank {
                                        rank,
                                        candidates,
                                        count,
                                        percent,
                                    });
                                }
                            }
                        }
                        if ranks.len() == 2 {
                            selections.insert(pool_id.clone(), ranks);
                        }
                    }
                }
                pools.insert(
                    pool_id.clone(),
                    PoolInfo {
                        pool_id,
                        rule_type,
                        open_time: rec.i64("OpenTime").unwrap_or(0),
                        end_time: rec.i64("EndTime").unwrap_or(0),
                        lmtgsid: rec.str("LMTGSID").unwrap_or("").to_string(),
                        price: 0,
                        times: 0,
                        has_free_char: map_bool(limit.as_ref(), "hasFreeChar"),
                        free_count: map_i64(limit.as_ref(), "freeCount"),
                        limited_char_id: map_str(limit.as_ref(), "limitedCharId"),
                        linkage_rule_id: rec.str("LinkageRuleId").unwrap_or("").to_string(),
                        guarantee_target_6_count: map_i64(
                            linkage.as_ref(),
                            "guaranteeTarget6Count",
                        ),
                        loop_target_6_count: map_i64(linkage.as_ref(), "loopTarget6Count"),
                        guarantee_target_6_char: map_str(linkage.as_ref(), "guaranteeTarget6Char"),
                        main_6_rarity_char_id: map_str(dyn_meta.as_ref(), "main6RarityCharId"),
                        sub_6_rarity_char_id: map_str(dyn_meta.as_ref(), "sub6RarityCharId"),
                        attain_rare_6_num: map_i64(dyn_meta.as_ref(), "attainRare6Num"),
                    },
                );
            }
        }
        if let Some(keys) = package.keys(GACHA_TABLE, "NewbeeGachaPoolClient") {
            for pool_id in keys {
                let Some(rec) = package.record(GACHA_TABLE, "NewbeeGachaPoolClient", &pool_id)
                else {
                    continue;
                };
                pools.insert(
                    pool_id.clone(),
                    PoolInfo {
                        pool_id,
                        rule_type: "NEWBEE".to_string(),
                        open_time: 0,
                        end_time: 0,
                        lmtgsid: String::new(),
                        price: rec.i64("GachaPrice").unwrap_or(380),
                        times: rec.i64("GachaTimes").unwrap_or(21),
                        has_free_char: false,
                        free_count: 0,
                        limited_char_id: String::new(),
                        linkage_rule_id: String::new(),
                        guarantee_target_6_count: 0,
                        loop_target_6_count: 0,
                        guarantee_target_6_char: String::new(),
                        main_6_rarity_char_id: String::new(),
                        sub_6_rarity_char_id: String::new(),
                        attain_rare_6_num: 0,
                    },
                );
            }
        }
        let mut free = HashMap::new();
        if let Some(keys) = package.keys(GACHA_TABLE, "FreeGacha") {
            for pool_id in keys {
                let Some(rec) = package.record(GACHA_TABLE, "FreeGacha", &pool_id) else {
                    continue;
                };
                free.insert(
                    pool_id,
                    FreeEntry {
                        open_time: rec.i64("OpenTime").unwrap_or(0),
                        end_time: rec.i64("EndTime").unwrap_or(0),
                        count: rec.i64("FreeCount").unwrap_or(0),
                    },
                );
            }
        }
        let mut limit_ten = HashMap::new();
        if let Some(keys) = package.keys(GACHA_TABLE, "LimitTenGachaItem") {
            for item_id in keys {
                let Some(rec) = package.record(GACHA_TABLE, "LimitTenGachaItem", &item_id) else {
                    continue;
                };
                let id = rec
                    .str("ItemId")
                    .filter(|value| !value.is_empty())
                    .unwrap_or(item_id.as_str())
                    .to_string();
                limit_ten.insert(id, rec.i64("EndTime").unwrap_or(0));
            }
        }
        let mut bound_tickets = HashMap::new();
        for container in ["LinkageGachaItem", "NormalGachaItem"] {
            if let Some(keys) = package.keys(GACHA_TABLE, container) {
                for item_id in keys {
                    if let Some(rec) = package.record(GACHA_TABLE, container, &item_id) {
                        bound_tickets.insert(
                            item_id,
                            BoundTicket {
                                pool_id: rec.str("GachaPoolId").unwrap_or("").to_string(),
                                end_time: rec.i64("EndTime").unwrap_or(0),
                                ten: rec.bool("IsTen").unwrap_or(false),
                            },
                        );
                    }
                }
            }
        }
        let mut limited_coin_end: HashMap<(String, String), i64> = HashMap::new();
        if let Some(root) = package.root_record("shop_client_table", "clz_Torappu_ShopClientData") {
            if let Some(list) = root.list("LimitedShopSchedule") {
                for index in 0..list.len() {
                    if let Some(rec) = list.table(index) {
                        if let (Some(pool), Some(item), Some(end)) = (
                            rec.str("GachaPoolId"),
                            rec.str("LMTGSId"),
                            rec.i64("EndTime"),
                        ) {
                            limited_coin_end
                                .entry((pool.to_string(), item.to_string()))
                                .and_modify(|previous| {
                                    if *previous != end {
                                        *previous = 0;
                                    }
                                })
                                .or_insert(end);
                        }
                    }
                }
            }
        }
        let all_operators = all_operator_detail(package);
        let mut details = Map::new();
        if let Some(root) = detail {
            if let Some(map) = root.get("details").and_then(Value::as_object) {
                for (pool_id, source) in map {
                    let mut detail = source.clone();
                    filter_detail(package, &mut detail);
                    if has_avail(&detail) {
                        details.insert(pool_id.clone(), detail);
                    }
                }
            }
        }
        // Some festival selection banners ship client UP metadata before the
        // server detail feed. Fill only that gap from a real kernel pool.
        let kernel_fallbacks = selections.iter().filter_map(|(id, ranks)| {
            let pool = pools.get(id)?;
            if pool.rule_type != "FESCLASSIC" || details.contains_key(id) {
                return None;
            }
            let base = pools.values()
                .filter(|candidate| candidate.rule_type == "CLASSIC")
                .filter_map(|candidate| {
                    let detail = details.get(&candidate.pool_id)?;
                    let distance = if pool.open_time < candidate.open_time {
                        candidate.open_time.abs_diff(pool.open_time)
                    } else if pool.open_time >= candidate.end_time {
                        pool.open_time.abs_diff(candidate.end_time)
                    } else { 0 };
                    Some((distance, candidate.open_time.abs_diff(pool.open_time), &candidate.pool_id, detail))
                })
                .min_by_key(|(distance, start, key, _)| (*distance, *start, key.as_str()))
                .map(|(_, _, _, detail)| detail)?;
            kernel_selection_detail(base, ranks).map(|detail| (id.clone(), detail))
        }).collect::<Vec<_>>();
        let fallback = details
            .values()
            .find(|detail| has_avail(detail))
            .cloned()
            .map(|mut detail| {
                if let Some(info) = detail.get_mut("upCharInfo") {
                    if let Some(object) = info.as_object_mut() {
                        object.insert("perCharList".to_string(), Value::Array(Vec::new()));
                    }
                }
                detail["limitedChar"] = Value::Array(Vec::new());
                detail["weightUpCharInfoList"] = Value::Array(Vec::new());
                detail
            });
        // Repair ordinary draw data only after resolving official kernel-selection
        // dependencies and the legacy display lookup, so neither inherits this repair.
        let mut unavailable_roster_fallbacks = HashSet::new();
        if let (Some(all), Some(sources)) = (all_operators.as_ref(), detail
            .and_then(|root| root.get("details")).and_then(Value::as_object))
        {
            for (pool_id, source) in sources {
                if !pools.get(pool_id).is_some_and(|pool| allows_roster_fallback(pool, &selections)) {
                    continue;
                }
                let mut repaired = details.get(pool_id).cloned().unwrap_or_else(|| {
                    let mut filtered = source.clone();
                    filter_detail(package, &mut filtered);
                    filtered
                });
                let changed = fill_missing_draw_candidates(source, &mut repaired, all);
                if (changed || !has_avail(&repaired)) && missing_featured_candidates(source, &repaired) {
                    unavailable_roster_fallbacks.insert(pool_id.clone());
                } else if changed {
                    details.insert(pool_id.clone(), repaired);
                }
            }
        }
        details.extend(kernel_fallbacks);
        Self {
            pools,
            free,
            limit_ten,
            bound_tickets,
            limited_coin_end,
            selections,
            details,
            fallback,
            all_operators,
            unavailable_roster_fallbacks,
        }
    }

    /// 全部 LIMITED 池（按开放时间升序；限定商店按当期/最近一期选池）。
    pub fn limited_pools(&self) -> Vec<&PoolInfo> {
        let mut pools: Vec<&PoolInfo> = self
            .pools
            .values()
            .filter(|pool| pool.rule_type == "LIMITED")
            .collect();
        pools.sort_by_key(|pool| pool.open_time);
        pools
    }

    /// 当前限定池：优先开放窗口内的池；窗口空档期回退到「最近已开放」的一期
    /// （数据版本落后/卡池空窗期限定商店仍有内容），都没有则取最早一期。
    pub fn current_limited_pool(&self, now: i64) -> Option<&PoolInfo> {
        let pools = self.limited_pools();
        if let Some(active) = pools
            .iter()
            .find(|pool| pool.open_time <= now && now <= pool.end_time)
        {
            return Some(active);
        }
        pools
            .iter()
            .rev()
            .find(|pool| pool.open_time <= now)
            .copied()
            .or_else(|| pools.first().copied())
    }

    /// 限定兑换商店的到期与寻访池关闭时间不同；价格币与排期必须精确匹配。
    pub(crate) fn limited_shop_end(&self, pool: &PoolInfo) -> Option<i64> {
        self.limited_coin_end.get(&(pool.pool_id.clone(), pool.lmtgsid.clone()))
            .copied().filter(|end| *end > 0)
    }

    pub fn pool(&self, pool_id: &str) -> Option<&PoolInfo> {
        self.pools.get(pool_id)
    }

    pub fn pool_count(&self) -> usize {
        self.pools.len()
    }

    /// 当前池对应的限定十连券（内容包 LimitTenGachaItem）：按池 LMTGSID 后缀
    /// （LMTGS_COIN_<n>）匹配券 id 后缀，且 now 未过该券 EndTime。
    pub fn limited_ten_ticket(&self, pool: &PoolInfo, now: i64) -> Option<&str> {
        if pool.rule_type != "LIMITED" {
            return None;
        }
        let coin = pool.lmtgsid.strip_prefix("LMTGS_COIN_")?;
        if coin.is_empty() {
            return None;
        }
        self.limit_ten.iter().find_map(|(item_id, end_time)| {
            let suffix = item_id.rsplit('_').next()?;
            (suffix == coin && now <= *end_time).then_some(item_id.as_str())
        })
    }

    pub fn detail_count(&self) -> usize {
        self.details.len()
    }

    /// 取详情（缺详情回退通用池）；没有任何详情数据时返回 None。
    pub fn detail(&self, pool_id: &str) -> Option<&Value> {
        self.details.get(pool_id).or(self.fallback.as_ref())
    }

    /// 普通池缺详情时使用明确标识的私服候选；专属规则仍要求本池数据。
    fn effective_detail(&self, pool_id: &str) -> Option<&Value> {
        if self.unavailable_roster_fallbacks.contains(pool_id) {
            return None;
        }
        self.details.get(pool_id).or_else(|| {
            let pool = self.pools.get(pool_id)?;
            if allows_roster_fallback(pool, &self.selections) {
                self.all_operators.as_ref()
            } else {
                None
            }
        })
    }

    /// 考虑玩家自选 UP 后某稀有度的候选列表（getPoolDetail 与抽卡共用）。
    pub fn up_list(
        &self,
        state: &mut PlayerState,
        rule_type: &str,
        pool_id: &str,
        rank: i64,
    ) -> Vec<String> {
        let mut list: Vec<String> = Vec::new();
        if let Some(detail) = self.detail(pool_id) {
            if let Some(entry) = per_char_entry(detail, rank) {
                list = string_list(entry.get("charIdList"));
            }
        }
        if let Some(up) = player_up(state, rule_type, pool_id) {
            let chosen = up_for_rank(&up, rank);
            if !chosen.is_empty() {
                list = chosen;
            }
        }
        list
    }
}

fn allows_roster_fallback(pool: &PoolInfo, selections: &HashMap<String, Vec<SelectionRank>>) -> bool {
    matches!(pool.rule_type.as_str(), "NORMAL" | "CLASSIC")
        && !selections.contains_key(&pool.pool_id)
        && pool.main_6_rarity_char_id.is_empty()
        && pool.sub_6_rarity_char_id.is_empty()
        && pool.attain_rare_6_num == 0
        && !pool.has_free_char
        && pool.limited_char_id.is_empty()
        && pool.linkage_rule_id.is_empty()
        && pool.guarantee_target_6_count == 0
        && pool.loop_target_6_count == 0
        && pool.guarantee_target_6_char.is_empty()
}

/// Preserve existing rarity weights, UP and candidates. Recover only missing
/// tiers that the draw can reach. Keep fallback candidates off the UP branch.
fn fill_missing_draw_candidates(source: &Value, detail: &mut Value, all: &Value) -> bool {
    let no_available_rows = !has_avail(detail);
    if no_available_rows && !source.pointer("/upCharInfo/perCharList")
        .and_then(Value::as_array).is_some_and(|up| !up.is_empty()) {
        return false;
    }

    // Collect candidate edits before borrowing the availability array mutably.
    let mut recovered = Vec::new();
    for rank in 0..=SIX_STAR {
        let Some(roster_row) = avail_entry(all, rank) else { continue };
        let row = if let Some(current) = avail_entry(detail, rank) {
            let Some(up) = per_char_entry(detail, rank) else { continue };
            let chance = up["percent"].as_f64().unwrap_or(DEFAULT_UP_PERCENT)
                * up["count"].as_i64().unwrap_or(1) as f64;
            let names = string_list(up.get("charIdList"));
            let existing_off = string_list(current.get("charIdList"))
                .iter().any(|id| !names.contains(id));
            let weighted_off = detail.get("weightUpCharInfoList").and_then(Value::as_array)
                .into_iter().flatten().any(|extra| {
                    extra["rarityRank"].as_i64() == Some(rank)
                        && extra["charId"].as_str().is_some_and(|id| names.iter().all(|up| up != id))
                });
            if chance >= 1.0 || existing_off || weighted_off {
                continue;
            }
            let mut row = current.clone();
            let mut ids = string_list(row.get("charIdList"));
            for id in string_list(roster_row.get("charIdList")) {
                if !names.contains(&id) && !ids.contains(&id) {
                    ids.push(id);
                }
            }
            if ids.len() == string_list(current.get("charIdList")).len() {
                continue;
            }
            row["charIdList"] = json!(ids);
            row
        } else {
            let original = avail_entry(source, rank);
            let configured_weight = original.and_then(|row| row["totalPercent"].as_f64());
            if !no_available_rows && rank != FIVE_STAR && rank != SIX_STAR
                && configured_weight.unwrap_or(0.0) <= 0.0 {
                continue;
            }
            let mut row = original.cloned().unwrap_or_else(|| json!({"rarityRank": rank}));
            row["charIdList"] = roster_row["charIdList"].clone();
            // An absent 5-star row is needed for the first-ten floor, not a
            // new roll weight. An absent 6-star row already rolls at 2%.
            if configured_weight.is_none() {
                row["totalPercent"] = if no_available_rows {
                    roster_row["totalPercent"].clone()
                } else {
                    json!(if rank == SIX_STAR { base_six_rate(source) } else { 0.0 })
                };
            }
            row
        };
        recovered.push((rank, row));
    }
    if !recovered.is_empty() {
        if no_available_rows {
            detail["availCharInfo"] = json!({"perAvailList": []});
        }
        let Some(rows) = detail.pointer_mut("/availCharInfo/perAvailList").and_then(Value::as_array_mut) else {
            return false;
        };
        for (rank, row) in &recovered {
            if let Some(index) = rows.iter().position(|current| current["rarityRank"].as_i64() == Some(*rank)) {
                rows[index] = row.clone();
            } else {
                let index = rows.iter().position(|current| current["rarityRank"].as_i64().is_some_and(|current| current < *rank))
                    .unwrap_or(rows.len());
                rows.insert(index, row.clone());
            }
        }
        if let Some(object) = detail.as_object_mut() {
            let list = object.entry("gachaObjList").or_insert_with(|| json!([]));
            if list.is_null() {
                *list = json!([]);
            }
            if let Some(list) = list.as_array_mut() {
                let tiers = recovered.iter().map(|(rank, _)| (rank + 1).to_string()).collect::<Vec<_>>().join(", ");
                list.push(json!({
                    "gachaObject": "TEXT", "type": 4, "imageType": 0,
                    "param": format!("部分星级缺少干员资料（{tiers} 星），使用私服同星级兜底候选；原 UP 机制不变。"),
                }));
            }
        }
    }
    !recovered.is_empty()
}

/// Never replace a data-defined rate-up with a different operator when the
/// referenced operator is absent from the loaded game version.
fn missing_featured_candidates(source: &Value, filtered: &Value) -> bool {
    source.pointer("/upCharInfo/perCharList").and_then(Value::as_array)
        .into_iter().flatten().filter_map(|row| {
            Some((row["rarityRank"].as_i64()?, string_list(row.get("charIdList"))))
        }).any(|(rank, source_ids)| {
            let retained = per_char_entry(filtered, rank)
                .map(|row| string_list(row.get("charIdList"))).unwrap_or_default();
            source_ids.iter().any(|id| !retained.contains(id))
        })
}

#[cfg(test)]
mod roster_fallback_tests {
    use super::*;

    fn roster() -> Value {
        json!({"availCharInfo": {"perAvailList": [
            {"rarityRank": 5, "charIdList": ["sixOff", "featured"], "totalPercent": 0.02},
            {"rarityRank": 4, "charIdList": ["fiveOff"], "totalPercent": 0.08},
            {"rarityRank": 3, "charIdList": ["fourOff"], "totalPercent": 0.50},
            {"rarityRank": 2, "charIdList": ["threeOff"], "totalPercent": 0.37},
            {"rarityRank": 1, "charIdList": ["twoOff"], "totalPercent": 0.02}
        ]}})
    }

    #[test]
    fn restores_only_missing_reachable_tiers_without_reweighting_or_discarding_up() {
        let source = json!({
            "availCharInfo": {"perAvailList": [
                {"rarityRank": 5, "charIdList": ["unknown"], "totalPercent": 0.04},
                {"rarityRank": 3, "charIdList": ["fourConfigured"], "totalPercent": 0.40},
                {"rarityRank": 2, "charIdList": ["unknown"], "totalPercent": 0.56}
            ]},
            "upCharInfo": {"perCharList": [
                {"rarityRank": 5, "charIdList": ["featured"], "percent": 0.35, "count": 1}
            ]}
        });
        let mut filtered = source.clone();
        filtered["availCharInfo"]["perAvailList"] = json!([avail_entry(&source, 3).unwrap()]);
        assert!(fill_missing_draw_candidates(&source, &mut filtered, &roster()));
        assert_eq!(avail_chars(&filtered, 5), ["sixOff", "featured"]);
        assert_eq!(avail_chars(&filtered, 4), ["fiveOff"]);
        assert_eq!(avail_chars(&filtered, 3), ["fourConfigured"]);
        assert_eq!(avail_chars(&filtered, 2), ["threeOff"]);
        assert_eq!(avail_chars(&filtered, 1), Vec::<String>::new());
        assert_eq!(rank_weights(&filtered), [(5, 0.04), (4, 0.0), (3, 0.40), (2, 0.56)]);
        assert_eq!(filtered["upCharInfo"], source["upCharInfo"]);
        assert!(!missing_featured_candidates(&source, &filtered));
        filtered["upCharInfo"]["perCharList"] = json!([]);
        assert!(missing_featured_candidates(&source, &filtered));
    }

    #[test]
    fn fills_empty_off_rate_branch_but_respects_exclusive_up() {
        let mut source = roster();
        source["availCharInfo"]["perAvailList"][0]["charIdList"] = json!(["featured"]);
        source["upCharInfo"] = json!({"perCharList": [
            {"rarityRank": 5, "charIdList": ["featured"], "percent": 0.5, "count": 1}
        ]});
        let mut detail = source.clone();
        assert!(fill_missing_draw_candidates(&source, &mut detail, &roster()));
        assert_eq!(avail_chars(&detail, 5), ["featured", "sixOff"]);
        assert_eq!(detail["upCharInfo"], source["upCharInfo"]);

        source["upCharInfo"]["perCharList"][0]["percent"] = json!(1.0);
        let mut detail = source.clone();
        assert!(!fill_missing_draw_candidates(&source, &mut detail, &roster()));
        assert_eq!(detail, source);
    }

    #[test]
    fn entirely_missing_roster_uses_default_weights_but_preserves_configured_up() {
        let source = json!({"upCharInfo": {"perCharList": [
            {"rarityRank": 5, "charIdList": ["featured"], "percent": 0.5, "count": 1}
        ]}});
        let mut detail = source.clone();
        assert!(fill_missing_draw_candidates(&source, &mut detail, &roster()));
        assert_eq!(rank_weights(&detail), rank_weights(&roster()));
        assert_eq!(detail["upCharInfo"], source["upCharInfo"]);
    }

    #[test]
    fn entirely_empty_without_up_does_not_partial_repair_and_complete_detail_is_unchanged() {
        for source in [json!({"availCharInfo": {"perAvailList": []}}), roster()] {
            let mut detail = source.clone();
            assert!(!fill_missing_draw_candidates(&source, &mut detail, &roster()));
            assert_eq!(detail, source);
        }
    }
}

fn kernel_selection_detail(base: &Value, ranks: &[SelectionRank]) -> Option<Value> {
    let mut available = base.pointer("/availCharInfo/perAvailList")?.as_array()?.clone();
    for rank in ranks {
        let row = available.iter_mut().find(|value| value["rarityRank"].as_i64() == Some(rank.rank))?;
        let chars = row.get_mut("charIdList")?.as_array_mut()?;
        for candidate in &rank.candidates {
            if !chars.iter().any(|value| value.as_str() == Some(candidate.as_str())) {
                chars.push(json!(candidate));
            }
        }
        if chars.len() <= rank.count && rank.percent < 1.0 {
            return None;
        }
    }
    Some(json!({
        "gachaObjGroups": null,
        "availCharInfo": {"perAvailList": available},
        "upCharInfo": {"perCharList": []},
        "limitedChar": [],
        "weightUpCharInfoList": [],
        "gachaObjList": [],
    }))
}

/// 按内容包构造私服兜底池。仅使用可获得的干员，包含限定、联动及低星。
fn all_operator_detail(package: &Package) -> Option<Value> {
    let mut ranks: [Vec<String>; 6] = Default::default();
    let mut ids = package.keys(CHARACTER_TABLE, CHARS_CONTAINER)?;
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        if !id.starts_with("char_") {
            continue;
        }
        let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else {
            continue;
        };
        if record.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let Some(rank) = ranks.get_mut(record.i64("Rarity").unwrap_or(0) as usize) else {
            continue;
        };
        rank.push(id);
    }
    // 首次十抽与六星保底必须有可抽的对应稀有度。
    if ranks[FIVE_STAR as usize].is_empty() || ranks[SIX_STAR as usize].is_empty() {
        return None;
    }
    // 私服概率（1★ 至 6★）；同星级等概率，不沿用任何别的卡池的 UP。
    let weights = [1.0, 2.0, 37.0, 50.0, 8.0, 2.0];
    let total: f64 = ranks.iter().zip(weights)
        .filter(|(ids, _)| !ids.is_empty())
        .map(|(_, weight)| weight)
        .sum();
    let rows: Vec<_> = ranks.into_iter().zip(weights).enumerate().rev()
        .filter(|(_, (ids, _))| !ids.is_empty())
        .map(|(rank, (ids, weight))| json!({
            "rarityRank": rank, "charIdList": ids, "totalPercent": weight / total,
        }))
        .collect();
    Some(json!({
        "gachaObjGroups": null,
        "availCharInfo": {"perAvailList": rows},
        "upCharInfo": {"perCharList": []},
        "limitedChar": null,
        "weightUpCharInfoList": null,
        "gachaObjList": [
            {"gachaObject": "TEXT", "type": 0, "imageType": 0, "param": "全角色兜底池（私服）"},
            {"gachaObject": "TEXT", "type": 4, "imageType": 0, "param": "本期详情缺失，按下方的私服概率抽取，同星级等概率，无 UP。"},
        ],
    }))
}

/// 详情是否含可用稀有度列表。
fn has_avail(detail: &Value) -> bool {
    detail
        .get("availCharInfo")
        .and_then(|value| value.get("perAvailList"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .any(|entry| !string_list(entry.get("charIdList")).is_empty())
        })
        .unwrap_or(false)
}

/// 按当前内容包过滤详情里不存在的干员（版本差会让池里残留已删除干员）。
fn filter_detail(package: &Package, detail: &mut Value) {
    if let Some(list) = detail
        .get_mut("availCharInfo")
        .and_then(|value| value.get_mut("perAvailList"))
        .and_then(Value::as_array_mut)
    {
        list.retain_mut(|entry| {
            if let Some(ids) = entry.get_mut("charIdList").and_then(Value::as_array_mut) {
                ids.retain(|id| {
                    id.as_str()
                        .map(|id| char_exists(package, id))
                        .unwrap_or(false)
                });
                !ids.is_empty()
            } else {
                false
            }
        });
    }
    if let Some(list) = detail
        .get_mut("upCharInfo")
        .and_then(|value| value.get_mut("perCharList"))
        .and_then(Value::as_array_mut)
    {
        list.retain_mut(|entry| {
            if let Some(ids) = entry.get_mut("charIdList").and_then(Value::as_array_mut) {
                ids.retain(|id| {
                    id.as_str()
                        .map(|id| char_exists(package, id))
                        .unwrap_or(false)
                });
                !ids.is_empty()
            } else {
                false
            }
        });
    }
    if let Some(list) = detail.get_mut("limitedChar").and_then(Value::as_array_mut) {
        list.retain(|id| {
            id.as_str()
                .map(|id| char_exists(package, id))
                .unwrap_or(false)
        });
    }
    if let Some(list) = detail
        .get_mut("weightUpCharInfoList")
        .and_then(Value::as_array_mut)
    {
        list.retain(|entry| {
            entry
                .get("charId")
                .and_then(Value::as_str)
                .map(|id| char_exists(package, id))
                .unwrap_or(false)
        });
    }
}

/// 干员是否在当前内容包里。
pub fn char_exists(package: &Package, char_id: &str) -> bool {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .is_some()
}

/// 干员稀有度（0..5）。
pub fn char_rarity(package: &Package, char_id: &str) -> Option<i64> {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|record| record.i64("Rarity"))
}

/// JSON 字符串数组 → Vec<String>（忽略非字符串项）。
fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(|text| text.to_string()))
                .filter(|text| !text.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// 详情 availCharInfo.perAvailList 中某稀有度的条目。
fn avail_entry(detail: &Value, rank: i64) -> Option<&Value> {
    detail
        .get("availCharInfo")?
        .get("perAvailList")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("rarityRank").and_then(Value::as_i64) == Some(rank))
}

/// 详情 upCharInfo.perCharList 中某稀有度的条目。
fn per_char_entry(detail: &Value, rank: i64) -> Option<&Value> {
    detail
        .get("upCharInfo")?
        .get("perCharList")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("rarityRank").and_then(Value::as_i64) == Some(rank))
}

/// 详情某稀有度的候选干员列表（不含 UP）。
fn avail_chars(detail: &Value, rank: i64) -> Vec<String> {
    avail_entry(detail, rank)
        .map(|entry| string_list(entry.get("charIdList")))
        .unwrap_or_default()
}

/// 详情全部稀有度及其权重（totalPercent）。
fn rank_weights(detail: &Value) -> Vec<(i64, f64)> {
    detail
        .get("availCharInfo")
        .and_then(|value| value.get("perAvailList"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    let rank = entry.get("rarityRank").and_then(Value::as_i64)?;
                    let weight = entry
                        .get("totalPercent")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    Some((rank, weight))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 详情六星基础概率。
fn base_six_rate(detail: &Value) -> f64 {
    avail_entry(detail, SIX_STAR)
        .and_then(|entry| entry.get("totalPercent"))
        .and_then(Value::as_f64)
        .unwrap_or(0.02)
}

/// 规则类型 → 玩家存档 gacha 子结构名。
pub fn rule_container(rule_type: &str) -> &'static str {
    match rule_type {
        "ATTAIN" => "attain",
        "LIMITED" => "limit",
        "SINGLE" => "single",
        "CLASSIC" | "CLASSIC_ATTAIN" => "classic",
        "CLASSIC_DOUBLE" => "doubleGacha",
        "FESCLASSIC" => "fesClassic",
        "SPECIAL" => "special",
        "BACKFLOW" => "backflow",
        "DOUBLE" => "double",
        "NEWBEE" => "newbee",
        "LINKAGE" => "linkage",
        _ => "normal",
    }
}

/// 读取玩家的自选 UP 原值（gacha[子结构][poolId].upChar）。
fn player_up(state: &mut PlayerState, rule_type: &str, pool_id: &str) -> Option<Value> {
    let container = rule_container(rule_type);
    state.get(&["gacha", container, pool_id, "upChar"])
}

fn selection_matches(ranks: &[SelectionRank], up: &Value) -> bool {
    let Some(map) = up.as_object() else {
        return false;
    };
    map.len() == ranks.len()
        && ranks.iter().all(|entry| {
            let Some(list) = map.get(&entry.rank.to_string()).and_then(Value::as_array) else {
                return false;
            };
            list.len() == entry.count
                && list.iter().enumerate().all(|(index, value)| {
                    let Some(id) = value.as_str() else {
                        return false;
                    };
                    entry.candidates.iter().any(|candidate| candidate == id)
                        && !list[..index].iter().any(|previous| previous == value)
                })
        })
}

/// 只使用该池有官方候选表、档位及数量全部合法的已确认选择；旧档越界值不参与出货或详情。
fn selected_up(tables: &GachaTables, state: &mut PlayerState, pool: &PoolInfo) -> Option<Value> {
    let ranks = tables.selections.get(&pool.pool_id)?;
    player_up(state, &pool.rule_type, &pool.pool_id).filter(|up| selection_matches(ranks, up))
}

fn static_up_list(tables: &GachaTables, pool_id: &str, rank: i64) -> Vec<String> {
    tables
        .details
        .get(pool_id)
        .and_then(|detail| per_char_entry(detail, rank))
        .map(|entry| string_list(entry.get("charIdList")))
        .unwrap_or_default()
}

/// 自选 UP 字典中某稀有度的干员列表（兼容字典 / 数组 / 单字符串三种形态）。
pub fn up_for_rank(up: &Value, rank: i64) -> Vec<String> {
    match up {
        Value::Object(map) => {
            let key = rank.to_string();
            map.get(&key)
                .map(|value| string_list(Some(value)))
                .unwrap_or_default()
        }
        Value::Array(_) | Value::String(_) => string_list(Some(up)),
        _ => Vec::new(),
    }
}

/// 自选 UP 字典里出现的全部干员 id（校验用）。
fn up_all_chars(up: &Value) -> Vec<String> {
    let mut out = Vec::new();
    match up {
        Value::Object(map) => {
            for value in map.values() {
                out.extend(string_list(Some(value)));
            }
        }
        _ => out.extend(string_list(Some(up))),
    }
    out
}

/// 抽卡前的保底状态快照（官方字段 + DN 扩展 nonHit）。
#[derive(Debug, Clone, Copy)]
struct PityState {
    /// 累计抽数（官方字段，只增不减）。
    cnt: i64,
    /// 一次性五星保底点。
    max_cnt: i64,
    /// 一次性五星保底是否仍可用。
    avail: bool,
    /// 连续未出六星抽数（DN 扩展，官方在账号侧）。
    non_hit: i64,
}

/// v3 寻访抽取前的保底来源；随已抽出的角色一同写入 WAL，不能来自客户端请求。
/// `None` 表示旧历史未知，而不是零次。scope 固定后，重放不再重新解释详情文案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GachaPityRecord {
    pub scope: String,
    pub non_hit_before: Option<i64>,
    /// unknown / fresh / wal / six_star。
    pub source: String,
    pub source_ts: i64,
    /// 服务端新账号创建边界的持久见证；不随某一池出六星而丢失。
    #[serde(default)]
    pub fresh_origin: bool,
}

pub struct GachaV3Outcome {
    pub chars: Vec<CharGetOutcome>,
    pub pity: GachaPityRecord,
}

/// 只提取官方明确的跨池延续句。相同规则枚举可能同时包含标准和限定池，不能按枚举猜组。
/// 缺文案、独立池或文案歧义都保留 pool 作用域，不把它们混入已证共享组。
pub fn gacha_pity_scope(tables: &GachaTables, pool_id: &str) -> Result<String, RuleError> {
    let pool = tables.pool(pool_id).ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    if pool.rule_type == "BACKFLOW" {
        return Ok(format!("pool:{pool_id}"));
    }
    // Kernel Selection inherits Core headhunting's six-star counter even if
    // a locally reconstructed detail has no carry-over description.
    if pool.rule_type == "FESCLASSIC" {
        return Ok("classic".to_string());
    }
    fn collect(value: &Value, scopes: &mut (bool, bool)) {
        match value {
            Value::Array(values) => values.iter().for_each(|value| collect(value, scopes)),
            Value::Object(object)
                if object.get("gachaObject").and_then(Value::as_str) == Some("TEXT") =>
            {
                let Some(text) = object.get("param").and_then(Value::as_str) else {
                    return;
                };
                let mut plain = String::with_capacity(text.len());
                let mut in_tag = false;
                for ch in text.chars() {
                    match ch {
                        '<' => in_tag = true,
                        '>' => in_tag = false,
                        _ if !in_tag && !ch.is_whitespace() => plain.push(ch),
                        _ => {}
                    }
                }
                scopes.0 |= plain.contains("该次数不会因为【标准寻访】的结束而清零");
                scopes.1 |= plain.contains("该次数不会因为【中坚寻访】的结束而清零");
            }
            _ => {}
        }
    }
    let mut scopes = (false, false);
    if let Some(list) = tables
        .details
        .get(pool_id)
        .and_then(|detail| detail.get("gachaObjList"))
    {
        collect(list, &mut scopes);
    }
    Ok(match scopes {
        (true, false) => "standard".to_string(),
        (false, true) => "classic".to_string(),
        _ => format!("pool:{pool_id}"),
    })
}

fn validate_pity_record(record: &GachaPityRecord, pool_id: &str) -> Result<(), RuleError> {
    let scope_valid = matches!(record.scope.as_str(), "standard" | "classic")
        || record.scope == format!("pool:{pool_id}");
    let count_valid = record
        .non_hit_before
        .map(|count| count >= 0)
        .unwrap_or(true);
    let source_valid = match record.source.as_str() {
        "unknown" => record.non_hit_before.is_none(),
        "fresh" | "wal" | "six_star" => record.non_hit_before.is_some(),
        _ => false,
    };
    if !scope_valid || !count_valid || !source_valid || record.source_ts < 0 {
        return Err(RuleError::internal("v3 寻访保底来源记录无效"));
    }
    Ok(())
}

pub(crate) fn reset_return_pity(state: &mut PlayerState, pool_id: &str, now: i64) -> Result<(), RuleError> {
    state.remove_value_with_delta(&["gacha","backflow",pool_id])?;
    state.remove_value_with_delta(&["gacha","normal",pool_id])?;
    crate::ext::ext_remove(state, &["gacha","normal",pool_id])?;
    let fresh_origin = fresh_origin_v3(state)?;
    store_pity_record(state, &GachaPityRecord {
        scope: format!("pool:{pool_id}"), non_hit_before: Some(0),
        source: "wal".into(), source_ts: now, fresh_origin,
    })
}

fn store_pity_record(state: &mut PlayerState, record: &GachaPityRecord) -> Result<(), RuleError> {
    let origin = fresh_origin_v3(state)?;
    if origin && !record.fresh_origin {
        return Err(RuleError::internal("v3 寻访新档来源见证冲突"));
    }
    if record.fresh_origin && !origin {
        if no_pity_v3_ledger(state) {
            // 首次可信恢复必须重建创建边界的全部效果，不只补本次抽取的 scope。
            // initializer 先写全局见证，再调用本函数存 standard/classic，因此不会递归初始化。
            initialize_fresh_gacha_pity(state)?;
        } else {
            ext_set_i64(state, &["gacha", "freshOriginV3"], 1)?;
        }
    }
    let path = ["gacha", "pityV3", record.scope.as_str()];
    ext_set_i64(state, &[path[0], path[1], path[2], "version"], 3)?;
    crate::ext::ext_set(
        state,
        &[path[0], path[1], path[2], "source"],
        json!(record.source),
    )?;
    ext_set_i64(
        state,
        &[path[0], path[1], path[2], "sourceTs"],
        record.source_ts,
    )?;
    if let Some(count) = record.non_hit_before {
        ext_set_i64(state, &[path[0], path[1], path[2], "nonHit"], count)?;
    } else {
        crate::ext::ext_remove(state, &[path[0], path[1], path[2], "nonHit"])?;
    }
    Ok(())
}

/// 仅由服务端已证明「无导入种子、无存档、无待重放日志」的新账号创建边界调用。
/// 不检查空 gacha 推断新账号；不覆盖已有账本。创建来源时间 0 不代表一次业务重置。
pub fn initialize_fresh_gacha_pity(state: &mut PlayerState) -> Result<(), RuleError> {
    // 只在完全没有 v3 历史时建立全局新档见证；已有来源不能被此函数重新解释。
    if no_pity_v3_ledger(state) {
        ext_set_i64(state, &["gacha", "freshOriginV3"], 1)?;
    }
    let fresh_origin = fresh_origin_v3(state)?;
    for scope in ["standard", "classic"] {
        if !state.contains(&["dnExt", "gacha", "pityV3", scope]) {
            store_pity_record(
                state,
                &GachaPityRecord {
                    scope: scope.to_string(),
                    non_hit_before: Some(0),
                    source: "fresh".to_string(),
                    source_ts: 0,
                    fresh_origin,
                },
            )?;
        }
    }
    Ok(())
}

fn no_pity_v3_ledger(state: &mut PlayerState) -> bool {
    match state.get(&["dnExt", "gacha", "pityV3"]) {
        None => true,
        Some(Value::Object(map)) => map.is_empty(),
        _ => false,
    }
}

fn fresh_origin_v3(state: &mut PlayerState) -> Result<bool, RuleError> {
    match state.get(&["dnExt", "gacha", "freshOriginV3"]) {
        None => Ok(false),
        Some(value) if value.as_i64() == Some(1) => Ok(true),
        _ => Err(RuleError::internal("v3 寻访新档来源见证无效")),
    }
}

fn read_pity_record_v3(
    state: &mut PlayerState,
    scope: String,
    pool_id: &str,
) -> Result<Option<GachaPityRecord>, RuleError> {
    if !state.contains(&["dnExt", "gacha", "pityV3", &scope]) {
        return Ok(None);
    }
    let count = state.get(&["dnExt", "gacha", "pityV3", &scope, "nonHit"]);
    if count
        .as_ref()
        .map(|value| value.as_i64().is_none())
        .unwrap_or(false)
    {
        return Err(RuleError::internal("v3 寻访保底计数类型无效"));
    }
    let record = GachaPityRecord {
        non_hit_before: count.and_then(|value| value.as_i64()),
        source: state
            .get_str(&["dnExt", "gacha", "pityV3", &scope, "source"])
            .unwrap_or_default(),
        source_ts: ext_get_i64(state, &["gacha", "pityV3", &scope, "sourceTs"])
            .ok_or_else(|| RuleError::internal("v3 寻访保底来源时间缺失"))?,
        scope,
        fresh_origin: fresh_origin_v3(state)?,
    };
    if ext_get_i64(state, &["gacha", "pityV3", &record.scope, "version"]) != Some(3) {
        return Err(RuleError::internal("v3 寻访保底账本版本无效"));
    }
    validate_pity_record(&record, pool_id)?;
    Ok(Some(record))
}

fn read_live_pity_record_v3(
    state: &mut PlayerState, scope: String, pool_id: &str,
) -> Result<Option<GachaPityRecord>, RuleError> {
    let shared = read_pity_record_v3(state, scope.clone(), pool_id)?;
    const SPLIT_POOL: &str = "FESCLASSIC_79_0_1";
    if shared.is_some() || scope != "classic" {
        return Ok(shared);
    }
    // The original repair temporarily isolated this one banner. A witnessed
    // six-star reset makes its post-reset count usable when no shared ledger
    // exists. Do not add counts or overwrite an existing Core ledger.
    let legacy = read_pity_record_v3(state, format!("pool:{SPLIT_POOL}"), SPLIT_POOL)?;
    Ok(legacy
        .filter(|record| record.source == "six_star")
        .map(|record| GachaPityRecord { scope, ..record }))
}

#[cfg(test)]
mod kernel_split_pity_tests {
    use super::*;

    #[test]
    fn known_split_pool_counter_is_used_only_when_shared_core_ledger_is_absent() {
        let mut state = PlayerState::from_save_str(r#"{}"#).unwrap();
        let mut old = GachaPityRecord {
            scope: "pool:FESCLASSIC_79_0_1".into(), non_hit_before: Some(15),
            source: "six_star".into(), source_ts: 100, fresh_origin: false,
        };
        store_pity_record(&mut state, &old).unwrap();
        let split = read_live_pity_record_v3(&mut state, "classic".into(), "FESCLASSIC_79_0_1").unwrap().unwrap();
        assert_eq!((split.scope.as_str(), split.non_hit_before), ("classic", Some(15)));
        assert!(read_pity_record_v3(&mut state, "classic".into(), "FESCLASSIC_79_0_1").unwrap().is_none());
        old.scope = "classic".into();
        old.non_hit_before = Some(54);
        store_pity_record(&mut state, &old).unwrap();
        let shared = read_live_pity_record_v3(&mut state, "classic".into(), "FESCLASSIC_79_0_1").unwrap().unwrap();
        assert_eq!(shared.non_hit_before, Some(54));
    }
}

fn prepare_pity_v3(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool_id: &str,
    now: i64,
    recorded: bool,
    record: Option<&GachaPityRecord>,
) -> Result<GachaPityRecord, RuleError> {
    if let Some(record) = record {
        validate_pity_record(record, pool_id)?;
        if fresh_origin_v3(state)? && !record.fresh_origin {
            return Err(RuleError::internal("v3 寻访新档来源见证冲突"));
        }
        // 已接受 WAL 的 scope 就是事实；live 的显式初始化只能用于该池当前已证作用域。
        if !recorded && record.scope != gacha_pity_scope(tables, pool_id)? {
            return Err(RuleError::internal("v3 寻访保底初始化作用域不匹配"));
        }
        return Ok(record.clone());
    }
    if recorded {
        return Err(RuleError::internal("v3 寻访回放缺少保底来源记录"));
    }
    let scope = gacha_pity_scope(tables, pool_id)?;
    if let Some(record) = read_live_pity_record_v3(state, scope.clone(), pool_id)? {
        return Ok(record);
    }
    let fresh_origin = fresh_origin_v3(state)?;
    let record = GachaPityRecord {
        scope,
        non_hit_before: fresh_origin.then_some(0),
        source: if fresh_origin { "fresh" } else { "unknown" }.to_string(),
        source_ts: if fresh_origin { 0 } else { now },
        fresh_origin,
    };
    validate_pity_record(&record, pool_id)?;
    Ok(record)
}

fn advance_pity_v3(record: &mut GachaPityRecord, rank: i64, now: i64) -> Result<(), RuleError> {
    if rank == SIX_STAR {
        record.non_hit_before = Some(0);
        record.source = "six_star".to_string();
        record.source_ts = now;
    } else if let Some(count) = record.non_hit_before {
        record.non_hit_before = Some(
            count
                .checked_add(1)
                .ok_or_else(|| RuleError::internal("v3 寻访连续计数溢出"))?,
        );
    }
    Ok(())
}

fn read_pity(state: &mut PlayerState, pool_id: &str) -> PityState {
    PityState {
        cnt: state
            .get_i64(&["gacha", "normal", pool_id, "cnt"])
            .unwrap_or(0),
        max_cnt: state
            .get_i64(&["gacha", "normal", pool_id, "maxCnt"])
            .unwrap_or(DEFAULT_MAX_CNT),
        avail: state
            .get(&["gacha", "normal", pool_id, "avail"])
            .and_then(|value| value.as_bool())
            .unwrap_or(true),
        non_hit: ext_get_i64(state, &["gacha", "normal", pool_id, "nonHit"]).unwrap_or(0),
    }
}

fn write_pity(state: &mut PlayerState, pool_id: &str, pity: &PityState) -> Result<(), RuleError> {
    // 首次抽卡补齐官方结构（rarity 由客户端用于展示，保持 4 起）。
    // 注意：不要整对象写入（对象值会落成 Raw 叶子，后续子路径写入会报
    // "hits a non-object"），逐字段写入让 set_at 自动补建中间对象。
    if !state.contains(&["gacha", "normal", pool_id]) {
        state.set_i64(&["gacha", "normal", pool_id, "cnt"], 0)?;
        state.set_i64(&["gacha", "normal", pool_id, "maxCnt"], pity.max_cnt)?;
        state.set_i64(&["gacha", "normal", pool_id, "rarity"], FIVE_STAR)?;
        state.set_value(
            &["gacha", "normal", pool_id, "avail"],
            Value::Bool(pity.avail),
        )?;
    }
    state.set_i64(&["gacha", "normal", pool_id, "cnt"], pity.cnt)?;
    ext_set_i64(state, &["gacha", "normal", pool_id, "nonHit"], pity.non_hit)?;
    state.set_value(
        &["gacha", "normal", pool_id, "avail"],
        Value::Bool(pity.avail),
    )?;
    Ok(())
}

/// 新手池本次抽卡前的账本视图（换池视为重新起算）。
fn newbee_cnt(state: &mut PlayerState, pool_id: &str) -> i64 {
    if state.get_str(&["gacha", "newbee", "poolId"]).as_deref() == Some(pool_id) {
        state.get_i64(&["gacha", "newbee", "cnt"]).unwrap_or(0)
    } else {
        0
    }
}

/// 新手池次数上限校验（在扣费与抽取之前）。
fn assert_newbee_quota(
    state: &mut PlayerState,
    pool: &PoolInfo,
    count: i64,
) -> Result<(), RuleError> {
    if pool.rule_type != "NEWBEE" || pool.times <= 0 {
        return Ok(());
    }
    let used = newbee_cnt(state, &pool.pool_id);
    if used + count > pool.times {
        return Err(RuleError::bad_request(format!(
            "新手池抽取次数已用完（{used}/{}）",
            pool.times
        )));
    }
    Ok(())
}

/// 新手池第 n 抽的账本推进；返回是否强制六星。
fn advance_newbee(state: &mut PlayerState, pool: &PoolInfo) -> Result<bool, RuleError> {
    if pool.rule_type != "NEWBEE" {
        return Ok(false);
    }
    let used = newbee_cnt(state, &pool.pool_id);
    let next = used + 1;
    let limit = pool.times.max(0);
    state.set_value(
        &["gacha", "newbee", "poolId"],
        Value::String(pool.pool_id.clone()),
    )?;
    state.set_i64(&["gacha", "newbee", "cnt"], next)?;
    let last = limit > 0 && next >= limit;
    state.set_i64(&["gacha", "newbee", "openFlag"], if last { 0 } else { 1 })?;
    Ok(last)
}

/// 限定池每日免费次数刷新（leastFree 按自然日重置；DN 扩展 freeDay 记日序）。
fn refresh_limit_free(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool_id: &str,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(free) = tables.free.get(pool_id) else {
        return Ok(false);
    };
    let day = now.div_euclid(86_400);
    if ext_get_i64(state, &["gacha", "limit", pool_id, "freeDay"]) == Some(day) {
        return Ok(false);
    }
    let count = if free.count > 0 && now >= free.open_time && now <= free.end_time {
        free.count
    } else {
        0
    };
    ext_set_i64(state, &["gacha", "limit", pool_id, "freeDay"], day)?;
    state.set_i64(&["gacha", "limit", pool_id, "leastFree"], count)?;
    Ok(true)
}

/// 限定池累计抽数 +1（300 抽赠送判定用）。
fn advance_limit_cnt(state: &mut PlayerState, pool_id: &str) -> Result<(), RuleError> {
    let cnt = state
        .get_i64(&["gacha", "limit", pool_id, "poolCnt"])
        .unwrap_or(0)
        + 1;
    state.set_i64(&["gacha", "limit", pool_id, "poolCnt"], cnt)?;
    Ok(())
}

/// 解析联动井参数；非联动池、参数缺失或目标干员不在当前内容包时返回 None。
fn linkage_well(
    package: &Package,
    tables: &GachaTables,
    pool: &PoolInfo,
) -> Option<LinkageWell> {
    if pool.rule_type != "LINKAGE" || pool.linkage_rule_id.is_empty() {
        return None;
    }
    let (threshold, looping) = if pool.loop_target_6_count > 0 {
        (pool.loop_target_6_count, true)
    } else if pool.guarantee_target_6_count > 0 {
        (pool.guarantee_target_6_count, false)
    } else {
        return None;
    };
    let mut target = pool.guarantee_target_6_char.clone();
    if target.is_empty() {
        target = static_up_list(tables, &pool.pool_id, SIX_STAR)
            .into_iter()
            .next()
            .unwrap_or_default();
    }
    if target.is_empty() || !char_exists(package, &target) {
        return None;
    }
    Some(LinkageWell {
        rule_id: pool.linkage_rule_id.clone(),
        threshold,
        target,
        looping,
    })
}

/// 读联动井账本（缺省视为「未命中目标、计数满格」）。
fn linkage_read(
    state: &mut PlayerState,
    pool: &PoolInfo,
    well: &LinkageWell,
) -> (bool, String, i64) {
    let pool_id = pool.pool_id.as_str();
    let rule_id = well.rule_id.as_str();
    let must6 = state
        .get(&["gacha", "linkage", pool_id, rule_id, "must6"])
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    let mut char_id = state
        .get_str(&["gacha", "linkage", pool_id, rule_id, "must6Char"])
        .unwrap_or_default();
    if char_id.is_empty() {
        char_id = well.target.clone();
    }
    let count = state
        .get_i64(&["gacha", "linkage", pool_id, rule_id, "must6Count"])
        .unwrap_or(well.threshold);
    (must6, char_id, count)
}

/// 本抽是否触发联动井（返回必得六星）。
fn linkage_force_target(
    package: &Package,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    ordinal: i64,
) -> Option<String> {
    let well = linkage_well(package, tables, pool)?;
    let (must6, char_id, count) = linkage_read(state, pool, &well);
    if well.looping {
        // 循环井按剩余抽数推进：剩 1 抽时下一抽必得。
        if count <= 1 {
            return Some(char_id);
        }
        return None;
    }
    if must6 && ordinal >= well.threshold {
        return Some(well.target.clone());
    }
    None
}

/// 抽后推进联动井账本（官方字段 gacha.linkage[poolId][ruleId]）。
fn finish_linkage(
    package: &Package,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    ordinal: i64,
    char_id: &str,
) -> Result<(), RuleError> {
    let Some(well) = linkage_well(package, tables, pool) else {
        return Ok(());
    };
    let pool_id = pool.pool_id.as_str();
    let rule_id = well.rule_id.as_str();
    if char_id == well.target {
        if well.looping {
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6"],
                Value::Bool(true),
            )?;
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6Char"],
                Value::String(well.target.clone()),
            )?;
            state.set_i64(
                &["gacha", "linkage", pool_id, rule_id, "must6Count"],
                well.threshold,
            )?;
        } else {
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6"],
                Value::Bool(false),
            )?;
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6Char"],
                Value::String(String::new()),
            )?;
            state.set_i64(&["gacha", "linkage", pool_id, rule_id, "must6Count"], 0)?;
        }
        return Ok(());
    }
    if well.looping {
        let (_, _, count) = linkage_read(state, pool, &well);
        state.set_i64(
            &["gacha", "linkage", pool_id, rule_id, "must6Count"],
            (count - 1).max(1),
        )?;
        return Ok(());
    }
    let (must6, _, _) = linkage_read(state, pool, &well);
    if must6 {
        state.set_i64(
            &["gacha", "linkage", pool_id, rule_id, "must6Count"],
            (well.threshold - ordinal).max(0),
        )?;
    }
    Ok(())
}

/// v3 新联动节点只初始化已证六星井字段。旧函数的 next5 / must6Level 默认值不扩散到新记录。
fn finish_linkage_v3(
    package: &Package,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    ordinal: i64,
    char_id: &str,
) -> Result<(), RuleError> {
    if let Some(well) = linkage_well(package, tables, pool) {
        let pool_id = pool.pool_id.as_str();
        let rule_id = well.rule_id.as_str();
        if !state.contains(&["gacha", "linkage", pool_id, rule_id]) {
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6"],
                json!(true),
            )?;
            state.set_value(
                &["gacha", "linkage", pool_id, rule_id, "must6Char"],
                json!(well.target),
            )?;
            state.set_i64(
                &["gacha", "linkage", pool_id, rule_id, "must6Count"],
                well.threshold,
            )?;
        }
    }
    finish_linkage(package, tables, state, pool, ordinal, char_id)
}

/// 确定性随机源（splitmix64；与公开招募同口径）。
struct Rng {
    state: u64,
}

impl Rng {
    /// v3 的熵由调用方提供；规则不读取系统时钟或进程信息。
    fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    /// [0,1) 均匀随机数。
    fn next_f64(&mut self) -> f64 {
        crate::random::next_f64(&mut self.state)
    }

    fn bounded(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (crate::random::next_u64(&mut self.state) % bound as u64) as usize
    }

    fn pick<'a>(&mut self, items: &'a [String]) -> Option<&'a String> {
        if items.is_empty() {
            return None;
        }
        items.get(self.bounded(items.len()))
    }

    fn weighted(&mut self, weights: &[(i64, f64)]) -> i64 {
        let total: f64 = weights.iter().map(|(_, weight)| *weight).sum();
        let mut point = self.next_f64() * total;
        for (key, weight) in weights {
            if point < *weight {
                return *key;
            }
            point -= *weight;
        }
        weights.last().map(|(key, _)| *key).unwrap_or(FIVE_STAR)
    }
}

/// 连续未中六星对应的实际稀有度概率；展示与抽取共用，保留 v2 原有计算顺序。
fn six_star_rate(detail: &Value, non_hit: i64) -> f64 {
    let per6 = (base_six_rate(detail)
        + if non_hit < 49 {
            0.0
        } else {
            (non_hit - 49) as f64 * 0.02
        })
    .clamp(0.0, 1.0);
    per6
}

/// 官方 RATE_UP_6 提示是连续未中六星导致的出率提升；不等同于 UP 名单或其它强制出货。
/// 旧历史未知时仅反映本服务当前实际使用的 per-pool 兼容值，不证明官服历史计数。
pub fn pool_has_rate_up(
    tables: Option<&GachaTables>,
    state: &mut PlayerState,
    pool_id: &str,
) -> Result<bool, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let scope = gacha_pity_scope(tables, pool_id)?;
    let detail = tables
        .effective_detail(pool_id)
        .ok_or_else(|| RuleError::internal(format!("卡池 {pool_id} 没有可用详情")))?;
    let known =
        read_live_pity_record_v3(state, scope, pool_id)?.and_then(|record| record.non_hit_before);
    let count = known.unwrap_or_else(|| read_pity(state, pool_id).non_hit);
    Ok(six_star_rate(detail, count) > base_six_rate(detail))
}

/// 按保底状态摇一次稀有度。
fn roll_rank(rng: &mut Rng, detail: &Value, pity: &PityState) -> i64 {
    let per6 = six_star_rate(detail, pity.non_hit);
    let next_cnt = pity.cnt + 1;
    if rng.next_f64() < per6 {
        return SIX_STAR;
    }
    // 六星已经在上一阶段完成判定；再次把六星纳入权重会把基础 2% 叠成 3.96%。
    let weights: Vec<_> = rank_weights(detail)
        .into_iter()
        .filter(|(rank, weight)| *rank != SIX_STAR && *weight > 0.0)
        .collect();
    let picked = if weights.is_empty() {
        FIVE_STAR
    } else {
        rng.weighted(&weights)
    };
    if picked < FIVE_STAR && next_cnt == pity.max_cnt && pity.avail {
        FIVE_STAR
    } else {
        picked
    }
}

/// 在某稀有度里选一名干员：自选 > 静态 UP 概率档 > 全池（weightUp 扩权 4 份）。
fn choose_char(
    rng: &mut Rng,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    rank: i64,
    ensure: Option<&str>,
) -> Result<String, RuleError> {
    if let Some(char_id) = ensure.filter(|value| !value.is_empty()) {
        return Ok(char_id.to_string());
    }
    let detail = tables
        .effective_detail(&pool.pool_id)
        .ok_or_else(|| RuleError::internal("卡池详情数据未加载"))?;
    if let Some(up) = selected_up(tables, state, pool) {
        if let Some(selection) = tables
            .selections
            .get(&pool.pool_id)
            .and_then(|ranks| ranks.iter().find(|entry| entry.rank == rank))
        {
            let chosen = up_for_rank(&up, rank);
            let candidates = if rng.next_f64() < selection.percent {
                chosen
            } else {
                avail_chars(detail, rank)
                    .into_iter()
                    .filter(|id| !chosen.contains(id))
                    .collect()
            };
            return rng
                .pick(&candidates)
                .cloned()
                .ok_or_else(|| RuleError::internal("自选卡池候选列表为空"));
        }
    }
    let static_entry = per_char_entry(detail, rank);
    let candidates: Vec<String> = if let Some(entry) = static_entry {
        let percent = entry
            .get("percent")
            .and_then(Value::as_f64)
            .unwrap_or(DEFAULT_UP_PERCENT);
        let count = entry.get("count").and_then(Value::as_i64).unwrap_or(1);
        if rng.next_f64() < percent * count as f64 {
            string_list(entry.get("charIdList"))
        } else {
            let up_set: Vec<String> = string_list(entry.get("charIdList"));
            let mut list = avail_chars(detail, rank);
            if let Some(weights) = detail.get("weightUpCharInfoList").and_then(Value::as_array) {
                for extra in weights {
                    if extra.get("rarityRank").and_then(Value::as_i64) != Some(rank) {
                        continue;
                    }
                    if let Some(char_id) = extra.get("charId").and_then(Value::as_str) {
                        list.extend(std::iter::repeat(char_id.to_string()).take(4));
                    }
                }
            }
            list.retain(|char_id| !up_set.contains(char_id));
            list
        }
    } else {
        avail_chars(detail, rank)
    };
    rng.pick(&candidates).cloned().ok_or_else(|| {
        RuleError::internal(format!("卡池 {} 稀有度 {rank} 没有可用干员", pool.pool_id))
    })
}

/// 扣费项。
#[derive(Debug, Clone)]
struct Cost {
    id: String,
    ty: String,
    count: i64,
}

impl Cost {
    fn new(id: impl Into<String>, ty: impl Into<String>, count: i64) -> Self {
        Self {
            id: id.into(),
            ty: ty.into(),
            count,
        }
    }

    fn is_free(&self) -> bool {
        self.ty == "LIMITED_FREE_GACHA"
    }
}

/// 把 useTkt + itemId/itemList 解析为扣费项（非法券种/空消耗/少付 → 400）。
fn resolve_cost(
    package: &Package,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    now: i64,
    use_tkt: i64,
    item_id: Option<&str>,
    item_list: &[(String, i64)],
    ten: bool,
) -> Result<Vec<Cost>, RuleError> {
    if ten {
        match use_tkt {
            gacha_type::DIAMOND => {
                let amount = if pool.price > 0 {
                    pool.price * 10
                } else {
                    6000
                };
                Ok(vec![Cost::new(DIAMOND_SHARD_ID, "DIAMOND_SHD", amount)])
            }
            gacha_type::TEN_TICKET => {
                // 限定池优先扣当期限定十连券（内容包 LimitTenGachaItem + EndTime 窗口），
                // 没有可用限定券时回退普通十连券（保持既有语义）。
                if let Some(item_id) = tables.limited_ten_ticket(pool, now) {
                    let cost = Cost::new(item_id, "LIMITED_TKT_GACHA_10", 1);
                    if cost_balance(state, &cost, &pool.pool_id) >= cost.count {
                        return Ok(vec![cost]);
                    }
                }
                Ok(vec![Cost::new("TKT_GACHA_10", "TKT_GACHA_10", 1)])
            }
            gacha_type::TEN_SINGLE_TKT => Ok(vec![Cost::new("TKT_GACHA", "TKT_GACHA", 10)]),
            gacha_type::CLASSIC_TEN => Ok(vec![Cost::new(
                "CLASSIC_TKT_GACHA_10",
                "CLASSIC_TKT_GACHA_10",
                1,
            )]),
            gacha_type::CLASSIC_TEN_SINGLE => Ok(vec![Cost::new(
                "CLASSIC_TKT_GACHA",
                "CLASSIC_TKT_GACHA",
                10,
            )]),
            gacha_type::COMBINE_TEN | gacha_type::USE_ITEM => {
                if item_list.is_empty() {
                    return Err(RuleError::bad_request(
                        "使用组合券或道具十连时必须提供 itemList",
                    ));
                }
                // 同一物品可能在 itemList 中重复出现。先按 id 聚合（保留首次出现顺序），
                // 用聚合总量做白名单/库存/价值校验，再按聚合项扣费：避免逐项校验通过、
                // 逐项扣减中途失败导致「400 但已扣一部分」。
                let mut merged: Vec<(String, i64)> = Vec::with_capacity(item_list.len());
                for (id, count) in item_list {
                    if *count <= 0 {
                        return Err(RuleError::bad_request("抽卡道具数量必须为正"));
                    }
                    match merged
                        .iter_mut()
                        .find(|(existing, _)| existing.as_str() == id.as_str())
                    {
                        Some((_, total)) => *total = total.saturating_add(*count),
                        None => merged.push((id.clone(), *count)),
                    }
                }
                let mut costs = Vec::with_capacity(merged.len());
                for (id, count) in &merged {
                    costs.push(ten_item_cost(package, tables, pool, now, id, *count)?);
                }
                // 防少付：整单价值必须覆盖 10 抽（单抽券按池单价折算，混合支付同理）。
                let unit = if pool.price > 0 { pool.price } else { 600 };
                let mut value = 0i64;
                for cost in &costs {
                    value = value.saturating_add(ten_cost_value(cost, unit));
                }
                if value < unit.saturating_mul(10) {
                    return Err(RuleError::bad_request("十连所付抽卡券不足 10 抽"));
                }
                Ok(costs)
            }
            other => Err(RuleError::bad_request(format!(
                "不支持的抽卡类型：{other}（十连入口）"
            ))),
        }
    } else {
        match use_tkt {
            gacha_type::DIAMOND => {
                let amount = if pool.price > 0 { pool.price } else { 600 };
                Ok(vec![Cost::new(DIAMOND_SHARD_ID, "DIAMOND_SHD", amount)])
            }
            gacha_type::SINGLE_TICKET => Ok(vec![Cost::new("TKT_GACHA", "TKT_GACHA", 1)]),
            gacha_type::LIMIT_SINGLE => Ok(vec![Cost::new(
                "LIMITED_FREE_GACHA",
                "LIMITED_FREE_GACHA",
                1,
            )]),
            gacha_type::USE_ITEM => {
                let Some(id) = item_id.filter(|value| !value.is_empty()) else {
                    return Err(RuleError::bad_request("使用道具抽卡时必须提供 itemId"));
                };
                Ok(vec![item_cost(package, id, 1)?])
            }
            gacha_type::CLASSIC_SINGLE => {
                Ok(vec![Cost::new("CLASSIC_TKT_GACHA", "CLASSIC_TKT_GACHA", 1)])
            }
            other => Err(RuleError::bad_request(format!(
                "不支持的抽卡类型：{other}（单抽入口）"
            ))),
        }
    }
}

/// 道具扣费项：类型从 item_table 反查（未知物品 → 400，防免费抽）。
fn item_cost(package: &Package, id: &str, count: i64) -> Result<Cost, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("抽卡道具数量必须为正"));
    }
    let ty = item_type_name(package, id)
        .ok_or_else(|| RuleError::bad_request(format!("物品不存在或不可用于抽卡：{id}")))?;
    Ok(Cost::new(id, ty, count))
}

/// 十连 itemList 的一件抽卡货币：只接受券/合成玉；限定十连券还须存在（内容包
/// LimitTenGachaItem）、未过 EndTime 且归属当前 LIMITED 池（防跨池/过期券与任意道具抵扣）。
fn ten_item_cost(
    package: &Package,
    tables: &GachaTables,
    pool: &PoolInfo,
    now: i64,
    id: &str,
    count: i64,
) -> Result<Cost, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("抽卡道具数量必须为正"));
    }
    let ty = item_type_name(package, id)
        .ok_or_else(|| RuleError::bad_request(format!("物品不存在或不可用于抽卡：{id}")))?;
    match ty.as_str() {
        "DIAMOND_SHD"
        | "TKT_GACHA"
        | "TKT_GACHA_10"
        | "CLASSIC_TKT_GACHA"
        | "CLASSIC_TKT_GACHA_10"
        | "LINKAGE_TKT_GACHA"
        | "LINKAGE_TKT_GACHA_10"
        | "EXCLUSIVE_TKT_GACHA"
        | "EXCLUSIVE_TKT_GACHA_10" => Ok(Cost::new(id, ty, count)),
        "LIMITED_TKT_GACHA_10" => {
            let Some(end_time) = tables.limit_ten.get(id).copied() else {
                return Err(RuleError::bad_request(format!("限定寻访凭证不存在：{id}")));
            };
            if now > end_time {
                return Err(RuleError::bad_request(format!("限定寻访凭证已过期：{id}")));
            }
            if tables.limited_ten_ticket(pool, now) != Some(id) {
                return Err(RuleError::bad_request(format!(
                    "限定寻访凭证与当前卡池不匹配：{id}"
                )));
            }
            Ok(Cost::new(id, ty, count))
        }
        _ => Err(RuleError::bad_request(format!("物品不可用于抽卡：{id}"))),
    }
}

/// 扣费项折算的抽数价值（单位：合成玉；单抽券 1 张 = unit，十连券 1 张 = unit×10）。
fn ten_cost_value(cost: &Cost, unit: i64) -> i64 {
    match cost.ty.as_str() {
        "DIAMOND_SHD" => cost.count,
        "TKT_GACHA" | "CLASSIC_TKT_GACHA" | "LINKAGE_TKT_GACHA" | "EXCLUSIVE_TKT_GACHA" => {
            cost.count.saturating_mul(unit)
        }
        "TKT_GACHA_10"
        | "CLASSIC_TKT_GACHA_10"
        | "LINKAGE_TKT_GACHA_10"
        | "EXCLUSIVE_TKT_GACHA_10"
        | "LIMITED_TKT_GACHA_10" => cost.count.saturating_mul(unit).saturating_mul(10),
        _ => 0,
    }
}

/// 某项扣费的当前余额。
fn cost_balance(state: &mut PlayerState, cost: &Cost, pool_id: &str) -> i64 {
    if cost.is_free() {
        return state
            .get_i64(&["gacha", "limit", pool_id, "leastFree"])
            .unwrap_or(0);
    }
    if let Some(field) = status_field(&cost.ty) {
        return state.get_i64(&["status", field]).unwrap_or(0);
    }
    if crate::item::is_consumable_type(&cost.ty) {
        return state
            .get_i64(&["consumable", &cost.id, "", "count"])
            .unwrap_or(0);
    }
    state.inventory_count(&cost.id)
}

/// 扣费前整体校验（任何一项不足 → 400）。
fn check_costs(state: &mut PlayerState, costs: &[Cost], pool_id: &str) -> Result<(), RuleError> {
    for cost in costs {
        if cost_balance(state, cost, pool_id) < cost.count {
            return Err(RuleError::bad_request("资源不足，无法抽卡"));
        }
    }
    Ok(())
}

/// 真正扣费（免费次数扣 leastFree，其余按类型扣）。
fn deduct_costs(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    costs: &[Cost],
    pool_id: &str,
) -> Result<(), RuleError> {
    for cost in costs {
        if cost.is_free() {
            let left = cost_balance(state, cost, pool_id) - cost.count;
            state.set_i64(&["gacha", "limit", pool_id, "leastFree"], left.max(0))?;
            continue;
        }
        deduct(state, &cost.ty, &cost.id, &cost.id, None, cost.count)?;
        if cost.ty == "GOLD" {
            crate::mission::mission_only::record_gold(state, package, now, cost.count)?;
        }
    }
    Ok(())
}

/// v3 按真实 Int32 实例键支付消耗品券；旧版本保持历史实例/库存解释。
fn consumable_cost_v3(cost: &Cost) -> bool {
    crate::item::is_consumable_type(&cost.ty) || cost.ty == "LINKAGE_TKT_GACHA"
}

#[derive(Debug)]
struct ConsumableDebitV3 {
    item_id: String,
    inst_id: String,
    ts: i64,
    count: i64,
}

fn valid_consumables_v3(
    state: &mut PlayerState,
    item_id: &str,
    now: i64,
) -> Result<Vec<(i64, i32, String, i64)>, RuleError> {
    let mut seen = std::collections::BTreeSet::new();
    let mut instances = Vec::new();
    for key in state
        .object_keys(&["consumable", item_id])
        .unwrap_or_default()
    {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::bad_request("寻访券实例键不是有效 Int32"))?;
        if !seen.insert(id) {
            return Err(RuleError::bad_request("寻访券实例编号重复"));
        }
        let count = state
            .get_i64(&["consumable", item_id, &key, "count"])
            .unwrap_or(0);
        let ts = state
            .get_i64(&["consumable", item_id, &key, "ts"])
            .unwrap_or(0);
        if count > 0 && (ts < 0 || ts > now) {
            instances.push((ts, id, key, count));
        }
    }
    instances.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(instances)
}

/// 当前原生客户端已证 ItemType=94；内容包 Items 有该原值，但其旧枚举表缺94。
/// 只在 v3 按实际记录映射，不按道具名猜型，也不改变旧 item_type_name/WAL 解释。
fn item_cost_v3(package: &Package, id: &str, count: i64) -> Result<Cost, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("抽卡道具数量必须为正"));
    }
    if package
        .record("item_table", "Items", id)
        .and_then(|record| record.i64("ItemType"))
        == Some(94)
    {
        return Ok(Cost::new(id, "LINKAGE_TKT_GACHA", count));
    }
    item_cost(package, id, count)
}

/// v3补当前缺失枚举及真实实例余额，旧解析器保留原样。
fn resolve_cost_v3(
    package: &Package,
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    now: i64,
    use_tkt: i64,
    item_id: Option<&str>,
    item_list: &[(String, i64)],
    ten: bool,
) -> Result<Vec<Cost>, RuleError> {
    if !ten && use_tkt == gacha_type::USE_ITEM {
        let id = item_id
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("使用道具抽卡时必须提供 itemId"))?;
        return Ok(vec![item_cost_v3(package, id, 1)?]);
    }
    if ten && matches!(use_tkt, gacha_type::COMBINE_TEN | gacha_type::USE_ITEM) {
        if item_list.is_empty() {
            return Err(RuleError::bad_request(
                "使用组合券或道具十连时必须提供 itemList",
            ));
        }
        let mut merged: Vec<(String, i64)> = Vec::new();
        for (id, count) in item_list {
            if *count <= 0 {
                return Err(RuleError::bad_request("抽卡道具数量必须为正"));
            }
            if let Some((_, total)) = merged.iter_mut().find(|(existing, _)| existing == id) {
                *total = total.saturating_add(*count);
            } else {
                merged.push((id.clone(), *count));
            }
        }
        let mut costs = Vec::new();
        for (id, count) in merged {
            let cost = item_cost_v3(package, &id, count)?;
            costs.push(if cost.ty == "LINKAGE_TKT_GACHA" {
                cost
            } else {
                ten_item_cost(package, tables, pool, now, &id, count)?
            });
        }
        let unit = if pool.price > 0 { pool.price } else { 600 };
        let value = costs.iter().fold(0i64, |value, cost| {
            value.saturating_add(ten_cost_value(cost, unit))
        });
        if value < unit.saturating_mul(10) {
            return Err(RuleError::bad_request("十连所付抽卡券不足 10 抽"));
        }
        return Ok(costs);
    }
    if ten && use_tkt == gacha_type::TEN_TICKET {
        if let Some(item_id) = tables.limited_ten_ticket(pool, now) {
            if !valid_consumables_v3(state, item_id, now)?.is_empty() {
                return Ok(vec![Cost::new(item_id, "LIMITED_TKT_GACHA_10", 1)]);
            }
        }
        return Ok(vec![Cost::new("TKT_GACHA_10", "TKT_GACHA_10", 1)]);
    }
    resolve_cost(
        package, tables, state, pool, now, use_tkt, item_id, item_list, ten,
    )
}

/// 原生 IsValid：count>0 且 ts<0 或 ts>now；ts=0/等于now均无效。
/// 按原生比较器的 ts 升序，同行以实例数值升序作本服务确定性 tie-break。
fn check_costs_v3(
    state: &mut PlayerState,
    costs: &[Cost],
    pool_id: &str,
    now: i64,
) -> Result<Vec<ConsumableDebitV3>, RuleError> {
    let mut plan = Vec::new();
    for cost in costs {
        if consumable_cost_v3(cost) {
            if cost.count <= 0 {
                return Err(RuleError::bad_request("抽卡道具数量必须为正"));
            }
            let instances = valid_consumables_v3(state, &cost.id, now)?;
            let mut remaining = cost.count;
            for (ts, _, key, count) in instances {
                if remaining == 0 {
                    break;
                }
                let count = count.min(remaining);
                plan.push(ConsumableDebitV3 {
                    item_id: cost.id.clone(),
                    inst_id: key,
                    ts,
                    count,
                });
                remaining -= count;
            }
            if remaining > 0 {
                return Err(RuleError::bad_request("资源不足，无法抽卡"));
            }
        } else {
            check_costs(state, std::slice::from_ref(cost), pool_id)?;
        }
    }
    Ok(plan)
}

fn deduct_costs_v3(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    costs: &[Cost],
    pool_id: &str,
    plan: &[ConsumableDebitV3],
) -> Result<(), RuleError> {
    for cost in costs {
        if consumable_cost_v3(cost) {
            for debit in plan.iter().filter(|debit| debit.item_id == cost.id) {
                let path = [
                    "consumable",
                    debit.item_id.as_str(),
                    debit.inst_id.as_str(),
                    "count",
                ];
                let count = state.get_i64(&path).unwrap_or(0);
                let ts = state.get_i64(&["consumable", &debit.item_id, &debit.inst_id, "ts"]);
                if count < debit.count || ts != Some(debit.ts) {
                    return Err(RuleError::internal("寻访券实例与已校验扣费计划不一致"));
                }
                state.set_i64(&path, count - debit.count)?;
            }
        } else {
            deduct_costs(state, package, now, std::slice::from_ref(cost), pool_id)?;
        }
    }
    Ok(())
}

fn validate_pool_window(state: &mut PlayerState, pool: &PoolInfo, now: i64) -> Result<(), RuleError> {
    if pool.rule_type == "BACKFLOW" && !crate::backflow::gacha_available(state, &pool.pool_id, now) {
        return Err(RuleError::bad_request("回归寻访未开放或已结束"));
    }
    if pool.rule_type != "NEWBEE" && (now < pool.open_time || now >= pool.end_time) {
        return Err(RuleError::bad_request("卡池未开放或已结束"));
    }
    Ok(())
}

fn validate_live_pool_detail(tables: &GachaTables, pool: &PoolInfo) -> Result<(), RuleError> {
    if tables.effective_detail(&pool.pool_id).is_none() {
        return Err(RuleError::bad_request("该卡池详情尚未配置，无法寻访"));
    }
    Ok(())
}

/// 实时抽取和确认自选共用开池条件；已经提交的抽取日志包含实际结果。
fn validate_draw(
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
    now: i64,
    is_replay: bool,
) -> Result<(), RuleError> {
    validate_pool_window(state, pool, now)?;
    // A later content package lacking draw candidates must not discard a completed transaction.
    if !is_replay {
        validate_live_pool_detail(tables, pool)?;
    }
    if matches!(
        pool.rule_type.as_str(),
        "SPECIAL" | "BACKFLOW" | "FESCLASSIC"
    ) && selected_up(tables, state, pool).is_none()
    {
        return Err(RuleError::bad_request("请先完成当前卡池的干员选择"));
    }
    Ok(())
}

/// v3 保留券种/卡池校验，但实例有效期必须由统一数值实例计划判断，不能再查旧空键。
fn accepted_unbound_ticket(rule_type: &str, ticket_type: &str, ten: bool) -> bool {
    match ticket_type {
        "TKT_GACHA" => true,
        "TKT_GACHA_10" => ten,
        "CLASSIC_TKT_GACHA" | "CLASSIC_TKT_GACHA_10" => {
            matches!(rule_type, "CLASSIC" | "CLASSIC_ATTAIN" | "CLASSIC_DOUBLE" | "FESCLASSIC")
                && (ten || ticket_type == "CLASSIC_TKT_GACHA")
        }
        _ => false,
    }
}

#[cfg(test)]
mod payment_compatibility_tests {
    use super::accepted_unbound_ticket;

    #[test]
    fn normal_tickets_can_also_pay_for_kernel_selection() {
        for pool in ["NORMAL", "CLASSIC", "FESCLASSIC"] {
            assert!(accepted_unbound_ticket(pool, "TKT_GACHA", false));
            assert!(accepted_unbound_ticket(pool, "TKT_GACHA", true));
            assert!(accepted_unbound_ticket(pool, "TKT_GACHA_10", true));
            assert!(!accepted_unbound_ticket(pool, "TKT_GACHA_10", false));
        }
        assert!(accepted_unbound_ticket("FESCLASSIC", "CLASSIC_TKT_GACHA", true));
        assert!(accepted_unbound_ticket("FESCLASSIC", "CLASSIC_TKT_GACHA_10", true));
        assert!(!accepted_unbound_ticket("FESCLASSIC", "CLASSIC_TKT_GACHA_10", false));
        assert!(!accepted_unbound_ticket("NORMAL", "CLASSIC_TKT_GACHA", true));
        assert!(!accepted_unbound_ticket("FESCLASSIC", "LIMITED_TKT_GACHA_10", true));
    }
}

fn validate_payment_v3(
    tables: &GachaTables,
    pool: &PoolInfo,
    now: i64,
    use_tkt: i64,
    costs: &[Cost],
    ten: bool,
) -> Result<(), RuleError> {
    for cost in costs {
        match cost.ty.as_str() {
            "DIAMOND_SHD" if ten || use_tkt == gacha_type::DIAMOND => {}
            // Ordinary tickets also work in kernel pools, including a mixed ten-pull.
            kind if accepted_unbound_ticket(&pool.rule_type, kind, ten) => {}
            "LIMITED_FREE_GACHA" if !ten && pool.rule_type == "LIMITED" => {
                let available = tables
                    .free
                    .get(&pool.pool_id)
                    .map(|entry| entry.count > 0 && now >= entry.open_time && now < entry.end_time)
                    .unwrap_or(false);
                if !available {
                    return Err(RuleError::bad_request("当前卡池没有可用免费寻访"));
                }
            }
            "LIMITED_TKT_GACHA_10" if ten => {
                if tables.limited_ten_ticket(pool, now) != Some(cost.id.as_str()) {
                    return Err(RuleError::bad_request("限定券与当前卡池或时间不匹配"));
                }
            }
            "LINKAGE_TKT_GACHA"
            | "LINKAGE_TKT_GACHA_10"
            | "EXCLUSIVE_TKT_GACHA"
            | "EXCLUSIVE_TKT_GACHA_10" => {
                let Some(ticket) = tables.bound_tickets.get(&cost.id) else {
                    return Err(RuleError::bad_request("定向寻访券缺少有效配置"));
                };
                if ticket.pool_id != pool.pool_id || now > ticket.end_time || (!ten && ticket.ten) {
                    return Err(RuleError::bad_request("寻访券与当前卡池、次数或时间不匹配"));
                }
            }
            _ => return Err(RuleError::bad_request("该物品或券种不可用于本次寻访")),
        }
    }
    Ok(())
}

fn limited_coin_expiry_v3(tables: &GachaTables, pool: &PoolInfo) -> Result<i64, RuleError> {
    tables
        .limited_coin_end
        .get(&(pool.pool_id.clone(), pool.lmtgsid.clone()))
        .copied()
        .filter(|end| *end > 0 && !pool.lmtgsid.is_empty())
        .ok_or_else(|| RuleError::internal("限定寻访契约币缺少精确商店到期配置"))
}

/// 仅 v3 的限定附加币：同币种同到期实例合并，否则扫描全消耗品并确定分配新 Int32 实例。
fn grant_extra_item_v3(
    state: &mut PlayerState,
    tables: &GachaTables,
    outcome: &mut CharGetOutcome,
    pool: &PoolInfo,
) -> Result<(), RuleError> {
    let end = limited_coin_expiry_v3(tables, pool)?;
    let item = pool.lmtgsid.as_str();
    let mut existing: Option<(i32, String)> = None;
    let mut seen = std::collections::BTreeSet::new();
    for key in state.object_keys(&["consumable", item]).unwrap_or_default() {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::internal("限定契约币实例键不是有效 Int32"))?;
        if !seen.insert(id) {
            return Err(RuleError::internal("限定契约币实例编号重复"));
        }
        if state.get_i64(&["consumable", item, &key, "ts"]) == Some(end)
            && existing
                .as_ref()
                .map(|(previous, _)| id < *previous)
                .unwrap_or(true)
        {
            existing = Some((id, key));
        }
    }
    let key = if let Some((_, key)) = existing {
        key
    } else {
        let mut maximum = match crate::ext::ext_get(state, &["gacha", "consumableCursorV3"]) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|id| *id >= 0 && *id <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("消耗品实例分配游标无效"))?,
        };
        for other_item in state.object_keys(&["consumable"]).unwrap_or_default() {
            for key in state
                .object_keys(&["consumable", &other_item])
                .unwrap_or_default()
            {
                let id = key
                    .parse::<i32>()
                    .map_err(|_| RuleError::internal("消耗品实例键不是有效 Int32"))?;
                maximum = maximum.max(i64::from(id));
            }
        }
        let id = maximum
            .checked_add(1)
            .filter(|id| *id <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
        ext_set_i64(state, &["gacha", "consumableCursorV3"], id)?;
        let key = id.to_string();
        state.set_i64(&["consumable", item, &key, "ts"], end)?;
        key
    };
    let count = state
        .get_i64(&["consumable", item, &key, "count"])
        .unwrap_or(0);
    let next = count
        .checked_add(1)
        .filter(|next| count >= 0 && *next <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("限定契约币实例数量溢出或无效"))?;
    state.set_i64(&["consumable", item, &key, "count"], next)?;
    crate::grant::merge_items(
        &mut outcome.items,
        vec![crate::item::GrantedItem {
            id: pool.lmtgsid.clone(),
            count: 1,
            ty: "LMTGS_COIN".to_string(),
        }],
    );
    Ok(())
}

/// 按冻结的保底来源和结果执行单次抽取。
fn pull_one_v3(
    state: &mut PlayerState,
    package: &Package,
    tables: &GachaTables,
    now: i64,
    pool_id: &str,
    rng: &mut Rng,
    recorded: Option<&str>,
    shared: &mut GachaPityRecord,
) -> Result<CharGetOutcome, RuleError> {
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    let force_six = advance_newbee(state, pool)?;
    if pool.rule_type == "LIMITED" {
        advance_limit_cnt(state, pool_id)?;
    }
    // per-pool 原账本保持自己的计数，v3 共享值仅覆盖本次稀有度判定。
    // 未知历史仍用原池计数；首次实际六星会在本批次内立即建立可靠共享基线。
    let mut pity = read_pity(state, pool_id);
    let ordinal = pity
        .cnt
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("寻访累计次数溢出"))?;
    let (rank, char_id) = match recorded {
        Some(char_id) => {
            let rank = char_rarity(package, char_id)
                .ok_or_else(|| RuleError::bad_request(format!("未知干员：{char_id}")))?;
            // 候选函数也负责保证账本的抽前初始化；回放不能绕过这个步骤。
            let _ = guarantee::candidates(state, package, tables, pool, rank)?;
            (rank, char_id.to_string())
        }
        None => {
            let detail = tables.effective_detail(pool_id)
                .ok_or_else(|| RuleError::internal(format!("卡池 {pool_id} 没有可用详情")))?;
            let linkage_target = linkage_force_target(package, tables, state, pool, ordinal);
            let rank = if force_six || linkage_target.is_some() {
                SIX_STAR
            } else {
                let mut rolling = pity;
                if let Some(count) = shared.non_hit_before {
                    rolling.non_hit = count;
                }
                roll_rank(rng, detail, &rolling)
            };
            let guaranteed = guarantee::candidates(state, package, tables, pool, rank)?;
            let char_id = if let Some(char_id) = linkage_target {
                char_id
            } else if let Some(candidates) = guaranteed {
                rng.pick(&candidates)
                    .cloned()
                    .ok_or_else(|| RuleError::internal("寻访保证候选为空"))?
            } else {
                choose_char(rng, tables, state, pool, rank, None)?
            };
            if char_rarity(package, &char_id) != Some(rank) {
                return Err(RuleError::internal("寻访保证候选的稀有度不匹配"));
            }
            (rank, char_id)
        }
    };
    pity.cnt = ordinal;
    pity.non_hit = if rank == SIX_STAR {
        0
    } else {
        pity.non_hit
            .checked_add(1)
            .ok_or_else(|| RuleError::internal("寻访连续次数溢出"))?
    };
    if pity.avail && rank >= FIVE_STAR {
        pity.avail = false;
    }
    write_pity(state, pool_id, &pity)?;
    // ATTAIN 的持有判断必须看发放前状态；recorded 回放也推进相同保证账本。
    guarantee::finish(state, package, tables, pool, &char_id, now)?;
    finish_linkage_v3(package, tables, state, pool, ordinal, &char_id)?;
    let classic = matches!(
        pool.rule_type.as_str(),
        "CLASSIC" | "CLASSIC_ATTAIN" | "CLASSIC_DOUBLE" | "FESCLASSIC"
    );
    let from = if classic {
        "CLASSIC"
    } else {
        pool.rule_type.as_str()
    };
    let mut outcome = grant_char(state, package, now, &char_id, from)?;
    if pool.rule_type == "LIMITED" {
        grant_extra_item_v3(state, tables, &mut outcome, pool)?;
    }
    advance_pity_v3(shared, rank, now)?;
    Ok(outcome)
}

/// v3 单抽：共享六星保底与来源元数据。调用方负责在隔离状态成功后写 WAL 并提交。
pub fn advanced_gacha_v3(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    use_tkt: i64,
    item_id: Option<&str>,
    recorded: Option<&[String]>,
    pity_record: Option<&GachaPityRecord>,
    seed: u64,
) -> Result<GachaV3Outcome, RuleError> {
    gacha_v3(
        state,
        package,
        tables,
        now,
        pool_id,
        use_tkt,
        item_id,
        &[],
        false,
        recorded,
        pity_record,
        seed,
    )
}

pub fn ten_advanced_gacha_v3(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    use_tkt: i64,
    item_list: &[(String, i64)],
    recorded: Option<&[String]>,
    pity_record: Option<&GachaPityRecord>,
    seed: u64,
) -> Result<GachaV3Outcome, RuleError> {
    gacha_v3(
        state,
        package,
        tables,
        now,
        pool_id,
        use_tkt,
        None,
        item_list,
        true,
        recorded,
        pity_record,
        seed,
    )
}

fn gacha_v3(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    use_tkt: i64,
    item_id: Option<&str>,
    item_list: &[(String, i64)],
    ten: bool,
    recorded: Option<&[String]>,
    pity_record: Option<&GachaPityRecord>,
    seed: u64,
) -> Result<GachaV3Outcome, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    let count = if ten { 10 } else { 1 };
    if let Some(ids) = recorded {
        if ids.len() != count {
            return Err(RuleError::internal("回放数据与抽卡次数不匹配"));
        }
    }
    let before = prepare_pity_v3(state, tables, pool_id, now, recorded.is_some(), pity_record)?;
    assert_newbee_quota(state, pool, count as i64)?;
    validate_draw(tables, state, pool, now, recorded.is_some())?;
    refresh_limit_free(state, tables, pool_id, now)?;
    let costs = resolve_cost_v3(
        package, tables, state, pool, now, use_tkt, item_id, item_list, ten,
    )?;
    validate_payment_v3(tables, pool, now, use_tkt, &costs, ten)?;
    let plan = check_costs_v3(state, &costs, pool_id, now)?;
    deduct_costs_v3(state, package, now, &costs, pool_id, &plan)?;
    // 先固定抽前来源，确保 candidates 的初始化读取在实时执行与回放时一致。
    store_pity_record(state, &before)?;
    let mut cursor = before.clone();
    let mut rng = Rng::from_seed(seed);
    let mut chars = Vec::with_capacity(count);
    for index in 0..count {
        chars.push(pull_one_v3(
            state,
            package,
            tables,
            now,
            pool_id,
            &mut rng,
            recorded.map(|ids| ids[index].as_str()),
            &mut cursor,
        )?);
    }
    store_pity_record(state, &cursor)?;
    Ok(GachaV3Outcome {
        chars,
        pity: before,
    })
}

/// getPoolDetail 的井参数兜底：联动/ATTAIN 池的外部详情缺少官方规则文案时，
/// 按内容包参数补一条 TEXT/ATTAIN_CHAR，保证客户端能看到井规则（现网数据已自带，
/// 此处只兜底数据缺口，不覆盖官方文案）。
fn ensure_pool_rule_detail(pool: &PoolInfo, detail: &mut Value) {
    let is_linkage = pool.rule_type == "LINKAGE";
    let is_attain = matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN");
    if !is_linkage && !is_attain {
        return;
    }
    let Some(object) = detail.as_object_mut() else {
        return;
    };
    let list = object
        .entry("gachaObjList".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else {
        return;
    };
    if is_linkage {
        let threshold = if pool.loop_target_6_count > 0 {
            pool.loop_target_6_count
        } else {
            pool.guarantee_target_6_count
        };
        if threshold <= 0 {
            return;
        }
        let has_rule = list.iter().any(|entry| {
            entry.get("gachaObject").and_then(Value::as_str) == Some("TEXT")
                && entry
                    .get("param")
                    .and_then(Value::as_str)
                    .map(|text| text.contains("寻访"))
                    .unwrap_or(false)
        });
        if has_rule {
            return;
        }
        let text = if pool.loop_target_6_count > 0 {
            format!("每累计{threshold}次寻访必定能获得当期联动6星干员，每次获得后重新累计次数。")
        } else {
            format!("前{threshold}次寻访必定能够获得当期联动6星干员，仅限一次。")
        };
        list.push(json!({
            "gachaObject": "TEXT",
            "type": 5,
            "imageType": 0,
            "param": text,
        }));
        return;
    }
    let has_attain = list
        .iter()
        .any(|entry| entry.get("gachaObject").and_then(Value::as_str) == Some("ATTAIN_CHAR"));
    if !has_attain {
        list.push(json!({
            "gachaObject": "ATTAIN_CHAR",
            "type": 0,
            "imageType": 0,
            "param": "首次获得的6★干员必为以下干员之一（仅限一次）",
        }));
    }
}

/// Core Selection's native reader uses indexed view groups, not just per-rarity rosters.
fn ensure_kernel_selection_display(detail: &mut Value, ranks: &[SelectionRank]) {
    let Some(detail) = detail.as_object_mut() else { return };
    if detail.get("gachaObjList").and_then(Value::as_array).is_some_and(|rows| !rows.is_empty()) {
        return; // Published detail is authoritative.
    }
    let selection = |rank| ranks.iter().find(|row| row.rank == rank).map(|row| row.count);
    let (Some(six), Some(five)) = (selection(SIX_STAR), selection(FIVE_STAR)) else { return };
    let text = |ty, content: &str| json!({"gachaObject":"TEXT","type":ty,"imageType":0,"param":content});
    let render = |kind, param| json!({"gachaObject":kind,"type":0,"imageType":0,"param":param});
    let mut objects = vec![
        text(0, "中坚甄选卡池介绍"),
        text(5, &format!("本期可选择并锁定 {six} 名六星干员及 {five} 名五星干员作为出率提升干员。")),
        text(1, "本期可选干员列表"),
        render("FES_CLASSIC_CHAR", Value::Null),
    ];
    let chosen_index = objects.len();
    objects.extend([
        text(0, "卡池干员列表"),
        render("RATE_UP_6", json!("中坚寻访")),
        text(2, "出现概率上升"),
        render("FES_CLASSIC_UP_CHAR", Value::Null),
        text(1, "全部可能出现的干员"),
        render("AVAIL_CHAR", Value::Null),
        text(5, "本池的六星保底计数与中坚寻访共享。"),
    ]);
    detail.insert("gachaObjGroups".into(), json!([
        {"groupType":1,"startIndex":0,"endIndex":chosen_index},
        {"groupType":2,"startIndex":chosen_index,"endIndex":objects.len()}
    ]));
    detail.insert("gachaObjList".into(), json!(objects));
}

/// 卡池详情（/gacha/getPoolDetail）：补 gachaObjGroups、合并玩家自选 UP。
pub fn pool_detail(
    tables: Option<&GachaTables>,
    state: &mut PlayerState,
    pool_id: &str,
) -> Result<Value, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let pool = tables
        .pool(pool_id)
        .cloned()
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    let detail = tables
        .effective_detail(pool_id)
        .ok_or_else(|| RuleError::internal(format!("卡池 {pool_id} 没有可用详情")))?;
    let mut out = detail.clone();
    ensure_pool_rule_detail(&pool, &mut out);
    if pool.rule_type == "FESCLASSIC" {
        if let Some(ranks) = tables.selections.get(pool_id) {
            ensure_kernel_selection_display(&mut out, ranks);
        }
    }
    let object = out
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("卡池详情格式异常"))?;
    if pool.rule_type == "BACKFLOW" {
        if let Some(rows) = object.get_mut("availCharInfo")
            .and_then(|info| info.get_mut("perAvailList"))
            .and_then(Value::as_array_mut)
        {
            let up = selected_up(tables, state, &pool);
            let six = up.as_ref().map(|up| up_for_rank(up, SIX_STAR)).unwrap_or_else(|| {
                tables.selections.get(pool_id).into_iter().flatten()
                    .find(|entry| entry.rank == SIX_STAR).map(|entry| entry.candidates.clone()).unwrap_or_default()
            });
            for row in rows.iter_mut().filter(|row| row["rarityRank"].as_i64() == Some(SIX_STAR)) {
                row["charIdList"] = json!(six);
            }
        }
    }
    if !object.contains_key("gachaObjGroups") {
        object.insert("gachaObjGroups".to_string(), Value::Null);
    }
    // 只合并有官方候选依据且完整合法的已确认选择，人数与概率使用同一份出货配置。
    let up = selected_up(tables, state, &pool);
    if let Some(up) = up {
        let mut per = object
            .get("upCharInfo")
            .and_then(|info| info.get("perCharList"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ranks: Vec<i64> = match &up {
            Value::Object(map) => map
                .keys()
                .filter_map(|key| key.parse::<i64>().ok())
                .collect(),
            _ => up_for_rank(&up, SIX_STAR)
                .first()
                .and_then(|id| char_rarity_in_detail(detail, id))
                .into_iter()
                .collect(),
        };
        for rank in ranks {
            let list = up_for_rank(&up, rank);
            if list.is_empty() {
                continue;
            }
            let Some(selection) = tables
                .selections
                .get(pool_id)
                .and_then(|entries| entries.iter().find(|entry| entry.rank == rank))
            else {
                continue;
            };
            if let Some(entry) = per
                .iter_mut()
                .find(|entry| entry.get("rarityRank").and_then(Value::as_i64) == Some(rank))
            {
                entry["charIdList"] = json!(list);
                entry["count"] = json!(selection.count);
                entry["percent"] = json!(selection.percent / selection.count as f64);
            } else {
                per.push(json!({
                    "rarityRank": rank,
                    "charIdList": list,
                    "percent": selection.percent / selection.count as f64,
                    "count": selection.count,
                }));
            }
        }
        let info = object
            .entry("upCharInfo".to_string())
            .or_insert_with(|| json!({}));
        info["perCharList"] = Value::Array(per);
    }
    Ok(out)
}

/// 详情里按干员 id 反查稀有度（自选 UP 的单字符串形态用）。
fn char_rarity_in_detail(detail: &Value, char_id: &str) -> Option<i64> {
    detail
        .get("availCharInfo")?
        .get("perAvailList")?
        .as_array()?
        .iter()
        .find(|entry| {
            entry
                .get("charIdList")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().any(|id| id.as_str() == Some(char_id)))
                .unwrap_or(false)
        })
        .and_then(|entry| entry.get("rarityRank").and_then(Value::as_i64))
}

/// 选择卡池 UP：只有当前可用的池才能确认，业务拒绝保留 result=1。
pub fn choose_pool_up(
    tables: Option<&GachaTables>,
    package: &Package,
    state: &mut PlayerState,
    pool_id: &str,
    choose_char: &Value,
    now: i64,
) -> Result<bool, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let Some(pool) = tables.pool(pool_id) else {
        return Ok(false);
    };
    if validate_pool_window(state, pool, now).is_err()
        || validate_live_pool_detail(tables, pool).is_err()
    {
        return Ok(false);
    }
    apply_pool_up(tables, package, state, pool, choose_char)
}

/// 已接受的选择不能因后来内容包缺少详情被跳过。
pub fn replay_pool_up(
    tables: Option<&GachaTables>,
    package: &Package,
    state: &mut PlayerState,
    pool_id: &str,
    choose_char: &Value,
    now: i64,
) -> Result<bool, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let Some(pool) = tables.pool(pool_id) else {
        return Ok(false);
    };
    if pool.rule_type == "BACKFLOW" && !crate::backflow::gacha_available(state, pool_id, now) {
        return Ok(false);
    }
    apply_pool_up(tables, package, state, pool, choose_char)
}

fn apply_pool_up(
    tables: &GachaTables,
    package: &Package,
    state: &mut PlayerState,
    pool: &PoolInfo,
    choose_char: &Value,
) -> Result<bool, RuleError> {
    let pool_id = pool.pool_id.as_str();
    let Some(ranks) = tables.selections.get(pool_id) else {
        return Ok(false);
    };
    if !selection_matches(ranks, choose_char) || selected_up(tables, state, pool).is_some() {
        return Ok(false);
    }
    if up_all_chars(choose_char)
        .iter()
        .any(|id| !char_exists(package, id))
    {
        return Ok(false);
    }
    let container = rule_container(&pool.rule_type);
    state.set_value(
        &["gacha", container, pool_id, "upChar"],
        choose_char.clone(),
    )?;
    Ok(true)
}

/// 限定赠送与普通抽取分开：只发干员，不产出契约币，也不触碰保底。
pub fn claim_free_char_v4(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
) -> Result<Option<CharGetOutcome>, RuleError> {
    let tables = tables.ok_or_else(|| RuleError::internal("寻访静态表未加载"))?;
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    if pool.rule_type != "LIMITED" || !pool.has_free_char || pool.free_count <= 0 {
        return Ok(None);
    }
    // 卡池结束时赠送计数失效；交换所的额外开放时间不延长此入口。
    if now < pool.open_time || now > pool.end_time {
        return Ok(None);
    }
    if pool.limited_char_id.is_empty() || !char_exists(package, &pool.limited_char_id) {
        return Err(RuleError::internal("限定赠送干员配置缺失或无效"));
    }
    let count = state
        .get_i64(&["gacha", "limit", pool_id, "poolCnt"])
        .unwrap_or(0);
    let recruited = state
        .get(&["gacha", "limit", pool_id, "recruitedFreeChar"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if count < pool.free_count || recruited {
        return Ok(None);
    }
    state.set_value(
        &["gacha", "limit", pool_id, "recruitedFreeChar"],
        json!(true),
    )?;
    grant_char(state, package, now, &pool.limited_char_id, "LIMITED").map(Some)
}

/// 卡池规则类型（net 层判断是否走 free char 等）。
pub fn pool_rule_type(tables: Option<&GachaTables>, pool_id: &str) -> Option<String> {
    tables
        .and_then(|tables| tables.pool(pool_id))
        .map(|pool| pool.rule_type.clone())
}

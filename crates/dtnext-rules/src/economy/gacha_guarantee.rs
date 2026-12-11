//! v3 寻访的「已抽到某星级之后」的目标保障。
//!
//! 本模块不抽稀有度、不生成随机数，不读取时钟；不得用于旧版本 WAL。
//! SINGLE 的连续未中 UP、ATTAIN 首六星与联动五星互补均不提高六/五星总概率。
//! 官方字段只投影已证的客户端结构；无法证实 next5 极性的一次性五星账本保存在 dnExt。

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    avail_chars, char_rarity, gacha_pity_scope, static_up_list, GachaTables, PoolInfo, FIVE_STAR,
    SIX_STAR,
};
use crate::ext::{ext_get, ext_set};
use crate::RuleError;

const LEDGER_ROOT: &str = "guaranteesV3";
const LOCAL_SOURCE: &str = "local_v3";

/// 这里的字段是本地 v3 账本，不是官方 PlayerGacha 的新增字段。
/// history=unknown 时不能把缺失计数解释成零、补发无法证明未用的一次性保障。
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Ledger {
    version: u8,
    source: String,
    rule_type: String,
    history: String,
    pulls: i64,
    single_misses: i64,
    single_used: bool,
    attain_sixes: i64,
    first_up_five: Option<String>,
    complement_used: bool,
    updated_at: Option<i64>,
}

impl Ledger {
    fn known(&self) -> bool {
        self.history != "unknown"
    }

    fn validate(&self, pool: &PoolInfo) -> Result<(), RuleError> {
        if self.version != 3
            || self.source != LOCAL_SOURCE
            || self.rule_type != pool.rule_type
            || !matches!(
                self.history.as_str(),
                "unknown"
                    | "explicit_zero"
                    | "fresh_origin"
                    | "fresh_scope"
                    | "official_single"
                    | "official_attain"
                    | "observed_six"
            )
            || self.pulls < 0
            || self.single_misses < 0
            || self.attain_sixes < 0
            || self.updated_at.is_some_and(|time| time < 0)
        {
            return Err(RuleError::internal("v3 寻访目标保障账本无效"));
        }
        Ok(())
    }
}

fn read_bool(state: &mut PlayerState, path: &[&str]) -> Option<bool> {
    state.get(path).and_then(|value| value.as_bool())
}

fn store(state: &mut PlayerState, pool: &PoolInfo, ledger: &Ledger) -> Result<(), RuleError> {
    let value = serde_json::to_value(ledger)
        .map_err(|error| RuleError::internal(format!("目标保障账本编码失败：{error}")))?;
    ext_set(state, &["gacha", LEDGER_ROOT, &pool.pool_id], value)?;
    Ok(())
}

fn existing(state: &mut PlayerState, pool: &PoolInfo) -> Result<Option<Ledger>, RuleError> {
    let Some(value) = ext_get(state, &["gacha", LEDGER_ROOT, &pool.pool_id]) else {
        return Ok(None);
    };
    let ledger: Ledger = serde_json::from_value(value)
        .map_err(|error| RuleError::internal(format!("目标保障账本解码失败：{error}")))?;
    ledger.validate(pool)?;
    Ok(Some(ledger))
}

/// 必须在本次 write_pity 之前调用，避免把刚写出的 cnt=1 误当作旧档计数。
fn initialize(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool: &PoolInfo,
) -> Result<Ledger, RuleError> {
    if let Some(ledger) = existing(state, pool)? {
        return Ok(ledger);
    }
    let count = state.get_i64(&["gacha", "normal", &pool.pool_id, "cnt"]);
    let fresh_origin =
        ext_get(state, &["gacha", "freshOriginV3"]).and_then(|value| value.as_i64()) == Some(1);
    let scope = gacha_pity_scope(tables, &pool.pool_id)?;
    let fresh_scope = ext_get(state, &["gacha", "pityV3", &scope, "source"])
        .and_then(|value| value.as_str().map(str::to_string))
        .as_deref()
        == Some("fresh")
        && ext_get(state, &["gacha", "pityV3", &scope, "nonHit"]).and_then(|value| value.as_i64())
            == Some(0);
    // 非零官方计数优先：即使共享组六星来源 fresh，也不能抹去这个池已有的历史。
    let history = if count == Some(0) {
        "explicit_zero"
    } else if count.is_none() && fresh_origin {
        "fresh_origin"
    } else if count.is_none() && fresh_scope {
        "fresh_scope"
    } else {
        "unknown"
    };
    let mut ledger = Ledger {
        version: 3,
        source: LOCAL_SOURCE.to_string(),
        rule_type: pool.rule_type.clone(),
        history: history.to_string(),
        pulls: count.unwrap_or(0).max(0),
        single_misses: 0,
        single_used: false,
        attain_sixes: 0,
        first_up_five: None,
        complement_used: false,
        updated_at: None,
    };
    if pool.rule_type == "SINGLE" {
        let misses = state.get_i64(&["gacha", "single", &pool.pool_id, "singleEnsureCnt"]);
        let used = read_bool(
            state,
            &["gacha", "single", &pool.pool_id, "singleEnsureUse"],
        );
        if let (Some(misses), Some(used)) = (misses, used) {
            if misses < 0 {
                return Err(RuleError::internal("定向选调连续计数无效"));
            }
            ledger.history = "official_single".to_string();
            ledger.single_misses = misses;
            ledger.single_used = used;
        }
    } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
        if let Some(sixes) = state.get_i64(&["gacha", "attain", &pool.pool_id, "attain6Count"]) {
            if sixes < 0 {
                return Err(RuleError::internal("首六星保障计数无效"));
            }
            ledger.history = "official_attain".to_string();
            ledger.attain_sixes = sixes;
        }
    }
    ledger.validate(pool)?;
    store(state, pool, &ledger)?;
    Ok(ledger)
}

fn plain_text(value: &Value, out: &mut String) {
    match value {
        Value::Array(items) => items.iter().for_each(|value| plain_text(value, out)),
        Value::Object(item) if item.get("gachaObject").and_then(Value::as_str) == Some("TEXT") => {
            if let Some(text) = item.get("param").and_then(Value::as_str) {
                let mut in_tag = false;
                for ch in text.chars() {
                    match ch {
                        '<' => in_tag = true,
                        '>' => in_tag = false,
                        _ if !in_tag && !ch.is_whitespace() => out.push(ch),
                        _ => {}
                    }
                }
                out.push('\n');
            }
        }
        _ => {}
    }
}

fn rule_text(tables: &GachaTables, pool: &PoolInfo) -> Result<String, RuleError> {
    let detail = tables
        .effective_detail(&pool.pool_id)
        .ok_or_else(|| RuleError::internal("卡池缺少本池保障详情，不能使用通用池回退"))?;
    let mut text = String::new();
    if let Some(list) = detail.get("gachaObjList") {
        plain_text(list, &mut text);
    }
    Ok(text)
}

pub(super) fn number_between(text: &str, prefix: &str, suffix: &str) -> Option<i64> {
    text.match_indices(prefix).find_map(|(offset, _)| {
        let rest = &text[offset + prefix.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() || !rest[digits.len()..].starts_with(suffix) {
            return None;
        }
        digits.parse::<i64>().ok().filter(|number| *number > 0)
    })
}

fn single_threshold(tables: &GachaTables, pool: &PoolInfo) -> Result<i64, RuleError> {
    if let Some(rule) = tables.generated_single_rules.get(&pool.pool_id) {
        return Ok(rule.threshold);
    }
    let text = rule_text(tables, pool)?;
    if !text.contains("下一次招募到的六星干员") || !text.contains("仅生效一次") {
        return Err(RuleError::internal("卡池缺少可核验的定向选调条款"));
    }
    number_between(&text, "连续", "次没有获得本期出率上升的六星干员")
        .ok_or_else(|| RuleError::internal("卡池缺少可核验的定向选调门槛"))
}

fn valid_ids(package: &Package, ids: Vec<String>, rank: i64) -> Vec<String> {
    ids.into_iter()
        .filter(|id| char_rarity(package, id) == Some(rank))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn up_ids(package: &Package, tables: &GachaTables, pool: &PoolInfo, rank: i64) -> Vec<String> {
    if rank == SIX_STAR {
        if let Some(rule) = tables.generated_single_rules.get(&pool.pool_id) {
            return valid_ids(package, vec![rule.target.clone()], rank);
        }
    }
    valid_ids(package, static_up_list(tables, &pool.pool_id, rank), rank)
}

fn nonempty(ids: Vec<String>) -> Result<Option<Vec<String>>, RuleError> {
    if ids.is_empty() {
        return Err(RuleError::internal("卡池保障目标为空或稀有度不符"));
    }
    Ok(Some(ids))
}

fn skip_generated_single(tables: &GachaTables, pool: &PoolInfo, pity_scope: &str) -> bool {
    pool.rule_type == "SINGLE" && tables.generated_details.contains_key(&pool.pool_id)
        && (!tables.verified_generated_single(&pool.pool_id) || pity_scope != "standard")
}

/// 只约束调用方已决定的 rank。live 与 recorded 都应先调用，以同样的抽前状态初始化账本。
pub(super) fn candidates(
    state: &mut PlayerState,
    package: &Package,
    tables: &GachaTables,
    pool: &PoolInfo,
    rank: i64,
    pity_scope: &str,
) -> Result<Option<Vec<String>>, RuleError> {
    if !matches!(
        pool.rule_type.as_str(),
        "SINGLE" | "ATTAIN" | "CLASSIC_ATTAIN" | "LINKAGE"
    ) {
        return Ok(None);
    }
    // Keep the old generated SINGLE semantics for unknown banners and old
    // isolated WAL scope, even if the current package now has verified rules.
    if skip_generated_single(tables, pool, pity_scope) {
        return Ok(None);
    }
    // 先验证 SINGLE 规则文本，不把详情污染或缺失解释成“本池没有保障”。
    let threshold = if pool.rule_type == "SINGLE" {
        Some(single_threshold(tables, pool)?)
    } else {
        None
    };
    let ledger = initialize(state, tables, pool)?;
    if pool.rule_type == "SINGLE" {
        if rank == SIX_STAR
            && ledger.known()
            && !ledger.single_used
            && ledger.single_misses >= threshold.unwrap_or(i64::MAX)
        {
            return nonempty(up_ids(package, tables, pool, SIX_STAR));
        }
    } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
        if pool.attain_rare_6_num != 1 {
            return Err(RuleError::internal("首六星保障次数配置尚未核验"));
        }
        if rank == SIX_STAR && ledger.known() && ledger.attain_sixes < pool.attain_rare_6_num {
            let detail = tables
                .effective_detail(&pool.pool_id)
                .ok_or_else(|| RuleError::internal("首六星保障缺少本池候选"))?;
            let all = valid_ids(package, avail_chars(detail, SIX_STAR), SIX_STAR);
            let mut owned: BTreeSet<String> = state
                .get(&["dexNav", "character"])
                .and_then(|value| value.as_object().cloned())
                .map(|characters| {
                    characters
                        .into_iter()
                        .filter_map(|(id, value)| {
                            let obtained = value.get("count").and_then(Value::as_i64).unwrap_or(0)
                                > 0
                                || value.get("charInstId").and_then(Value::as_i64).unwrap_or(0) > 0;
                            obtained.then_some(id)
                        })
                        .collect()
                })
                .unwrap_or_default();
            // 图鉴记录表示“曾获得过”；在队实例也能证明已持有，避免不完整导入档误算未持有。
            if let Some(Value::Object(characters)) = state.get(&["troop", "chars"]) {
                owned.extend(characters.values().filter_map(|character| {
                    character
                        .get("charId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                }));
            }
            let missing: Vec<String> = all
                .iter()
                .filter(|id| !owned.contains(*id))
                .cloned()
                .collect();
            return nonempty(if missing.is_empty() { all } else { missing });
        }
    } else if rank == FIVE_STAR && ledger.known() {
        let text = rule_text(tables, pool)?;
        let up = up_ids(package, tables, pool, FIVE_STAR);
        let complement = text.contains("首次获得任意一名当期概率上升的5星干员后")
            && text.contains("下一次获得5星干员时必定是另一名");
        if complement && !ledger.complement_used {
            if let Some(first) = &ledger.first_up_five {
                return nonempty(up.into_iter().filter(|id| id != first).collect());
            }
        }
        let first_threshold = number_between(&text, "前", "次寻访没有获得本期出率上升的5星干员");
        if ledger.first_up_five.is_none()
            && first_threshold.is_some_and(|threshold| ledger.pulls >= threshold)
        {
            return nonempty(up);
        }
    }
    Ok(None)
}

/// 抽后、grant_char 前调用；recorded 也走此函数。官方投影与隐藏账本同属调用方事务。
pub(super) fn finish(
    state: &mut PlayerState,
    package: &Package,
    tables: &GachaTables,
    pool: &PoolInfo,
    char_id: &str,
    now: i64,
    pity_scope: &str,
) -> Result<(), RuleError> {
    if !matches!(
        pool.rule_type.as_str(),
        "SINGLE" | "ATTAIN" | "CLASSIC_ATTAIN" | "LINKAGE"
    ) {
        return Ok(());
    }
    if skip_generated_single(tables, pool, pity_scope) {
        return Ok(());
    }
    if now < 0 {
        return Err(RuleError::internal("寻访目标保障业务时间无效"));
    }
    let rank = char_rarity(package, char_id)
        .ok_or_else(|| RuleError::internal("寻访目标保障收到未知干员"))?;
    let mut ledger =
        existing(state, pool)?.ok_or_else(|| RuleError::internal("寻访目标保障缺少抽前初始化"))?;
    ledger.pulls = ledger
        .pulls
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("寻访目标保障次数溢出"))?;
    ledger.updated_at = Some(now);
    if pool.rule_type == "SINGLE" && ledger.known() {
        let threshold = single_threshold(tables, pool)?;
        let up = up_ids(package, tables, pool, SIX_STAR);
        if up.is_empty() {
            return Err(RuleError::internal("定向选调缺少目标六星"));
        }
        if !ledger.single_used {
            if rank == SIX_STAR && up.iter().any(|id| id == char_id) {
                // 提前自然获得 UP 只重置连续未中计数；达门槛后才消费一次保障。
                ledger.single_used = ledger.single_misses >= threshold;
                ledger.single_misses = 0;
            } else {
                ledger.single_misses = ledger
                    .single_misses
                    .checked_add(1)
                    .ok_or_else(|| RuleError::internal("定向选调连续次数溢出"))?;
            }
        }
        state.set_i64(
            &["gacha", "single", &pool.pool_id, "singleEnsureCnt"],
            ledger.single_misses,
        )?;
        state.set_value(
            &["gacha", "single", &pool.pool_id, "singleEnsureUse"],
            json!(ledger.single_used),
        )?;
        // 初始就下发目标头像，不能等保障实际触发后才填。
        let current = state.get_str(&["gacha", "single", &pool.pool_id, "singleEnsureChar"]);
        if !current.as_ref().is_some_and(|id| up.contains(id)) {
            state.set_value(
                &["gacha", "single", &pool.pool_id, "singleEnsureChar"],
                json!(up[0]),
            )?;
        }
    } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") && rank == SIX_STAR {
        if ledger.known() {
            if ledger.attain_sixes < pool.attain_rare_6_num {
                ledger.attain_sixes += 1;
            }
        } else {
            // 历史未知不能补发首六星；观测本次六星后，至少已获得一次这一事实可证。
            ledger.history = "observed_six".to_string();
            ledger.attain_sixes = pool.attain_rare_6_num;
        }
        state.set_i64(
            &["gacha", "attain", &pool.pool_id, "attain6Count"],
            ledger.attain_sixes,
        )?;
    } else if pool.rule_type == "LINKAGE" && rank == FIVE_STAR {
        let up = up_ids(package, tables, pool, FIVE_STAR);
        if up.iter().any(|id| id == char_id) {
            if ledger.first_up_five.is_none() {
                ledger.first_up_five = Some(char_id.to_string());
            } else if !ledger.complement_used {
                ledger.complement_used = true;
            }
        }
    }
    store(state, pool, &ledger)
}

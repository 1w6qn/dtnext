// 目标保障仅改变已抽中星级内的候选，不提高该星级概率。next5 含义未确认，一次性五星记录仅存于 dnExt。

use super::super::{
    FIVE_STAR, GachaTables, PoolInfo, SIX_STAR, avail_chars, char_rarity, live_gacha_pity_scope,
    static_up_list,
};
use dtnext_rules_core::ext::{ext_get, ext_get_i64, ext_get_str, ext_set};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const LEDGER_ROOT: &str = "guaranteesV3";
const LOCAL_SOURCE: &str = "local_v3";

// 历史未知时不能把缺失计数当作零，否则会重复发放一次性保障。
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

    fn validate(&self, pool: &PoolInfo) -> RuleResult {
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

fn existing(state: &mut PlayerState, pool: &PoolInfo) -> RuleResult<Option<Ledger>> {
    let value = some_or!(
        ext_get(state, &["gacha", LEDGER_ROOT, &pool.pool_id]),
        return Ok(None)
    );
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
) -> RuleResult<Ledger> {
    if let Some(ledger) = existing(state, pool)? {
        return Ok(ledger);
    }
    let count = state.get_i64(&["gacha", "normal", &pool.pool_id, "cnt"]);
    let fresh_origin = ext_get_i64(state, &["gacha", "freshOriginV3"]) == Some(1);
    let scope = live_gacha_pity_scope(tables, state, &pool.pool_id)?;
    let fresh_scope = ext_get_str(state, &["gacha", "pityV3", &scope, "source"]).as_deref()
        == Some("fresh")
        && ext_get_i64(state, &["gacha", "pityV3", &scope, "nonHit"]) == Some(0);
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
        let row = state.object_row(&["gacha", "single", &pool.pool_id]);
        let misses = row.and_then(|row| row.get_i64("singleEnsureCnt"));
        let used = row.and_then(|row| row.get_bool("singleEnsureUse"));
        if let (Some(misses), Some(used)) = (misses, used) {
            RuleError::internal_if(misses < 0, "定向选调连续计数无效")?;
            ledger.history = "official_single".to_string();
            ledger.single_misses = misses;
            ledger.single_used = used;
        }
    } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
        if let Some(sixes) = state.get_i64(&["gacha", "attain", &pool.pool_id, "attain6Count"])
        {
            RuleError::internal_if(sixes < 0, "首六星保障计数无效")?;
            ledger.history = "official_attain".to_string();
            ledger.attain_sixes = sixes;
        }
    }
    ledger.validate(pool)?;
    Ok(ledger)
}

pub(in super::super) fn plain_text(value: &Value, out: &mut String) {
    match value {
        Value::Array(items) => items.iter().for_each(|value| plain_text(value, out)),
        Value::Object(item) if item.field_str("gachaObject") == Some("TEXT") => {
            if let Some(text) = item.field_str("param") {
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

fn rule_text(tables: &GachaTables, pool: &PoolInfo) -> RuleResult<String> {
    let detail = tables
        .detail(&pool.pool_id)
        .or_internal("卡池缺少本期保障详情")?;
    let mut text = String::new();
    if let Some(list) = detail.get("gachaObjList") {
        plain_text(list, &mut text);
    }
    Ok(text)
}

pub(in super::super) fn number_between(text: &str, prefix: &str, suffix: &str) -> Option<i64> {
    text.match_indices(prefix).find_map(|(offset, _)| {
        let rest = &text[offset + prefix.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() || !rest[digits.len()..].starts_with(suffix) {
            return None;
        }
        digits.parse::<i64>().ok().filter(|number| *number > 0)
    })
}

fn single_threshold(tables: &GachaTables, pool: &PoolInfo) -> RuleResult<i64> {
    if matches!(tables.published_kind(&pool.pool_id), Some(crate::published::Kind::Single)) {
        return Ok(150);
    }
    let text = rule_text(tables, pool)?;
    RuleError::internal_if(
        !text.contains("下一次招募到的六星干员") || !text.contains("仅生效一次"),
        "卡池缺少可核验的定向选调条款",
    )?;
    number_between(&text, "连续", "次没有获得本期出率上升的六星干员")
        .or_internal("卡池缺少可核验的定向选调门槛")
}

fn valid_ids(package: &Package, ids: Vec<String>, rank: i64) -> Vec<String> {
    ids.into_iter()
        .filter(|id| char_rarity(package, id) == Some(rank))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn up_ids(package: &Package, tables: &GachaTables, pool: &PoolInfo, rank: i64) -> Vec<String> {
    valid_ids(package, static_up_list(tables, &pool.pool_id, rank), rank)
}

fn nonempty(ids: Vec<String>) -> RuleResult<Option<Vec<String>>> {
    RuleError::internal_if(ids.is_empty(), "卡池保障目标为空或稀有度不符")?;
    Ok(Some(ids))
}

enum TargetRule {
    Single { threshold: i64, up: Vec<String> },
    Attain,
    Linkage { up: Vec<String> },
}

pub(in super::super) struct TargetGuarantee {
    rule: TargetRule,
    ledger: Ledger,
}

impl TargetGuarantee {
    pub(in super::super) fn prepare(
        state: &mut PlayerState,
        package: &Package,
        tables: &GachaTables,
        pool: &PoolInfo,
    ) -> RuleResult<Option<Self>> {
        let rule = match pool.rule_type.as_str() {
            "SINGLE" => TargetRule::Single {
                threshold: single_threshold(tables, pool)?,
                up: up_ids(package, tables, pool, SIX_STAR),
            },
            "ATTAIN" | "CLASSIC_ATTAIN" => TargetRule::Attain,
            "LINKAGE" => TargetRule::Linkage { up: up_ids(package, tables, pool, FIVE_STAR) },
            _ => return Ok(None),
        };
        let ledger = initialize(state, tables, pool)?;
        Ok(Some(Self { rule, ledger }))
    }

    pub(in super::super) fn candidates(
        &self,
        state: &mut PlayerState,
        package: &Package,
        tables: &GachaTables,
        pool: &PoolInfo,
        rank: i64,
    ) -> RuleResult<Option<Vec<String>>> {
        let ledger = &self.ledger;
        match &self.rule {
            TargetRule::Single { threshold, up } if rank == SIX_STAR && ledger.known()
                && !ledger.single_used && ledger.single_misses >= *threshold =>
            {
                nonempty(up.clone())
            }
            TargetRule::Attain => {
                RuleError::internal_if(pool.attain_rare_6_num != 1, "首六星保障次数配置尚未核验")?;
                if rank != SIX_STAR || !ledger.known() || ledger.attain_sixes >= pool.attain_rare_6_num {
                    return Ok(None);
                }
                let detail = tables.detail(&pool.pool_id).or_internal("首六星保障缺少本池候选")?;
                let all = valid_ids(package, avail_chars(detail, SIX_STAR), SIX_STAR);
                nonempty(prefer_unowned(state, all))
            }
            TargetRule::Linkage { up } if rank == FIVE_STAR && ledger.known() => {
                let text = rule_text(tables, pool)?;
                let complement = text.contains("首次获得任意一名当期概率上升的5星干员后")
                    && text.contains("下一次获得5星干员时必定是另一名");
                if complement && !ledger.complement_used {
                    if let Some(first) = &ledger.first_up_five {
                        return nonempty(up.iter().filter(|id| *id != first).cloned().collect());
                    }
                }
                let first_threshold =
                    number_between(&text, "前", "次寻访没有获得本期出率上升的5星干员");
                if ledger.first_up_five.is_none()
                    && first_threshold.is_some_and(|threshold| ledger.pulls >= threshold)
                {
                    return nonempty(up.clone());
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    pub(in super::super) fn finish(
        &mut self,
        state: &mut PlayerState,
        pool: &PoolInfo,
        char_id: &str,
        rank: i64,
        now: i64,
    ) -> RuleResult {
        RuleError::internal_if(now < 0, "寻访目标保障业务时间无效")?;
        let ledger = &mut self.ledger;
        ledger.pulls = ledger.pulls.checked_add(1).or_internal("寻访目标保障次数溢出")?;
        ledger.updated_at = Some(now);
        match &self.rule {
            TargetRule::Single { threshold, up } if ledger.known() => {
                RuleError::internal_if(up.is_empty(), "定向选调缺少目标六星")?;
                if !ledger.single_used {
                    if rank == SIX_STAR && up.iter().any(|id| id == char_id) {
                        // 提前自然获得 UP 只重置连续未中计数；达门槛后才消费一次保障。
                        ledger.single_used = ledger.single_misses >= *threshold;
                        ledger.single_misses = 0;
                    } else {
                        ledger.single_misses = ledger
                            .single_misses
                            .checked_add(1)
                            .or_internal("定向选调连续次数溢出")?;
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
            }
            TargetRule::Attain if rank == SIX_STAR => {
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
            }
            TargetRule::Linkage { up } if rank == FIVE_STAR && up.iter().any(|id| id == char_id) => {
                if ledger.first_up_five.is_none() {
                    ledger.first_up_five = Some(char_id.to_owned());
                } else {
                    ledger.complement_used = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(in super::super) fn store(self, state: &mut PlayerState, pool: &PoolInfo) -> RuleResult {
        let value = serde_json::to_value(self.ledger)
            .map_err(|error| RuleError::internal(format!("目标保障账本编码失败：{error}")))?;
        ext_set(state, &["gacha", LEDGER_ROOT, &pool.pool_id], value)?;
        Ok(())
    }
}

// 图鉴表示曾获得过，在队实例也可证明已持有。保留原候选顺序，避免改变同一随机种子的结果。
fn prefer_unowned(state: &mut PlayerState, candidates: Vec<String>) -> Vec<String> {
    let mut missing: BTreeSet<&str> = candidates.iter().map(String::as_str).collect();
    if let Some(entries) = state.object_rows(&["dexNav", "character"]) {
        for (id, row) in entries {
            if row.get_i64_or_zero("count") > 0 || row.get_i64_or_zero("charInstId") > 0 {
                missing.remove(id.as_ref());
            }
        }
    }
    if let Some(operators) = state.object_rows(&["troop", "chars"]) {
        for (_, row) in operators {
            if let Some(id) = row.get_str("charId") {
                missing.remove(id.as_ref());
            }
        }
    }
    if missing.is_empty() {
        return candidates;
    }
    candidates.iter().filter(|id| missing.contains(id.as_str())).cloned().collect()
}

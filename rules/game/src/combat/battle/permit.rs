use super::{drop_patterns, StandardBattleStage, COMPLETE_STATE, GOLD_ID, ITEM_TYPE_ENUM, PENDING_BATTLE, STAGE_TABLE};
use crate::ext::ext_set;
use crate::reset::game_day_key;
use dtnext_rules_core::prelude::*;

const TABLE: &str = "OverrideDropInfo";
const DAILY: &[&str] = &["limitedBuff", "dailyUsage"];

fn open(row: &Record<'_>, now: i64) -> RuleResult<bool> {
    let start = row.require_i64("StartTs")?;
    let end = row.require_i64("EndTs")?;
    Ok((start..=end).contains(&now))
}

pub(crate) fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    let row = package.record(STAGE_TABLE, TABLE, &reward.id).or_internal("缺少后勤急派配置")?;
    if !open(&row, now)? {
        return Ok(false);
    }
    let path = ["limitedBuff", "inventory", &reward.id];
    let count = state.get_i64_or_zero(&["limitedBuff", "inventory", &reward.id, "count"])
        .checked_add(reward.count).and_then(|n| i32::try_from(n).ok())
        .or_internal("后勤许可证数量溢出")?;
    state.set_value(&path, json!({"count": count, "ts": row.require_i64("EndTs")?}))?;
    if !state.contains(DAILY) {
        state.set_value(DAILY, json!({}))?;
    }
    Ok(true)
}

pub(crate) fn reset_day(state: &mut PlayerState, now: i64) -> RuleResult<usize> {
    let Some(usage) = state.get(DAILY) else { return Ok(0) };
    let mut removed = 0;
    for (id, entry) in usage.object_entries() {
        if game_day_key(entry["ts"].i64_or_zero()) < game_day_key(now) {
            removed += usize::from(state.remove_value_with_delta(&["limitedBuff", "dailyUsage", id])?);
        }
    }
    Ok(removed)
}

pub(super) struct Permit<'a> {
    id: &'a str,
    remaining: i64,
    used: i64,
    reward: RewardBundle,
}

// PRTS《后勤特别许可证》规定已解锁代理的关卡强制优先用券，免理智但保留信赖。
pub(super) fn quote<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    stage: &StandardBattleStage,
    now: i64,
) -> RuleResult<Option<Permit<'a>>> {
    for (id, row) in package.records(STAGE_TABLE, TABLE) {
        if row.str("ZoneRange") != Some(stage.zone_id.as_str()) || !open(&row, now)? {
            continue;
        }
        let Some(drop) = row.dict_record("DropInfo", &stage.stage_id) else { continue };
        let stock = state.get(&["limitedBuff", "inventory", id]).unwrap_or_default();
        let count = stock["count"].i64_or_zero();
        if count < 1 || now > stock["ts"].i64_or_zero() {
            continue;
        }
        let daily = state.get(&["limitedBuff", "dailyUsage", id]).unwrap_or_default();
        let used = if game_day_key(daily["ts"].i64_or_zero()) >= game_day_key(now) {
            daily["times"].i64_or_zero()
        } else {
            0
        };
        if used >= row.require_i64("Times")? {
            continue;
        }
        let mut entries = drop.records("DisplayRewards");
        let reward = entries.next().or_internal("后勤急派缺少固定掉落")?;
        let item = reward.require_str("Id")?;
        let ty = reward.require_enum("Type", ITEM_TYPE_ENUM)?;
        RuleError::internal_if(entries.next().is_some() || reward.require_enum_value("DropType")? != 10,
            "后勤急派固定掉落配置无效")?;
        // 12-9 的常规栏为 3 张，同名作战记录还可作为额外物资，不能把两栏之和乘三。
        let regular = match (ty, item) {
            ("MATERIAL", _) => 1,
            ("CARD_EXP", "2003") => 3,
            ("GOLD", GOLD_ID) => drop_patterns::fixed(
                package, &stage.zone_id, &stage.stage_id, COMPLETE_STATE, false, item,
            ).or_internal("后勤急派缺少常规龙门币数量")?,
            _ => return Err(RuleError::internal("后勤急派缺少常规掉落数量")),
        };
        let amount = regular.checked_mul(3).or_internal("后勤急派奖励数量溢出")?;
        return Ok(Some(Permit {
            id, remaining: count - 1, used: used + 1, reward: RewardBundle::new(item, amount, ty),
        }));
    }
    Ok(None)
}

impl Permit<'_> {
    pub(super) fn charge(self, state: &mut PlayerState, now: i64) -> RuleResult {
        state.set_i64(&["limitedBuff", "inventory", self.id, "count"], self.remaining)?;
        state.set_value(&["limitedBuff", "dailyUsage", self.id], json!({"times": self.used, "ts": now}))?;
        ext_set(state, &["battle", PENDING_BATTLE, "permit"], json!({"id": self.id, "reward": self.reward}))?;
        Ok(())
    }
}

fn refund(state: &mut PlayerState, id: &str, started_at: i64) -> RuleResult<RewardBundle> {
    let path = ["limitedBuff", "inventory", id, "count"];
    let count = state.get_i64(&path).or_internal("后勤许可证库存丢失")?;
    let restored = count.checked_add(1).and_then(|n| i32::try_from(n).ok()).or_internal("后勤许可证数量溢出")?;
    state.set_i64(&path, i64::from(restored))?;
    let usage = ["limitedBuff", "dailyUsage", id];
    if let Some(entry) = state.get(&usage) {
        if game_day_key(entry["ts"].i64_or_zero()) == game_day_key(started_at) {
            let times = entry["times"].i64_or_zero();
            if times > 1 {
                state.set_i64(&["limitedBuff", "dailyUsage", id, "times"], times - 1)?;
            } else {
                state.remove_value_with_delta(&usage)?;
            }
        }
    }
    Ok(RewardBundle::new(id, 1, "LIMITED_BUFF"))
}

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    receipt: &Value,
    started_at: i64,
    now: i64,
    outcome: &mut super::StandardBattleFinishOutcome,
) -> RuleResult {
    let id = receipt["id"].as_str().or_internal("开战凭证缺少后勤许可证编号")?;
    if outcome.complete_state == super::FAIL_STATE {
        outcome.item_return = Some(refund(state, id, started_at)?);
    } else {
        let reward: RewardBundle = serde_json::from_value(receipt["reward"].clone())
            .map_err(|_| RuleError::internal("开战凭证缺少后勤急派掉落"))?;
        crate::grant::grant_exact(state, Some(package), now, &reward, None)?;
        outcome.override_rewards.push(reward);
    }
    outcome.evidence.hit("后勤许可证替代理智");
    Ok(())
}

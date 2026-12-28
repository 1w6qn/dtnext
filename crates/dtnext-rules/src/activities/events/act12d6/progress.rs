use dtnext_rules_core::prelude::*;
use crate::reward_claim::{mark, Selection};
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::activity::tables::{first_detail, verified_basic};
use dtnext_rules_core::activity::window::validated_times;
use super::{ID, Items, STABLE, Upgraded};

const FAMILY: &str = "ROGUELIKE";
const ACTIVITY: &[&str] = &["activity", FAMILY, ID];
const SAVED: &[&str] = &["dnExt", ID, "activity"];
const BUFF_TOKEN: &[&str] = &["activity", FAMILY, ID, "buffToken"];
const MILESTONE_TOKEN: &[&str] = &["activity", FAMILY, ID, "milestone", "token"];
const LAST_TS: &[&str] = &["activity", FAMILY, ID, "game", "lastTs"];

pub(super) struct Config<'a> {
    detail: Record<'a>,
    start: i64,
    end: i64,
    reward_end: i64,
    unlock: i64,
    cooldown: i64,
    ratios: [f64; 4],
}

impl<'a> Config<'a> {
    pub(super) fn load(package: &'a Package) -> Option<Self> {
        let archive = package.release.as_ref()?;
        if (archive.client_version.as_deref(), archive.res_version.as_deref())
            != (Some("1.1.80"), Some("20-08-24-09-47-26-b1935e"))
        {
            return None;
        }
        let (start, end, reward_end) = validated_times(verified_basic(package, ID, FAMILY)?)?;
        let detail = first_detail(package, "DefaultRoguelikeData", ID)?;
        let unlock = detail.i64("RelicUnlockTime").filter(|ts| (start..=end).contains(ts))?;
        let cooldown = detail.i64("ReOpenCoolDown").filter(|v| *v >= 0)?;
        let ratio = |field| detail.f32(field).filter(|v| v.is_finite() && *v > 0.).map(f64::from);
        let ratios = [ratio("OuterBuffTokenRatio")?, ratio("MilestoneTokenRatio")?,
            ratio("RelicOuterBuffTokenRatio")?, ratio("RelicTokenRatio")?];
        let unlock_conds = detail.list("UnlockConds")?;
        if !unlock_conds.records().any(|r| r.nonempty_str("StageId").is_some() && r.nonempty_str("ActId").is_none())
            || detail.list("OutBuffInfos")?.is_empty() || detail.list("Milestone")?.is_empty()
        {
            return None;
        }
        Some(Self { detail, start, end, reward_end, unlock, cooldown, ratios })
    }

    pub(super) fn playing(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    pub(super) fn rewarding(&self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }

    pub(super) fn full_unlock(&self, now: i64) -> bool {
        now >= self.unlock
    }

    pub(super) fn entered(&self, state: &mut PlayerState, now: i64) -> bool {
        self.detail.list("UnlockConds").is_some_and(|conds| {
            !conds.is_empty() && (0..conds.len()).all(|i| {
                conds.table(i).is_some_and(|row| {
                    row.nonempty_str("StageId").is_some_and(|id| {
                        (self.full_unlock(now) && row.nonempty_str("ActId").is_some()) || stage_cleared(state, id)
                    })
                })
            })
        })
    }
}

pub(super) fn refresh(state: &mut PlayerState, config: &Config<'_>, now: i64) -> RuleResult {
    if !config.rewarding(now) {
        if let Some(visible) = state.get(ACTIVITY) {
            if visible.is_object() {
                state.set_value(SAVED, visible)?;
            }
            state.remove_value_with_delta(ACTIVITY)?;
        }
        return Ok(());
    }

    let mut progress = state
        .get(ACTIVITY)
        .filter(Value::is_object)
        .or_else(|| state.get(SAVED).filter(Value::is_object))
        .unwrap_or_else(|| json!({}));
    if progress["buffToken"].is_null() {
        progress["buffToken"] = json!(0);
    }
    if !progress["milestone"].is_object() {
        progress["milestone"] = json!({});
    }
    if progress["milestone"]["token"].is_null() {
        progress["milestone"]["token"] = json!(0);
    }
    if !progress["milestone"]["got"].is_object() {
        progress["milestone"]["got"] = json!({});
    }
    if !progress["game"].is_object() {
        progress["game"] = json!({});
    }
    if progress["game"]["lastTs"].is_null() {
        progress["game"]["lastTs"] = json!(0);
    }
    state.set_value(ACTIVITY, progress)?;
    state.remove_value(SAVED)?;
    Ok(())
}

pub(super) fn start(state: &mut PlayerState, config: &Config<'_>, now: i64) -> RuleResult {
    let last = state.get_i64_or_zero(LAST_TS);
    RuleError::reject_if(now < last.saturating_add(config.cooldown), "请等待灰蕈迷境开局冷却结束")?;
    state.set_i64(LAST_TS, now)?;
    Ok(())
}

pub(super) fn settle(
    state: &mut PlayerState,
    config: &Config<'_>,
    score: i64,
    unlock_relic_count: i64,
    now: i64,
) -> RuleResult<Value> {
    let score = score.clamp(0, i64::from(i32::MAX));
    let bonus_relics = if config.full_unlock(now) {
        0
    } else {
        unlock_relic_count.max(0)
    };
    let [buff, milestone, relic_buff, relic_milestone] = config.ratios;
    let tokens = |count: i64, ratio: f64| (count as f64 * ratio).floor() as i64;
    let buff_token = tokens(score, buff);
    let milestone_token = tokens(score, milestone);
    let unlock_relic_buff_token = tokens(bonus_relics, relic_buff);
    let unlock_relic_milestone_token = tokens(bonus_relics, relic_milestone);

    for (path, earned, bonus) in [
        (BUFF_TOKEN, buff_token, unlock_relic_buff_token),
        (
            MILESTONE_TOKEN,
            milestone_token,
            unlock_relic_milestone_token,
        ),
    ] {
        let balance = state.get_i64_or_zero(path);
        let new_balance = balance.saturating_add(earned).saturating_add(bonus);
        state.set_i64(path, new_balance.clamp(0, i64::from(i32::MAX)))?;
    }

    Ok(json!({
        "buffToken": buff_token,
        "milestoneToken": milestone_token,
        "unlockRelicBuffToken": unlock_relic_buff_token,
        "unlockRelicMilestoneToken": unlock_relic_milestone_token,
    }))
}

pub(super) fn upgrade(state: &mut PlayerState, config: &Config<'_>, buff_id: &str) -> RuleResult<Upgraded> {
    let buff = config.detail.dict_record("OutBuffInfos", buff_id)
        .filter(|buff| buff.str("BuffId") == Some(buff_id)).or_bad_request("灰蕈迷境强化项目不存在")?;
    let levels = buff.list("BuffUnlockInfos").or_internal("灰蕈迷境缺少强化配置")?;
    let level_path = [STABLE[0], STABLE[1], "outBuff", buff_id];
    let next_level = state.get_i64_or_zero(&level_path).checked_add(1)
        .filter(|n| *n > 0).or_bad_request("灰蕈迷境强化等级无效")?;
    let next = levels.find_by_i64("Key", next_level)
        .and_then(|r| r.table("Value")).or_bad_request("灰蕈迷境强化已达最高等级或等级无效")?;
    let cost = next.i64("Cost").filter(|c| *c > 0)
        .filter(|_| next.i64("BuffLevel") == Some(next_level))
        .filter(|_| next.nonempty_str("ItemId").is_some_and(|id| Some(id) == config.detail.nonempty_str("OuterBuffToken")))
        .or_internal("灰蕈迷境缺少有效强化费用")?;
    let balance = state.get_i64_or_zero(BUFF_TOKEN);
    RuleError::reject_if(balance < cost, "灰蕈迷境蘑菇不足")?;

    state.set_i64(&level_path, next_level)?;
    state.set_i64(BUFF_TOKEN, balance - cost)?;
    // 客户端在成功回调中直接关闭强化详情，未读取 result 的字符串值。
    Ok(Upgraded { result: "success", push_message: None })
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    config: &Config<'_>,
    mid: Option<&str>,
) -> RuleResult<Items<crate::RewardBundle>> {
    let rows = config.detail.list("Milestone").filter(|list| !list.is_empty())
        .or_internal("灰蕈迷境缺少里程碑配置")?;
    let token = state.get_i64_or_zero(MILESTONE_TOKEN);
    let selected = Selection::one_or_all(mid);
    let rows = (0..rows.len()).map(|index| {
        let row = rows.table(index).or_internal("灰蕈迷境里程碑配置无效")?;
        let id = row.nonempty_str("MileStoneId").or_internal("灰蕈迷境里程碑缺少 ID")?;
        Ok((id, row))
    }).collect::<RuleResult<Vec<_>>>()?;
    selected.require(|id| rows.iter().any(|(key, _)| *key == id), "灰蕈迷境奖励档位不存在")?;
    let mut items = Vec::new();
    let mut draft = state.fork();
    for (id, row) in selected.in_request_order(rows.into_iter()) {
        let required = row.i64("TokenNum").filter(|v| *v > 0).or_internal("灰蕈迷境里程碑缺少门槛")?;
        if token < required {
            RuleError::reject_if(mid.is_some(), "灰蕈迷境蜜饼不足")?;
            continue;
        }
        let received = ["activity", FAMILY, ID, "milestone", "got", id];
        if draft.contains(&received) {
            continue;
        }

        let item = row.table("Item").and_then(|r| RewardBundle::try_from_record(package, r, |id| !id.is_empty()).ok())
            .or_internal("灰蕈迷境里程碑缺少有效奖励")?;
        items.extend(crate::grant_rewards(
            &mut draft,
            Some(package),
            now,
            std::slice::from_ref(&item),
        )?);
        mark(&mut draft, &received, now, "灰蕈迷境蜜饼达到领奖档位")?;
    }
    *state = draft;
    Ok(Items::new(items))
}

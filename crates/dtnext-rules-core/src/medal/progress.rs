pub mod activity_consumption {
    use std::collections::HashMap;
    use std::sync::Arc;

    use dtnext_data::{Package, Record};
    use dtnext_state::PlayerState;

    use super::{
        counter_value, param_num, str_list, Derived, MedalDef, MEDAL_CONTAINER, MEDAL_TABLE,
    };
    use crate::activity::{act9d0, window::ActivityPeriod};
    use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, ITEMS_CONTAINER, ITEM_TABLE};

    #[derive(Default)]
    pub struct Targets {
        policies: HashMap<String, Policy>,
    }

    struct Edition {
        id: String,
        shop: String,
        target: Option<i64>,
        baseline: String,
        counter: String,
    }

    pub struct Policy {
        editions: Vec<Edition>,
    }

    impl Edition {
        fn from_row(id: &str, row: Record<'_>, target: Option<i64>) -> Option<Self> {
            Some(Self {
                id: id.to_owned(),
                shop: row.nonempty_str("TemplateShopId")?.to_owned(),
                target,
                baseline: format!("ActivityCoinCost|{id}"),
                counter: format!("ActivityCoinCost|{}", row.nonempty_str("TemplateShopId")?),
            })
        }

        fn active(&self, package: &Package, now: i64) -> bool {
            package
                .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, &self.id)
                .is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
        }
    }

    impl Targets {
        pub fn for_package(package: &Package) -> Arc<Self> {
            package.cached_projection(|| {
                let activity_ids = package
                    .keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
                    .unwrap_or_default();
                let policies = package
                    .keys(MEDAL_TABLE, MEDAL_CONTAINER)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|id| {
                        let medal = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &id)?;
                        if medal.str("Template") != Some("ActivityCoinCost") {
                            return None;
                        }
                        Policy::resolve(package, &activity_ids, medal).map(|policy| (id, policy))
                    })
                    .collect();
                Self { policies }
            })
        }

        pub fn get(&self, def: &MedalDef) -> Option<&Policy> {
            self.policies.get(&def.id)
        }
    }

    fn unique_row<'a>(
        package: &'a Package,
        ids: &[String],
        group: &str,
        token: &str,
        is_rerun: bool,
    ) -> Option<Record<'a>> {
        let mut matching = ids.iter().filter_map(|id| {
            let row = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
            (row.str("MedalGroupId") == Some(group)
                && (row.bool("IsReplicate") == Some(true)) == is_rerun
                && row.str("Id") == Some(id)
                && act9d0::token(package, id).is_none_or(|authored| authored == token))
            .then_some(row)
        });
        let row = matching.next()?;
        matching.next().is_none().then_some(row)
    }

    fn text_target(text: &str, coin_name: &str) -> Option<i64> {
        // 只接受明确以同一原包首开代币全名结尾的消费要求；不从其它数字推断。
        let (scope, amount) = text.split_once("消耗")?;
        if !scope.contains("活动期间") {
            return None;
        }
        let amount = amount.strip_suffix(coin_name)?.strip_suffix('个')?;
        if amount.is_empty() || !amount.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        amount.parse::<i64>().ok().filter(|&amount| amount > 0)
    }

    impl Policy {
        fn resolve(package: &Package, ids: &[String], medal: Record<'_>) -> Option<Self> {
            let params = str_list(&medal, "UnlockParam");
            let authored_id = params.first()?;
            let authored_coin = params.get(1)?;
            let target = param_num(&params, 2, 0);
            if target <= 0 {
                return None;
            }
            let authored = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, authored_id)?;
            if authored.str("Id") != Some(authored_id.as_str()) {
                return None;
            }
            let mut editions = Vec::new();
            if let Some((coin, _)) = authored_coin.rsplit_once("_rep_").filter(|(_, edition)| {
                !edition.is_empty() && edition.bytes().all(|byte| byte.is_ascii_digit())
            }) {
                let group = authored.nonempty_str("MedalGroupId");
                let original_coin = package.record(ITEM_TABLE, ITEMS_CONTAINER, coin);
                let rerun = if authored.bool("IsReplicate") == Some(true)
                    && act9d0::token(package, authored_id)
                        .is_none_or(|token| token == authored_coin)
                {
                    authored
                } else {
                    // 活动参数指向首开而代币参数指向复刻。只在同组唯一复刻、
                    // 包内真实存在两个代币且没有反证时解析混合记录。
                    original_coin?;
                    package.record(ITEM_TABLE, ITEMS_CONTAINER, authored_coin)?;
                    unique_row(package, ids, group?, authored_coin, true)?
                };
                let rerun_id = rerun.nonempty_str("Id")?;
                let original = group
                    .and_then(|group| unique_row(package, ids, group, coin, false))
                    .filter(|row| {
                        row.i64("RewardEndTime")
                            .zip(rerun.i64("StartTime"))
                            .is_some_and(|(end, start)| end <= start)
                    });
                let original_id = original.and_then(|row| row.nonempty_str("Id"));
                if authored_id != rerun_id && original_id != Some(authored_id.as_str()) {
                    return None;
                }
                editions.push(Edition::from_row(rerun_id, rerun, Some(target))?);
                if let Some((original, original_id)) = original.zip(original_id) {
                    // 混合原生条目可用结构化复刻代币/门槛，首开仅在活动字段与原文均明确时可用。
                    let original_target = (authored_id == original_id)
                        .then(|| {
                            let name = original_coin?.nonempty_str("Name")?;
                            text_target(medal.str("GetMethod")?, name)
                        })
                        .flatten();
                    if let Some(edition) = Edition::from_row(original_id, original, original_target)
                        .filter(|edition| edition.shop != editions[0].shop)
                    {
                        editions.push(edition);
                    }
                }
            } else {
                if act9d0::token(package, authored_id).is_some_and(|token| token != authored_coin) {
                    return None;
                }
                editions.push(Edition::from_row(authored_id, authored, Some(target))?);
            }
            Some(Self { editions })
        }

        pub fn matches_shop(&self, shop: &str) -> bool {
            self.editions.iter().any(|edition| edition.shop == shop)
        }

        pub fn baseline_keys(&self) -> impl Iterator<Item = &str> {
            self.editions
                .iter()
                .filter(|edition| edition.target.is_some())
                .map(|edition| edition.baseline.as_str())
        }

        pub fn baseline_key_for_target(&self, target: Option<i64>) -> Option<&str> {
            let target = target?;
            let mut matched = self
                .editions
                .iter()
                .filter(|edition| edition.target == Some(target));
            let edition = matched.next()?;
            matched
                .next()
                .is_none()
                .then_some(edition.baseline.as_str())
        }

        pub fn evaluate(
            &self,
            package: &Package,
            state: &mut PlayerState,
            baselines: &HashMap<&str, i64>,
            now: i64,
        ) -> Option<Derived> {
            let mut active = self
                .editions
                .iter()
                .filter(|edition| edition.active(package, now));
            let edition = active.next()?;
            if active.next().is_some() {
                return None;
            }
            let Some(target) = edition.target else {
                tracing::debug!(activity = %edition.id, "原包缺少首开消费勋章门槛，跳过该期结算");
                return None;
            };
            let base = baselines
                .get(edition.baseline.as_str())
                .copied()
                .unwrap_or(0);
            let progress = base.saturating_add(counter_value(state, &edition.counter));
            Some(Derived::Progress { progress, target })
        }
    }
}

mod counters {
    use super::*;

    /// 同键勋章共享存档基线和后续事件计数。
    pub fn counter_key(template: &str, param: &[String]) -> Option<String> {
        let required = |index: usize| {
            param
                .get(index)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
        };
        let key = match template {
            "RecruitCount"
            | "BuildingManufactureProductTimes"
            | "BuildingRecycleProductCount"
            | "TotalCheckinCount"
            | "FullPotentialOverflow"
            | "ActivityHoldTaichi" => template.to_owned(),
            "Sbv2BattleFinishWithChar"
            | "ActivityCutTree"
            | "ActivityConfinementTotal"
            | "Act25SideSimpleEventAtLeast" => {
                format!("{template}|{}|{}", required(0)?, required(1)?)
            }
            "ActVecBreakV2SimpleEventAtLeast" => {
                format!("{template}|{}|{}", required(0)?, required(2)?)
            }
            "Sbv2PassRiftCount"
            | "Rlv2KillWeather"
            | "CrisisUseAssist"
            | "CrisisV2UseAssist"
            | "ActivityBattleHeal"
            | crate::activity::act46side::MEDAL_TEMPLATE => {
                format!("{template}|{}", required(0)?)
            }
            "PermUpgrade"
            | "UseAlchemy"
            | "Rlv2Recruit"
            | "Rlv2PassZone"
            | "Rlv2FinishBattleWithSpecChar"
            | "Rlv2PassNode"
                if required(0)? == "rogue_4" =>
            {
                format!("{template}|rogue_4")
            }
            "Rlv2CopperDraw"
            | "Rlv2MoveByScrap"
            | "Rlv2TotemResonance"
            | "Rlv2GainCapsule"
            | "Rlv2SpecialZoneEnter" => {
                let theme = required(0)?;
                match (template, theme) {
                    ("Rlv2CopperDraw" | "Rlv2SpecialZoneEnter", "rogue_5")
                    | ("Rlv2MoveByScrap", "rogue_6")
                    | ("Rlv2TotemResonance", "rogue_3")
                    | ("Rlv2GainCapsule", "rogue_1") => format!("{template}|{theme}"),
                    _ => return None,
                }
            }
            "BuildingWorkshopSynthesisGroupByID" => format!("{template}|{}", required(1)?),
            "ActivityCoinCost" => format!("{template}|{}", required(0)?),
            "ActivityKilledTotal" => {
                let activity = match required(0)? {
                    crate::activity::act13d5::ORIGINAL => crate::activity::act13d5::RERUN,
                    id => id,
                };
                format!("{template}|{activity}")
            }
            "TotalSimpleTokenCount" => {
                let activity = required(0)?;
                let stat = required(1)?;
                // 首开与复刻的同一战斗统计共用现行内容包的键。
                let activity = if act44side::is_battle_stat(activity, stat) {
                    crate::activity::act44side::RERUN
                } else if act46side::is_battle_stat(activity, stat) {
                    crate::activity::act46side::RERUN
                } else {
                    activity
                };
                format!("{template}|{activity}|{stat}")
            }
            "PassStageKilledTotal" | "PassStageWithActiveTotal" => {
                let first_stage = required(1)?
                    .split(';')
                    .map(str::trim)
                    .find(|id| !id.is_empty())?;
                let activity = stage_id_prefix(first_stage)?;
                if template == "PassStageWithActiveTotal" {
                    format!("{template}|{activity}|{}", required(2)?)
                } else {
                    format!("{template}|{activity}")
                }
            }
            _ => return None,
        };
        Some(key)
    }

    /// 同一计数器键在存档里的最高进度（官方累计值只写进了已达成勋章的 val）。
    fn additive_baselines(
        state: &mut PlayerState,
        defs: &[MedalDef],
        consumption: &activity_consumption::Targets,
    ) -> HashMap<String, i64> {
        let mut out = HashMap::new();
        for def in defs {
            let Some(key) = def.counter_key.as_deref() else {
                continue;
            };
            let Some(val) = state.get(&["medal", "medals", &def.id, "val"]) else {
                continue;
            };
            let Some(progress) = val[0][0].as_i64().filter(|&v| v > 0) else {
                continue;
            };
            let target = val[0][1].as_i64();
            let key = if def.template == "ActivityCoinCost" {
                let Some(key) = consumption
                    .get(def)
                    .and_then(|policy| policy.baseline_key_for_target(target))
                else {
                    continue;
                };
                key
            } else {
                key
            };
            let slot = out.entry(key.to_owned()).or_insert(0);
            *slot = progress.max(*slot);
        }
        out
    }

    pub(super) fn baseline_keys(
        defs: &[MedalDef],
        consumption: &activity_consumption::Targets,
    ) -> Vec<String> {
        let mut keys = Vec::new();
        for def in defs {
            if def.template == "ActivityCoinCost" {
                if let Some(policy) = consumption.get(def) {
                    keys.extend(policy.baseline_keys().map(str::to_owned));
                }
            } else {
                keys.extend(def.counter_key.iter().cloned());
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }

    /// 回算后的 val 已包含新增计数，再从它推导基线会重复计入这部分进度。
    pub fn freeze_baselines<'a>(
        state: &mut PlayerState,
        defs: &'a MedalDefs,
        consumption: &activity_consumption::Targets,
    ) -> RuleResult<HashMap<&'a str, i64>> {
        let mut out = HashMap::with_capacity(defs.baseline_keys.len());
        if let Some(row) = state.object_row(&[crate::ext::EXT, "medal", "baseline"]) {
            for key in &defs.baseline_keys {
                if let Some(value) = row.get_i64(key) {
                    out.insert(key.as_str(), value);
                }
            }
        }
        if out.len() < defs.baseline_keys.len() {
            let historical = additive_baselines(state, defs, consumption);
            for key in &defs.baseline_keys {
                if let std::collections::hash_map::Entry::Vacant(slot) = out.entry(key.as_str()) {
                    let value = historical.get(key).copied().unwrap_or(0);
                    crate::ext::ext_set_i64(state, &["medal", "baseline", key], value)?;
                    slot.insert(value);
                }
            }
        }
        Ok(out)
    }

    pub fn counter_value(state: &mut PlayerState, key: &str) -> i64 {
        crate::ext::ext_get_i64(state, &["medal", "counters", key])
            .unwrap_or(0)
            .max(0)
    }

    pub fn bump_counter(state: &mut PlayerState, key: &str, delta: i64) {
        if delta <= 0 {
            return;
        }
        let next = counter_value(state, key).saturating_add(delta);
        let _ = crate::ext::ext_set_i64(state, &["medal", "counters", key], next);
    }

    pub fn record_manufacture(state: &mut PlayerState, produced: i64) {
        bump_counter(state, "BuildingManufactureProductTimes", produced);
    }

    pub fn record_recycle(state: &mut PlayerState, times: i64) {
        bump_counter(state, "BuildingRecycleProductCount", times);
    }

    pub fn record_workshop_group(
        state: &mut PlayerState,
        group: &str,
        formula_id: &str,
    ) -> RuleResult {
        if group.is_empty() || formula_id.is_empty() {
            return Ok(());
        }
        crate::ext::ext_set_i64(state, &["medal", "workshopRecipes", group, formula_id], 1)?;
        Ok(())
    }

    /// 旧档的请求次数和勋章进度都无法还原配方 ID，已知配方数只能作为进度下界。
    pub fn workshop_group_progress(state: &mut PlayerState, group: &str) -> i64 {
        match crate::ext::ext_get(state, &["medal", "workshopRecipes", group]) {
            Some(Value::Object(recipes)) => recipes
                .values()
                .filter(|value| value.as_i64() == Some(1))
                .count() as i64,
            _ => 0,
        }
    }

    pub fn counter_progress(
        baselines: &HashMap<&str, i64>,
        state: &mut PlayerState,
        template: &str,
        param: &[String],
        target: i64,
    ) -> Option<Derived> {
        if target <= 0 {
            return None;
        }
        let progress = if template == "BuildingWorkshopSynthesisGroupByID" {
            workshop_group_progress(state, param.get(1).filter(|group| !group.is_empty())?)
        } else {
            let key = counter_key(template, param)?;
            baselines
                .get(key.as_str())
                .copied()
                .unwrap_or(0)
                .saturating_add(counter_value(state, &key))
        };
        Some(Derived::Progress { progress, target })
    }
}

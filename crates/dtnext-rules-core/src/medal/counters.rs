use super::*;

enum ActionModes {
    All,
    NormalOrMonthTeam,
}

enum ActionSource {
    RunCounter(&'static str),
    RecordArrayLen(&'static str),
}

pub struct Rlv2ActionCounter {
    theme: &'static str,
    key: &'static str,
    modes: ActionModes,
    source: ActionSource,
}

macro_rules! rlv2_action_counters {
    ($($theme:literal, $template:literal, $modes:ident, $source:ident($field:literal);)+) => {
        pub const ALL: &[Self] = &[$(Self {
            theme: $theme,
            key: concat!($template, "|", $theme),
            modes: ActionModes::$modes,
            source: ActionSource::$source($field),
        }),*];

        fn key(template: &str, params: &[String]) -> Option<&'static str> {
            match (template, params.first()?.as_str()) {
                $(($template, $theme) => Some(concat!($template, "|", $theme)),)*
                _ => None,
            }
        }
    };
}

impl Rlv2ActionCounter {
    rlv2_action_counters! {
        "rogue_5", "Rlv2CopperDraw", All, RunCounter("copperDraws");
        "rogue_5", "Rlv2SpecialZoneEnter", NormalOrMonthTeam, RunCounter("skyEntries");
        "rogue_6", "Rlv2MoveByScrap", NormalOrMonthTeam, RunCounter("scrapMoves");
        "rogue_3", "Rlv2TotemResonance", All, RunCounter("totemResonance");
        "rogue_1", "Rlv2GainCapsule", NormalOrMonthTeam, RecordArrayLen("capsuleList");
    }

    pub fn record(
        &self, state: &mut PlayerState, theme: &str, mode: &str, record: &Value,
    ) -> RuleResult<Option<&'static str>> {
        let allowed = match self.modes {
            ActionModes::All => true,
            ActionModes::NormalOrMonthTeam => matches!(mode, "NORMAL" | "MONTH_TEAM"),
        };
        if self.theme != theme || !allowed {
            return Ok(None);
        }
        let delta = match self.source {
            ActionSource::RunCounter(field) => {
                crate::ext::ext_get_i64(state, &["rlv2", "run", field]).unwrap_or(0)
            }
            ActionSource::RecordArrayLen(field) => record[field].as_array().map_or(0, |a| a.len() as i64),
        };
        if delta <= 0 {
            return Ok(None);
        }
        bump_counter(state, self.key, delta)?;
        Ok(Some(self.key))
    }
}

/// 同键勋章共享存档基线和后续事件计数。
pub struct MedalCounter {
    pub key: String,
    pub target: Option<i64>,
}

pub fn rlv2_action_target_index(template: &str) -> usize {
    match template {
        "Rlv2PassZone" => 2,
        "Rlv2FinishBattleWithSpecChar" => 3,
        _ => 1,
    }
}

pub fn counter_definition(template: &str, param: &[String]) -> Option<MedalCounter> {
    let required = |index: usize| {
        param
            .get(index)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    };
    let (key, target_index) = match template {
        "RecruitCount"
        | "BuildingManufactureProductTimes"
        | "BuildingRecycleProductCount"
        | "TotalCheckinCount"
        | "FullPotentialOverflow" => (template.to_owned(), 0),
        "ActivityHoldTaichi" => (template.to_owned(), 1),
        "Sbv2BattleFinishWithChar"
        | "ActivityCutTree"
        | "ActivityConfinementTotal"
        | "Act25SideSimpleEventAtLeast" => {
            (format!("{template}|{}|{}", required(0)?, required(1)?), 2)
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            (format!("{template}|{}|{}", required(0)?, required(2)?), 3)
        }
        "Sbv2PassRiftCount"
        | "Rlv2KillWeather"
        | "CrisisUseAssist"
        | "CrisisV2UseAssist"
        | "ActivityBattleHeal"
        | crate::activity::act46side::MEDAL_TEMPLATE => {
            (format!("{template}|{}", required(0)?), 1)
        }
        "PermUpgrade"
        | "UseAlchemy"
        | "Rlv2Recruit"
        | "Rlv2PassZone"
        | "Rlv2FinishBattleWithSpecChar"
        | "Rlv2PassNode"
            if required(0)? == "rogue_4" =>
        {
            (format!("{template}|rogue_4"), rlv2_action_target_index(template))
        }
        "BuildingWorkshopSynthesisGroupByID" => (format!("{template}|{}", required(1)?), 0),
        "ActivityCoinCost" => (format!("{template}|{}", required(0)?), 2),
        "ActivityKilledTotal" => {
            let activity = match required(0)? {
                crate::activity::act13d5::ORIGINAL => crate::activity::act13d5::RERUN,
                id => id,
            };
            (format!("{template}|{activity}"), 2)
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
            (format!("{template}|{activity}|{stat}"), 2)
        }
        "PassStageKilledTotal" | "PassStageWithActiveTotal" => {
            let first_stage = required(1)?
                .split(';')
                .map(str::trim)
                .find(|id| !id.is_empty())?;
            let activity = stage_id_prefix(first_stage)?;
            let key = if template == "PassStageWithActiveTotal" {
                format!("{template}|{activity}|{}", required(2)?)
            } else {
                format!("{template}|{activity}")
            };
            (key, 3)
        }
        _ => (Rlv2ActionCounter::key(template, param)?.to_owned(), 1),
    };
    let target = param_num(param, target_index, 0);
    Some(MedalCounter { key, target: (target > 0).then_some(target) })
}

impl MedalCounter {
    pub fn total(&self, baselines: &HashMap<&str, i64>, state: &mut PlayerState) -> i64 {
        baselines.get(self.key.as_str()).copied().unwrap_or(0)
            .saturating_add(counter_value(state, &self.key))
    }
}

/// 同一计数器键在存档里的最高进度（官方累计值只写进了已达成勋章的 val）。
fn additive_baselines(
    state: &mut PlayerState,
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    for def in defs {
        let Some(key) = def.counter.as_ref().map(|counter| counter.key.as_str()) else {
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
            keys.extend(def.counter.iter().map(|counter| counter.key.clone()));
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

pub fn bump_counter(state: &mut PlayerState, key: &str, delta: i64) -> RuleResult {
    if delta > 0 {
        let next = counter_value(state, key).saturating_add(delta);
        crate::ext::ext_set_i64(state, &["medal", "counters", key], next)?;
    }
    Ok(())
}

pub fn record_manufacture(state: &mut PlayerState, produced: i64) -> RuleResult {
    bump_counter(state, "BuildingManufactureProductTimes", produced)
}

pub fn record_recycle(state: &mut PlayerState, times: i64) -> RuleResult {
    bump_counter(state, "BuildingRecycleProductCount", times)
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

impl MedalDef {
    pub fn counter_progress(
        &self,
        baselines: &HashMap<&str, i64>,
        state: &mut PlayerState,
    ) -> Option<Derived> {
        let counter = self.counter.as_ref()?;
        let target = counter.target?;
        let progress = match self.template.as_str() {
            "BuildingWorkshopSynthesisGroupByID" => workshop_group_progress(state, self.params.get(1)?),
            // showCount 只作为导入档的签到次数下界。
            "TotalCheckinCount" => counter.total(baselines, state)
                .max(state.get_i64_or_zero(&["checkIn", "showCount"])),
            _ => counter.total(baselines, state),
        };
        Some(Derived::Progress { progress, target })
    }
}

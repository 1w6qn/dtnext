use crate::some_or;
use std::collections::BTreeMap;
use super::*;

pub const FAMILY: &str = "COLLECTION";
pub const POINT_TYPE: &str = "FLOAT_PARADE";

pub struct Milestone {
    pub point_id: String,
    pub threshold: i64,
    pub reward: RewardBundle,
}

pub struct Edition {
    pub id: String,
    name: String,
    start: i64,
    end: i64,
    reward_end: i64,
    pub group: GroupDef,
    pub missions: Vec<MissionDef>,
    pub milestones: BTreeMap<i64, Milestone>,
    pub expiries: Value,
    daily_start: Option<i64>,
    pub automatic: bool,
}

impl Edition {
    fn load(pkg: &Package, id: &str, detail: Record<'_>) -> Option<Self> {
        let (basic, start, end, reward_end) = mission_window(pkg, id, FAMILY)?;
        let (group, missions) = activity_missions(pkg, id)?;
        let milestones: BTreeMap<_, _> = detail.records("Collections").filter_map(|row| {
            let index = row.i64("Id").filter(|&n| n > 0)?;
            let point_id = row.nonempty_str("PointId")?.to_owned();
            let threshold = row.i64("PointCnt").filter(|&n| n > 0)?;
            let item_id = row.nonempty_str("ItemId")?;
            let item_type = pkg.enum_name(ITEM_TYPE_ENUM, row.i64("ItemType")?)?;
            let count = row.i64("ItemCnt").filter(|&n| n > 0)?;
            let reward = RewardBundle::new(item_id, count, item_type);
            Some((index, Milestone { point_id, threshold, reward }))
        }).collect();
        if milestones.is_empty() {
            return None;
        }
        let expiries = detail.records("ApSupplyOutOfDateDict")
            .filter_map(|row| Some((row.str("Key")?.to_owned(), json!(row.i64("Value")?))))
            .collect();
        let config = detail.table("Consts");
        let automatic = config.and_then(|config| config.bool("IsSimpleMode")).unwrap_or(false);
        let daily_start = config.and_then(|config| {
            (!config.bool("DailyTaskDisabled").unwrap_or(false))
                .then(|| config.i64_or_zero("DailyTaskStartTime").max(start))
        });
        Some(Self {
            id: id.to_owned(),
            name: basic.str("Name").unwrap_or(id).to_owned(),
            start,
            end,
            reward_end,
            group,
            missions,
            milestones,
            expiries: Value::Object(expiries),
            daily_start,
            automatic,
        })
    }

    pub fn rewards_open(&self, state: &mut PlayerState, now: i64) -> bool {
        if !(self.start..=self.reward_end).contains(&now) {
            return false;
        }
        let gate = match self.id.as_str() {
            "act4collection" => "main_01-10",
            "act1collection" | "act2collection" | "act3collection" | "act5collection"
            | "act6collection" | "act7collection" => "main_00-11",
            _ => return true,
        };
        stage_cleared(state, gate)
    }

    fn counts(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
            && (self.group.start_ts < 0 || now >= self.group.start_ts)
            && (self.group.end_ts < 0 || now <= self.group.end_ts)
    }

    pub fn all_milestones_claimed(&self, state: &mut PlayerState) -> bool {
        self.milestones.keys().all(|index| {
            state.contains(&["activity", FAMILY, &self.id, "history", &index.to_string()])
        })
    }

    fn archive(&self, state: &mut PlayerState, now: i64) -> RuleResult {
        let cutoff = match self.id.as_str() {
            "act4d5" | "act6d8" | "act9d4" | "act1collection" | "act2collection"
            | "act3collection" => 5000,
            "act5collection" | "act6collection" | "act7collection" => 4500,
            _ => 0,
        };
        let path = ["activity", FAMILY, self.id.as_str()];
        if now <= self.reward_end || !state.contains(&path) {
            return Ok(());
        }
        let closed = [FAMILY, "closed", self.id.as_str()];
        if cutoff > 0 && crate::ext::ext_get(state, &closed).is_none() {
            let point_id = self.milestones.values().next().unwrap().point_id.as_str();
            let points = state.get_i64_or_zero(&["activity", FAMILY, &self.id, "point", point_id]);
            if points > cutoff {
                let refund = Refund {
                    name: self.name.clone(),
                    count: (points - cutoff).saturating_mul(20),
                    created_at: self.reward_end.saturating_add(1),
                };
                state.set_value(
                    &["dnExt", FAMILY, "refunds", &self.id],
                    serde_json::to_value(refund)
                        .map_err(|err| RuleError::internal(err.to_string()))?,
                )?;
            }
            crate::ext::ext_set_i64(state, &closed, 1)?;
        }
        state.remove_value_with_delta(&path)?;
        Ok(())
    }

    fn init(&self, state: &mut PlayerState) -> RuleResult {
        let mut points = Map::new();
        for row in self.milestones.values() {
            points.insert(row.point_id.clone(), json!(0));
        }
        let path = ["activity", FAMILY, self.id.as_str()];
        if !state.contains(&path) {
            state.set_value(&path, json!({"point": points, "history": {}}))?;
        } else {
            let history = ["activity", FAMILY, self.id.as_str(), "history"];
            state.set_if_missing(&history, || json!({}))?;
            for (point_id, value) in points {
                let point = ["activity", FAMILY, self.id.as_str(), "point", &point_id];
                state.set_if_missing(&point, || value)?;
            }
        }
        Ok(())
    }
}

pub fn editions(pkg: &Package) -> Arc<Vec<Edition>> {
    pkg.cached_projection(|| {
        let rows = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
            .and_then(|root| root.table("Activity"))
            .and_then(|activity| activity.list("DefaultCollectionData"));
        let mut editions: Vec<_> = dtnext_data::record::key_values(rows)
            .filter_map(|(id, detail)| Edition::load(pkg, id, detail))
            .collect();
        editions.sort_by(|left, right| left.id.cmp(&right.id));
        editions
    })
}

pub fn is_activity(pkg: &Package, id: &str) -> bool {
    editions(pkg).iter().any(|edition| edition.id == id)
}

pub fn active_rlv2_editions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Vec<String> {
    editions(pkg)
        .iter()
        .filter(|edition| {
            edition.counts(now)
                && edition.rewards_open(state, now)
                && edition
                    .missions
                    .iter()
                    .any(|meta| meta.template.starts_with("Rlv2"))
        })
        .map(|edition| edition.id.clone())
        .collect()
}

pub fn needs_refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    editions(pkg).iter().any(|edition| {
        edition.rewards_open(state, now)
            || (now > edition.reward_end && state.contains(&["activity", FAMILY, &edition.id]))
    })
}

pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    for edition in editions(pkg).iter() {
        edition.archive(state, now)?;
        if !edition.rewards_open(state, now) || !group_unlocked(state, &edition.group) {
            continue;
        }
        edition.init(state)?;
        let auto_train = edition.id == "act9d4" && all_operators_maxed(state, pkg);
        for meta in &edition.missions {
            if !available(state, pkg, meta) {
                continue;
            }
            let Some(target) = target(meta) else { continue };
            if auto_train && training_template(meta) {
                let value = saved_value(state, meta).max(0).max(target);
                write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
            } else if !state.contains(&state_path(ACTIVITY_MISSION_TYPE, &meta.id)) {
                write_node(state, meta, MISSION_STATE_ACTIVE, target, 0)?;
            }
        }
    }
    Ok(())
}

pub fn training_template(meta: &MissionDef) -> bool {
    matches!(meta.template.as_str(), "CostGoldPlus" | "UpgradeChar")
}

pub fn all_operators_maxed(state: &mut PlayerState, pkg: &Package) -> bool {
    let mut has_operator = false;
    for (_, char) in state.object_rows(&["troop", "chars"]).into_iter().flatten() {
        let id = some_or!(char.get_str("charId"), return false);
        if crate::special_operator::is_special_operator(pkg, &id) {
            continue;
        }
        let Some(phases) = pkg
            .record(CHARACTER_TABLE, CHARACTER_CONTAINER, &id)
            .and_then(|row| row.list("Phases"))
        else {
            return false;
        };
        let last = some_or!(phases.len().checked_sub(1), return false);
        let max = some_or!(phases.table(last).and_then(|phase| phase.i64("MaxLevel")), return false);
        if char.get_i64("evolvePhase").unwrap_or_default() != last as i64
            || char.get_i64("level").unwrap_or_default() < max
        {
            return false;
        }
        has_operator = true;
    }
    has_operator
}

pub fn historical_daily_point(pkg: &Package, now: i64) -> Option<String> {
    let editions = editions(pkg);
    let edition = editions.iter().find(|edition| {
        matches!(
            edition.id.as_str(),
            "act3d5" | "act4d5" | "act6d8" | "act9d4"
        ) && edition.counts(now)
    })?;
    edition
        .milestones
        .values()
        .next()
        .map(|row| row.point_id.clone())
}

pub fn add_historical_daily_points(point_id: &str, tiers: &mut [(i64, PeriodRewardDef)]) {
    if tiers
        .iter()
        .any(|(_, def)| def.rewards.iter().any(|reward| reward.id == point_id))
    {
        return;
    }
    // 2020 年活动表在累计日常点数 6、10、20 发放 40、50、60 个活动点。
    // 现行组的终档不足 20 时仍在最终档发完，保留每天 150 的活动上限。
    let mut rewards = [(6, 40), (10, 50), (20, 60)].into_iter().peekable();
    let len = tiers.len();
    let mut cumulative = 0i64;
    for (index, (_, def)) in tiers.iter_mut().enumerate() {
        cumulative = cumulative.saturating_add(def.cost);
        while let Some((threshold, count)) = rewards.peek().copied() {
            if cumulative < threshold && index + 1 < len {
                break;
            }
            rewards.next();
            def.rewards
                .push(RewardBundle::new(point_id, count, "ACTIVITY_ITEM"));
        }
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct Refund {
    pub name: String,
    pub count: i64,
    pub created_at: i64,
}

pub fn has_pending_refunds(state: &mut PlayerState) -> bool {
    state.contains(&["dnExt", FAMILY, "refunds"])
}

pub fn take_refunds(state: &mut PlayerState) -> RuleResult<Vec<Refund>> {
    let path = ["dnExt", FAMILY, "refunds"];
    let pending = some_or!(state.get(&path), return Ok(Vec::new()));
    let refunds: BTreeMap<String, Refund> = serde_json::from_value(pending)?;
    state.remove_value(&path)?;
    Ok(refunds.into_values().collect())
}

pub fn target(meta: &MissionDef) -> Option<i64> {
    let index = match meta.template.as_str() {
        "CostAp"
        | "CostGoldPlus"
        | "UpgradeChar"
        | "BuyShopItem"
        | "SendClue"
        | "CompleteStageAnyType"
        | "CompleteStageOrCampaign"
        | "EnemyKillInAnyStage"
        | "StageWithEnemyKill"
        | "CompleteCampaign"
        | "RecoverCharBaseAp"
        | "DeliveryOrder"
        | "ManufactureItem"
        | "StartInfoShare"
        | "GainIntimacy"
        | "Rlv2RecruitChar"
        | "Rlv2PassZone"
        | "Rlv2PerfectBattle"
        | "Rlv2GainItem"
        | "Rlv2PassNodeType" => 1,
        "CompleteMainStage"
        | "CompleteDailyStage"
        | "NormalGacha"
        | "BattleFinishWithChar"
        | "ActEvolveChar"
        | "ActUpgradeChar"
        | "ActUpgradeSkill"
        | "Rlv2FreezeCopper"
        | "Rlv2CreateWithAct"
        | "Rlv2SettleWithAct"
        | "SandboxCrossDay"
        | "SandboxFinishNode"
        | "SandboxBuildItemType"
        | "SandboxFinishRacing"
        | "SandboxCreateHuntRift"
        | "SandboxGainItems" => 2,
        "Rlv2RecruitSpecificChar" | "Rlv2PassEnding" | "Rlv2KillCertainEnemy" => 3,
        _ => return None,
    };
    let value: i64 = param_at(meta, index).parse().ok()?;
    (value > 0).then_some(value)
}

fn available(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) != MISSION_STATE_CLAIMED
        && conditions_met(state, pkg, meta)
}

pub fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    delta: i64,
    accept: impl Fn(&[String]) -> bool,
) -> RuleResult<usize> {
    advance_matching(state, pkg, now, Source::Any, template, delta, |_, meta| accept(&meta.param))
}

pub fn advance_in_activity(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    template: &str,
    delta: i64,
    accept: impl Fn(&[String]) -> bool,
) -> RuleResult<usize> {
    advance_matching(state, pkg, now, Source::Activity(activity_id), template, delta, |_, meta| {
        accept(&meta.param)
    })
}

enum Source<'a> {
    Any,
    Activity(&'a str),
    Training(&'a str),
}

fn advance_matching(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    source: Source<'_>,
    template: &str,
    delta: i64,
    accept: impl Fn(&Edition, &MissionDef) -> bool,
) -> RuleResult<usize> {
    if delta <= 0 {
        return Ok(0);
    }
    let mut touched = 0;
    for edition in editions(pkg).iter().filter(|edition| edition.counts(now)) {
        if matches!(source, Source::Activity(id) if edition.id != id)
            || !edition.rewards_open(state, now) || !group_unlocked(state, &edition.group)
        {
            continue;
        }
        for meta in &edition.missions {
            if meta.template != template
                || !accept(edition, meta)
                || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
                || !available(state, pkg, meta)
            {
                continue;
            }
            let Some(target) = target(meta) else { continue };
            let value = saved_value(state, meta).max(0);
            if value >= target {
                continue;
            }
            if let Source::Training(char_id) = source {
                let seen = [FAMILY, &edition.id, "trained", &meta.id, char_id];
                if crate::ext::ext_get(state, &seen).is_some() {
                    continue;
                }
                crate::ext::ext_set_i64(state, &seen, 1)?;
            }
            let next = value.saturating_add(delta);
            touched += usize::from(write_node(state, meta, MISSION_STATE_ACTIVE, target, next)?);
        }
    }
    Ok(touched)
}

pub enum OperatorEvent {
    Evolve { previous: i64 },
    Level { previous: i64 },
    Skill { previous: i64 },
}

pub fn record_operator(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_inst_id: i64,
    event: OperatorEvent,
) -> RuleResult {
    let leveling = matches!(event, OperatorEvent::Level { .. });
    let (template, previous, field) = match event {
        OperatorEvent::Evolve { previous } => ("ActEvolveChar", previous, "evolvePhase"),
        OperatorEvent::Level { previous } => ("ActUpgradeChar", previous, "level"),
        OperatorEvent::Skill { previous } => ("ActUpgradeSkill", previous, "mainSkillLvl"),
    };
    if !editions(pkg).iter().any(|edition| {
        edition.counts(now) && edition.missions.iter().any(|meta| meta.template == template)
    }) {
        return Ok(());
    }
    let path = ["troop", "chars", &char_inst_id.to_string()];
    let operator = some_or!(state.object_row(&path), return Ok(()));
    let char_id = some_or!(operator.get_str("charId"), return Ok(())).into_owned();
    let Some(rarity) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, &char_id)
        .and_then(|row| row.i64("Rarity"))
    else {
        return Ok(());
    };
    let rarity = rarity + 1;
    let phase = operator.get_i64("evolvePhase").unwrap_or_default();
    let current = operator.get_i64(field).unwrap_or_default();
    advance_matching(state, pkg, now, Source::Training(&char_id), template, 1, |edition, meta| {
        if leveling && phase != int_or(param_at(meta, 4), i64::MAX) {
            return false;
        }
        let required = int_or(param_at(meta, if leveling { 5 } else { 4 }), i64::MAX);
        previous < required && current >= required
            && param_at(meta, 1) == edition.id
            && rarity == int_or(param_at(meta, 3), 0)
    })?;
    Ok(())
}

pub fn grant_points(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<bool>> {
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| {
        edition
            .milestones
            .values()
            .any(|row| row.point_id == reward.id)
    }) else {
        return Ok(None);
    };
    let can_grant = edition.rewards_open(state, now)
        && (reward.item_type == POINT_TYPE
            || edition
                .daily_start
                .is_some_and(|start| (start..=edition.end).contains(&now)))
        && !(edition.automatic && edition.all_milestones_claimed(state));
    if !can_grant {
        return Ok(Some(false));
    }
    edition.init(state)?;
    let path = [
        "activity",
        FAMILY,
        edition.id.as_str(),
        "point",
        reward.id.as_str(),
    ];
    let balance = state
        .get_i64(&path)
        .unwrap_or(0)
        .max(0)
        .saturating_add(reward.count);
    state.set_i64(&path, balance.min(i64::from(i32::MAX)))?;
    Ok(Some(true))
}

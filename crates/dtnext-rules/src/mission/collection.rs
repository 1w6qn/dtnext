use std::collections::BTreeMap;

use super::*;

const FAMILY: &str = "COLLECTION";
const POINT_TYPE: &str = "FLOAT_PARADE";

struct Milestone {
    point_id: String,
    threshold: i64,
    reward: RewardBundle,
}

struct Edition {
    id: String,
    name: String,
    start: i64,
    end: i64,
    reward_end: i64,
    group: GroupDef,
    missions: Vec<MissionDef>,
    milestones: BTreeMap<i64, Milestone>,
    expiries: Value,
    daily_start: Option<i64>,
    automatic: bool,
}

impl Edition {
    fn load(pkg: &Package, id: &str, detail: Record<'_>) -> Option<Self> {
        let basic = pkg.record(ACTIVITY_TABLE, "BasicInfo", id)?;
        if pkg.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?) != Some(FAMILY) {
            return None;
        }
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        if !(0 <= start && start <= end && end <= reward_end) {
            return None;
        }
        let (group, missions) = activity_missions(pkg, id)?;
        let rows = detail.list("Collections")?;
        let milestones: BTreeMap<_, _> = (0..rows.len())
            .filter_map(|i| {
                let row = rows.table(i)?;
                let index = row.i64("Id")?;
                let point_id = row.str("PointId")?;
                let threshold = row.i64("PointCnt")?;
                let item_id = row.str("ItemId")?;
                let item_type = pkg.enum_name(ITEM_TYPE_ENUM, row.i64("ItemType")?)?;
                let count = row.i64("ItemCnt")?;
                (index > 0
                    && threshold > 0
                    && count > 0
                    && !point_id.is_empty()
                    && !item_id.is_empty())
                .then(|| {
                    (
                        index,
                        Milestone {
                            point_id: point_id.to_owned(),
                            threshold,
                            reward: RewardBundle::new(item_id, count, item_type),
                        },
                    )
                })
            })
            .collect();
        if milestones.is_empty() {
            return None;
        }
        let mut expiries = Map::new();
        if let Some(rows) = detail.list("ApSupplyOutOfDateDict") {
            for index in 0..rows.len() {
                if let Some(row) = rows.table(index) {
                    if let (Some(id), Some(expiry)) = (row.str("Key"), row.i64("Value")) {
                        expiries.insert(id.to_owned(), json!(expiry));
                    }
                }
            }
        }
        let config = detail.table("Consts");
        let automatic = config
            .as_ref()
            .and_then(|config| config.bool("IsSimpleMode"))
            .unwrap_or(false);
        let daily_start = config.and_then(|config| {
            (!config.bool("DailyTaskDisabled").unwrap_or(false))
                .then(|| config.i64("DailyTaskStartTime").unwrap_or(0).max(start))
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

    fn rewards_open(&self, state: &mut PlayerState, now: i64) -> bool {
        if !(self.start..=self.reward_end).contains(&now) {
            return false;
        }
        let gate = match self.id.as_str() {
            "act4collection" => "main_01-10",
            "act1collection" | "act2collection" | "act3collection" | "act5collection"
            | "act6collection" | "act7collection" => "main_00-11",
            _ => return true,
        };
        stage_state(state, gate) >= 2
    }

    fn counts(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
            && (self.group.start_ts < 0 || now >= self.group.start_ts)
            && (self.group.end_ts < 0 || now <= self.group.end_ts)
    }

    fn all_milestones_claimed(&self, state: &mut PlayerState) -> bool {
        self.milestones.keys().all(|index| {
            state.contains(&["activity", FAMILY, &self.id, "history", &index.to_string()])
        })
    }

    fn archive(&self, state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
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
            let points = state
                .get_i64(&["activity", FAMILY, &self.id, "point", point_id])
                .unwrap_or(0);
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

    fn init(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        let mut points = Map::new();
        for row in self.milestones.values() {
            points.insert(row.point_id.clone(), json!(0));
        }
        let path = ["activity", FAMILY, self.id.as_str()];
        if !state.contains(&path) {
            state.set_value(&path, json!({"point": points, "history": {}}))?;
        } else {
            let history = ["activity", FAMILY, self.id.as_str(), "history"];
            if !state.contains(&history) {
                state.set_value(&history, json!({}))?;
            }
            for (point_id, value) in points {
                let point = ["activity", FAMILY, self.id.as_str(), "point", &point_id];
                if !state.contains(&point) {
                    state.set_value(&point, value)?;
                }
            }
        }
        Ok(())
    }
}

static EDITIONS: Mutex<Option<(String, Arc<Vec<Edition>>)>> = Mutex::new(None);

fn editions(pkg: &Package) -> Arc<Vec<Edition>> {
    let mut cache = EDITIONS.lock().unwrap();
    if let Some((hash, editions)) = cache.as_ref() {
        if hash == &pkg.content_hash {
            return Arc::clone(editions);
        }
    }
    let rows = pkg
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("DefaultCollectionData"));
    let mut loaded: Vec<_> = rows
        .into_iter()
        .flat_map(|rows| {
            (0..rows.len()).filter_map(move |index| {
                let row = rows.table(index)?;
                Edition::load(pkg, row.str("Key")?, row.table("Value")?)
            })
        })
        .collect();
    loaded.sort_by(|left, right| left.id.cmp(&right.id));
    let loaded = Arc::new(loaded);
    *cache = Some((pkg.content_hash.clone(), Arc::clone(&loaded)));
    loaded
}

pub fn is_activity(pkg: &Package, id: &str) -> bool {
    editions(pkg).iter().any(|edition| edition.id == id)
}

pub(crate) fn active_rlv2_editions(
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

pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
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
                let value = progress(state, meta).max(target);
                write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
            } else if !state.contains(&state_path(ACTIVITY_MISSION_TYPE, &meta.id)) {
                write_node(state, meta, MISSION_STATE_ACTIVE, target, 0)?;
            }
        }
    }
    Ok(())
}

fn training_template(meta: &MissionDef) -> bool {
    matches!(meta.template.as_str(), "CostGoldPlus" | "UpgradeChar")
}

fn all_operators_maxed(state: &mut PlayerState, pkg: &Package) -> bool {
    let mut has_operator = false;
    for key in state.object_keys(&["troop", "chars"]).unwrap_or_default() {
        let Some(char) = state.get(&["troop", "chars", &key]) else {
            return false;
        };
        let Some(id) = char.get("charId").and_then(Value::as_str) else {
            return false;
        };
        if crate::special_operator::is_special_operator(pkg, id) {
            continue;
        }
        let Some(phases) = pkg
            .record(CHARACTER_TABLE, CHARACTER_CONTAINER, id)
            .and_then(|row| row.list("Phases"))
        else {
            return false;
        };
        let Some(last) = phases.len().checked_sub(1) else {
            return false;
        };
        let Some(max) = phases.table(last).and_then(|phase| phase.i64("MaxLevel")) else {
            return false;
        };
        if char["evolvePhase"].as_i64().unwrap_or(0) != last as i64
            || char["level"].as_i64().unwrap_or(0) < max
        {
            return false;
        }
        has_operator = true;
    }
    has_operator
}

pub(super) fn historical_daily_point(pkg: &Package, now: i64) -> Option<String> {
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

pub(super) fn add_historical_daily_points(point_id: &str, tiers: &mut [(i64, PeriodRewardDef)]) {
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

pub fn take_refunds(state: &mut PlayerState) -> Result<Vec<Refund>, RuleError> {
    let path = ["dnExt", FAMILY, "refunds"];
    let Some(pending) = state.get(&path) else {
        return Ok(Vec::new());
    };
    let refunds: BTreeMap<String, Refund> =
        serde_json::from_value(pending).map_err(|err| RuleError::internal(err.to_string()))?;
    state.remove_value(&path)?;
    Ok(refunds.into_values().collect())
}

fn target(meta: &MissionDef) -> Option<i64> {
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

fn progress(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| (*value).max(0))
}

pub(crate) fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    delta: i64,
    accept: impl Fn(&[String]) -> bool,
) -> Result<usize, RuleError> {
    advance_matching(state, pkg, now, None, template, delta, accept)
}

pub(crate) fn advance_in_activity(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    template: &str,
    delta: i64,
    accept: impl Fn(&[String]) -> bool,
) -> Result<usize, RuleError> {
    advance_matching(state, pkg, now, Some(activity_id), template, delta, accept)
}

fn advance_matching(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: Option<&str>,
    template: &str,
    delta: i64,
    accept: impl Fn(&[String]) -> bool,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    let mut touched = 0;
    for edition in editions(pkg)
        .iter()
        .filter(|edition| edition.counts(now) && activity_id.is_none_or(|id| edition.id == id))
    {
        if !edition.rewards_open(state, now) || !group_unlocked(state, &edition.group) {
            continue;
        }
        for meta in &edition.missions {
            if meta.template != template
                || !accept(&meta.param)
                || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
                || !available(state, pkg, meta)
            {
                continue;
            }
            let Some(target) = target(meta) else { continue };
            let value = progress(state, meta);
            if value < target
                && write_node(
                    state,
                    meta,
                    MISSION_STATE_ACTIVE,
                    target,
                    value.saturating_add(delta),
                )?
            {
                touched += 1;
            }
        }
    }
    Ok(touched)
}

pub(crate) enum OperatorEvent {
    Evolve { previous: i64 },
    Level { previous: i64 },
    Skill { previous: i64 },
}

pub(crate) fn record_operator(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_inst_id: i64,
    event: OperatorEvent,
) -> Result<(), RuleError> {
    let editions = editions(pkg);
    if !editions.iter().any(|edition| {
        edition.counts(now)
            && edition.missions.iter().any(|meta| {
                meta.template.starts_with("ActUpgrade") || meta.template == "ActEvolveChar"
            })
    }) {
        return Ok(());
    }
    let instance = char_inst_id.to_string();
    let Some(operator) = state.get(&["troop", "chars", &instance]) else {
        return Ok(());
    };
    let Some(char_id) = operator.get("charId").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(rarity) = pkg
        .record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id)
        .and_then(|row| row.i64("Rarity"))
        .map(|value| value + 1)
    else {
        return Ok(());
    };
    let phase = operator
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let level = operator.get("level").and_then(Value::as_i64).unwrap_or(0);
    let skill = operator
        .get("mainSkillLvl")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    for edition in editions.iter().filter(|edition| edition.counts(now)) {
        if !edition.rewards_open(state, now) || !group_unlocked(state, &edition.group) {
            continue;
        }
        for meta in &edition.missions {
            let crossed = match (&event, meta.template.as_str()) {
                (OperatorEvent::Evolve { previous }, "ActEvolveChar") => {
                    let required = int_or(param_at(meta, 4), i64::MAX);
                    *previous < required && phase >= required
                }
                (OperatorEvent::Level { previous }, "ActUpgradeChar") => {
                    let required = int_or(param_at(meta, 5), i64::MAX);
                    phase == int_or(param_at(meta, 4), i64::MAX)
                        && *previous < required
                        && level >= required
                }
                (OperatorEvent::Skill { previous }, "ActUpgradeSkill") => {
                    let required = int_or(param_at(meta, 4), i64::MAX);
                    *previous < required && skill >= required
                }
                _ => false,
            };
            if !crossed
                || param_at(meta, 1) != edition.id
                || rarity != int_or(param_at(meta, 3), 0)
                || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
                || !available(state, pkg, meta)
            {
                continue;
            }
            let Some(target) = target(meta) else { continue };
            let value = progress(state, meta);
            let seen = [
                FAMILY,
                edition.id.as_str(),
                "trained",
                meta.id.as_str(),
                char_id,
            ];
            if value < target && crate::ext::ext_get(state, &seen).is_none() {
                crate::ext::ext_set_i64(state, &seen, 1)?;
                write_node(state, meta, MISSION_STATE_ACTIVE, target, value + 1)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn grant_points(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<bool>, RuleError> {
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

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let editions = editions(pkg);
    let Some(edition) = editions
        .iter()
        .find(|edition| edition.id == meta.mission_group)
    else {
        return Ok(());
    };
    let Some(target) = target(meta) else {
        return Ok(());
    };
    if !edition.rewards_open(state, now)
        || !group_unlocked(state, &edition.group)
        || !edition.group.mission_ids.contains(&meta.id)
        || state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) != MISSION_STATE_ACTIVE
        || !conditions_met(state, pkg, meta)
        || (edition.automatic && edition.all_milestones_claimed(state))
    {
        return Ok(());
    }
    let mut value = progress(state, meta);
    if edition.id == "act9d4"
        && value < target
        && training_template(meta)
        && all_operators_maxed(state, pkg)
    {
        value = target;
    }
    if value < target {
        return Ok(());
    }
    grant_mission_rewards(
        state,
        pkg,
        now,
        &meta.rewards,
        out,
        ACTIVITY_MISSION_TYPE,
        true,
    )?;
    write_node(state, meta, MISSION_STATE_CLAIMED, target, value)?;
    complete_rewardless_activity_group(state, &edition.id, &edition.group)?;
    out.changed = true;
    Ok(())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| edition.id == activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for id in activity_claim_ids(activity_id, claim, &edition.group, &mut one) {
        if let Some(meta) = edition.missions.iter().find(|meta| meta.id == *id) {
            confirm_mission(state, pkg, now, meta, &mut out)?;
        }
    }
    Ok(out)
}

pub fn claim_milestone(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    index: i64,
) -> Result<Vec<Value>, RuleError> {
    let editions = editions(pkg);
    let Some(edition) = editions.iter().find(|edition| edition.id == activity_id) else {
        return Ok(Vec::new());
    };
    let Some(row) = edition.milestones.get(&index) else {
        return Ok(Vec::new());
    };
    let items = take_milestone(state, pkg, now, edition, index, row)?;
    Ok(items.iter().map(reward_item).collect())
}

pub(super) fn claim_automatic_milestones(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    credited: &[GrantedItem],
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !credited
        .iter()
        .any(|item| matches!(item.ty.as_str(), POINT_TYPE | "ACTIVITY_ITEM"))
    {
        return Ok(());
    }
    for edition in editions(pkg).iter().filter(|edition| edition.automatic) {
        for (&index, row) in &edition.milestones {
            if !credited.iter().any(|item| item.id == row.point_id) {
                continue;
            }
            let granted = take_milestone(state, pkg, now, edition, index, row)?;
            out.reward_items.extend(granted.iter().map(reward_item));
            merge_items(&mut out.items, granted);
        }
    }
    Ok(())
}

fn reward_item(item: &GrantedItem) -> Value {
    json!({"id": item.id, "count": item.count, "type": item.ty, "charGet": null})
}

fn take_milestone(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    edition: &Edition,
    index: i64,
    row: &Milestone,
) -> Result<Vec<GrantedItem>, RuleError> {
    let activity_id = edition.id.as_str();
    let index = index.to_string();
    let history = ["activity", FAMILY, activity_id, "history", &index];
    if !edition.rewards_open(state, now)
        || state.contains(&history)
        || state
            .get_i64(&["activity", FAMILY, activity_id, "point", &row.point_id])
            .unwrap_or(0)
            < row.threshold
    {
        return Ok(Vec::new());
    }
    let rewards = std::slice::from_ref(&row.reward);
    let items = crate::grant::grant_activity_rewards(
        state,
        pkg,
        now,
        activity_id,
        rewards,
        Some(&edition.expiries),
    )?;
    state.set_value(&history, json!({"ts": now.to_string()}))?;
    Ok(items)
}

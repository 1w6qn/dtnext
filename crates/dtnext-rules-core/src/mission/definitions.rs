use crate::some_or;
use super::*;

#[derive(Debug, Clone, Default)]
pub struct MissionDef {
    pub id: String,
    pub ty: String,
    pub template: String,
    pub template_type: String,
    pub param: Vec<String>,
    pub pre_mission_ids: Vec<String>,
    pub unlock_condition: String,
    pub unlock_param: Vec<String>,
    pub mission_group: String,
    pub periodical_point: i64,
    pub have_sub_mission_to_unlock: bool,
    pub count_end_ts: i64,
    pub rewards: Vec<RewardBundle>,
}

#[derive(Debug, Clone, Default)]
pub struct GroupDef {
    pub ty: String,
    pub pre_mission_group: String,
    pub mission_ids: Vec<String>,
    pub rewards: Vec<RewardBundle>,
    pub start_ts: i64,
    pub end_ts: i64,
}

impl GroupDef {
    pub(super) fn from_record(pkg: &Package, rec: &Record<'_>, ty: &str) -> Self {
        Self {
            ty: ty.to_owned(),
            pre_mission_group: rec.str("PreMissionGroup").unwrap_or_default().to_owned(),
            mission_ids: str_list(rec, "MissionIds"),
            rewards: rewards_of(pkg, rec),
            start_ts: rec.i64("StartTs").unwrap_or(-1),
            end_ts: rec.i64("EndTs").unwrap_or(-1),
        }
    }

    pub fn is_open(&self, now: i64) -> bool {
        (self.start_ts <= 0 || now >= self.start_ts)
            && (self.end_ts <= 0 || now <= self.end_ts)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PeriodRewardDef {
    pub is_weekly: bool,
    pub id: String,
    pub cost: i64,
    pub group_id: String,
    pub begin: i64,
    pub end: i64,
    pub rewards: Vec<RewardBundle>,
}

pub(super) fn mission_type<'a>(pkg: &'a Package, rec: &Record<'_>) -> &'a str {
    pkg.enum_name(MISSION_TYPE_ENUM, rec.i64_or_zero("Type")).unwrap_or("NONE")
}

pub fn rewards_of(pkg: &Package, rec: &Record<'_>) -> Vec<RewardBundle> {
    rec.records("Rewards")
        .filter_map(|item| {
            let id = item.nonempty_str("Id")?;
            let count = item.i64("Count").filter(|&count| count > 0)?;
            let ty = pkg.enum_name(ITEM_TYPE_ENUM, item.i64_or_zero("Type")).unwrap_or("NONE");
            Some(RewardBundle::new(id, count, ty))
        })
        .collect()
}

pub fn meta_of(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    match pkg.record(MISSION_TABLE, "Missions", mission_id) {
        Some(rec) => Some(meta_from_record(pkg, mission_id, &rec, None)),
        None => act3d0_daily::mission(mission_id),
    }
}

pub fn meta_from_record(
    pkg: &Package,
    mission_id: &str,
    rec: &Record<'_>,
    bucket: Option<&str>,
) -> MissionDef {
    MissionDef {
        id: mission_id.to_string(),
        ty: bucket.unwrap_or_else(|| mission_type(pkg, rec)).to_owned(),
        template: rec.str("Template").unwrap_or("").to_string(),
        template_type: rec.str("TemplateType").unwrap_or("").to_string(),
        param: str_list(rec, "Param"),
        pre_mission_ids: str_list(rec, "PreMissionIds"),
        unlock_condition: rec.str("UnlockCondition").unwrap_or("").to_string(),
        unlock_param: str_list(rec, "UnlockParam"),
        mission_group: rec.str("MissionGroup").unwrap_or("").to_string(),
        periodical_point: rec.i64_or_zero("PeriodicalPoint"),
        have_sub_mission_to_unlock: rec.bool("HaveSubMissionToUnlock").unwrap_or(false),
        count_end_ts: rec.i64("CountEndTs").unwrap_or(-1),
        rewards: Vec::new(),
    }
}

pub fn load_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let rec = some_or!(pkg.record(MISSION_TABLE, "Missions", mission_id), return act3d0_daily::mission(mission_id));
    let mut meta = meta_from_record(pkg, mission_id, &rec, None);
    meta.rewards = rewards_of(pkg, &rec);
    Some(meta)
}

pub fn load_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let rec = some_or!(pkg.record(MISSION_TABLE, "MissionGroups", group_id), return act3d0_daily::group(group_id));
    Some(GroupDef::from_record(pkg, &rec, mission_type(pkg, &rec)))
}

impl PeriodRewardDef {
    fn from_record(pkg: &Package, rec: &Record<'_>, id: String, is_weekly: bool) -> Self {
        Self {
            id,
            is_weekly,
            cost: rec.i64_or_zero("PeriodicalPointCost"),
            group_id: rec.str("GroupId").unwrap_or_default().to_owned(),
            begin: rec.i64_or_zero("BeginTime"),
            end: rec.i64_or_zero("EndTime"),
            rewards: rewards_of(pkg, rec),
        }
    }
}

pub fn load_period_reward(pkg: &Package, reward_id: &str) -> Option<PeriodRewardDef> {
    if let Some(rec) = pkg.record(MISSION_TABLE, "PeriodicalRewards", reward_id) {
        return Some(PeriodRewardDef::from_record(pkg, &rec, reward_id.to_owned(), false));
    }
    if let Some((_, def)) = act3d0_daily::rewards().find(|(_, def)| def.id == reward_id) {
        return Some(def);
    }
    let rec = pkg.record(MISSION_TABLE, "WeeklyRewards", reward_id)?;
    Some(PeriodRewardDef::from_record(pkg, &rec, reward_id.to_owned(), true))
}

/// Period 以周一为 1，任务组和奖励组使用不同的 ID。
fn daily_period_groups(pkg: &Package, now: i64) -> Option<(&str, &str)> {
    if act3d0_daily::in_period(now) {
        return Some((act3d0_daily::GROUP, act3d0_daily::REWARD_GROUP));
    }
    let root = pkg.root_record(MISSION_TABLE, "clz_Torappu_MissionTable")?;
    // 星期与任务重置共用 04:00 游戏日；午夜到 04:00 仍属于前一日，不能提前切周末组。
    let weekday = weekday_from_game_day(game_day_key(now));
    let mut next_period = None;
    for period in root.records("DailyMissionPeriodInfo") {
        let start = period.i64_or_zero("StartTime");
        let end = period.i64_or_zero("EndTime");
        if (start..=end).contains(&now) {
            if let Some(groups) = daily_groups_for_weekday(period, weekday) {
                return Some(groups);
            }
        } else if now < start && next_period.as_ref().is_none_or(|(next, _)| start < *next) {
            next_period = Some((start, period));
        }
    }
    let (_, period) = next_period?;
    collection::historical_daily_point(pkg, now)?;
    daily_groups_for_weekday(period, weekday)
}

fn daily_groups_for_weekday(period: Record<'_>, weekday: i64) -> Option<(&str, &str)> {
    let entry = period.records("PeriodList").find(|entry| {
        entry.list("Period").is_some_and(|days| {
            (0..days.len()).any(|index| days.i64(index) == Some(weekday))
        })
    })?;
    Some((
        entry.str("MissionGroupId").unwrap_or_default(),
        entry.str("RewardGroupId").unwrap_or_default(),
    ))
}

pub fn daily_mission_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).map(|(mission, _)| mission.to_owned()).unwrap_or_default()
}

pub fn daily_reward_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).map(|(_, reward)| reward.to_owned()).unwrap_or_default()
}

/// 历史窗口可能重叠，按生效时间取最新组，同一时刻取索引中第一组。
pub fn weekly_reward_group(pkg: &Package, now: i64) -> String {
    pkg.keys(MISSION_TABLE, "WeeklyRewards")
        .into_iter()
        .flatten()
        .filter_map(|key| {
            let rec = pkg.record(MISSION_TABLE, "WeeklyRewards", &key)?;
            let begin = rec.i64_or_zero("BeginTime");
            let end = rec.i64_or_zero("EndTime");
            (begin..=end).contains(&now).then_some((begin, rec.str("GroupId")?))
        })
        .min_by_key(|(begin, _)| std::cmp::Reverse(*begin))
        .map(|(_, group)| group.to_owned())
        .unwrap_or_default()
}

pub struct RewardPeriod {
    pub bucket: &'static str,
    pub point_field: &'static str,
    pub group: String,
}

impl RewardPeriod {
    pub fn current(pkg: &Package, now: i64, is_weekly: bool) -> Self {
        let (bucket, point_field, group) = if is_weekly {
            ("WEEKLY", "weeklyPoint", weekly_reward_group(pkg, now))
        } else {
            ("DAILY", "dailyPoint", daily_reward_group(pkg, now))
        };
        Self { bucket, point_field, group }
    }

    /// 单领与自动兑换共用当期档位内容，旧组的奖励 ID 不能在新周期重复兑换。
    pub fn for_reward(pkg: &Package, now: i64, reward_id: &str) -> Option<(Self, PeriodRewardDef)> {
        let mut reward = load_period_reward(pkg, reward_id)?;
        let period = Self::current(pkg, now, reward.is_weekly);
        if period.group.is_empty() || reward.group_id != period.group {
            return None;
        }
        if !reward.is_weekly && collection::historical_daily_point(pkg, now).is_some() {
            if let Some((_, current)) = period_rewards_for_group(pkg, false, &period.group, now)
                .into_iter().find(|(_, def)| def.id == reward_id)
            {
                reward.rewards = current.rewards;
            }
        }
        Some((period, reward))
    }

    pub fn balance(&self) -> [&'static str; 3] {
        ["mission", "missionRewards", self.point_field]
    }
}

/// 新周期首次领取时存档可能没有当前组的键，自动兑换须以内容表为准。
pub fn period_rewards_for_group(
    pkg: &Package,
    is_weekly: bool,
    group: &str,
    now: i64,
) -> Vec<(i64, PeriodRewardDef)> {
    let container = if is_weekly {
        "WeeklyRewards"
    } else {
        "PeriodicalRewards"
    };
    let mut out = Vec::new();
    for key in pkg.keys(MISSION_TABLE, container).unwrap_or_default() {
        let rec = some_or!(pkg.record(MISSION_TABLE, container, &key), continue);
        if !group.is_empty() && rec.str("GroupId") != Some(group) {
            continue;
        }
        let def = PeriodRewardDef::from_record(pkg, &rec, key, is_weekly);
        if group.is_empty() && is_weekly && !(def.begin..=def.end).contains(&now) {
            continue;
        }
        let sort = rec.i64_or_zero("SortIndex");
        out.push((sort, def));
    }
    if !is_weekly && group == act3d0_daily::REWARD_GROUP {
        out.extend(act3d0_daily::rewards().filter(|(_, def)| {
            pkg.record(MISSION_TABLE, container, &def.id).is_none()
        }));
    }
    out.sort_by_key(|(sort, _)| *sort);
    if !is_weekly {
        if let Some(point_id) = collection::historical_daily_point(pkg, now) {
            collection::add_historical_daily_points(&point_id, &mut out);
        }
    }
    out
}

pub fn param_at(meta: &MissionDef, index: usize) -> &str {
    meta.param.get(index).map(String::as_str).unwrap_or("")
}

/// 目标参数位经官服存档核对。sub_163 的目标是 2 间宿舍，5000 是舒适度门槛。
pub fn target_of(meta: &MissionDef) -> i64 {
    let param = |index: usize| -> i64 { int_or(param_at(meta, index), 0) };
    let branch = param_at(meta, 0);
    let target = match meta.template.as_str() {
        // 通关指定关卡：分支 0 与 2 的次数在 Param[2]；分支 3（演习）/4（突袭）在 Param[1]。
        "CompleteStage" => match branch {
            "3" | "4" => param(1),
            _ => param(2),
        },
        // 「任意一关达成即完成」：Param[2] 是星数门槛，target 恒 1。
        "CompleteAnyStage" => 1,
        "CompleteMainStage" | "CompleteStageAct" | "EnemyKill" | "BattleWithEnemyKill"
        | "StageWithAssistChar" | "NormalGacha" | "SquadFormation" | "CostETStageItem"
        | "Rlv2ShopRecycle" => param(2),
        "CompleteStageAnyType"
        | "EnemyKillInAnyStage"
        | "CompleteCampaign"
        | "StageWithReplay"
        | "TakeOverReplay"
        | "CostAp"
        | "Rlv2SettleGame" => param(1),
        "StageWithEnemyKill" => {
            if param_at(meta, 1).contains('_') {
                param(2)
            } else {
                param(1)
            }
        }
        // 专精分支 1 是「等级达到即完成 1 次」，target 恒 1。
        "UpgradeSpecialization" if branch == "1" => 1,
        "Rlv2PassZoneSpec" | "Rlv2CandleTimes" | "Rlv2SpZoneSteps" | "Rlv2MeetBandit"
        | "Rlv2MoveCostAp" => param(4),
        "Rlv2PassNodeSpec" => param(5),
        "HasEquipment" | "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt" | "Rlv2RecruitSpecificChar"
        | "Rlv2UpgradeSpecificChar" => param(3),
        "Rlv2StageSimpleEventMore" => param(6),
        "Rlv2GainItem" if branch == "1" => param(1),
        "Rlv2SettleGameTimes" | "GainTeamChar" => 1,
        "Act3d0GainPoint"
        | "Act3d0Gacha"
        | "BuyShopItem"
        | "DeliveryOrder"
        | "ManufactureItem"
        | "WorkshopSynthesis"
        | "RecoverCharBaseAp"
        | "VisitBuilding"
        | "GainIntimacy"
        | "ReceiveSocialPoint"
        | "UpgradeChar"
        | "UpgradeSkill"
        | "EvolveChar"
        | "CharIntimacy"
        | "HasChar"
        | "HasRoom"
        | "DiyComfort"
        | "SetAssistCharList"
        | "BoostPotential"
        | "UpgradePlayer"
        | "UpgradeSpecialization"
        | "AccelerateOrder"
        | "CompleteBreakReward"
        | "EditBusinessCard"
        | "ChangeSquadName"
        | "SetBuildingAssist"
        | "WorkshopExBonus"
        | "SendClue"
        | "StartInfoShare"
        | "BoostNormalGacha" => param(1),
        _ => 1,
    };
    target.max(1)
}

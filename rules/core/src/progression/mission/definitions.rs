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
    pub(super) fn from_record(pkg: &Package, rec: &Record<'_>, ty: &str) -> Option<Self> {
        Some(Self {
            ty: ty.to_owned(),
            pre_mission_group: rec.str("PreMissionGroup").unwrap_or_default().to_owned(),
            mission_ids: str_list(rec, "MissionIds"),
            rewards: rewards_of(pkg, rec).ok()?,
            start_ts: rec.i64("StartTs")?,
            end_ts: rec.i64("EndTs")?,
        })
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
    pub rewards: Vec<RewardBundle>,
}

pub(super) fn mission_type<'a>(rec: &Record<'a>) -> Option<&'a str> {
    rec.enum_name("Type", MISSION_TYPE_ENUM)
}

pub(super) fn rewards_of(pkg: &Package, rec: &Record<'_>) -> RuleResult<Vec<RewardBundle>> {
    let rows = rec.table_list_or_empty("Rewards").or_internal("任务奖励列表无效")?;
    let mut rewards = RewardBundle::from_list(pkg, rows)?;
    rewards.retain(|item| item.count > 0);
    Ok(rewards)
}

pub fn meta_of(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let row = pkg.mission(mission_id)?;
    meta_from_record(mission_id, &row, None)
}

pub fn meta_from_record(
    mission_id: &str,
    rec: &Record<'_>,
    bucket: Option<&str>,
) -> Option<MissionDef> {
    Some(MissionDef {
        id: mission_id.to_string(),
        ty: bucket.or_else(|| mission_type(rec))?.to_owned(),
        template: rec.str("Template").unwrap_or("").to_string(),
        template_type: rec.str("TemplateType").unwrap_or("").to_string(),
        param: str_list(rec, "Param"),
        pre_mission_ids: str_list(rec, "PreMissionIds"),
        unlock_condition: rec.str("UnlockCondition").unwrap_or("").to_string(),
        unlock_param: str_list(rec, "UnlockParam"),
        mission_group: rec.str("MissionGroup").unwrap_or("").to_string(),
        periodical_point: rec.i64("PeriodicalPoint")?,
        have_sub_mission_to_unlock: rec.bool("HaveSubMissionToUnlock")?,
        // 2.4.01 的任务声明还没有独立统计截止时间，任务随所属组关闭。
        count_end_ts: if rec.class().field("CountEndTs").is_some() {
            rec.i64("CountEndTs")?
        } else {
            -1
        },
        rewards: Vec::new(),
    })
}

pub fn load_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let rec = pkg.mission(mission_id)?;
    let mut meta = meta_from_record(mission_id, &rec, None)?;
    meta.rewards = rewards_of(pkg, &rec).ok()?;
    Some(meta)
}

pub fn load_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let rec = pkg.record(MISSION_TABLE, "MissionGroups", group_id)?;
    GroupDef::from_record(pkg, &rec, mission_type(&rec)?)
}

impl PeriodRewardDef {
    fn from_record(pkg: &Package, rec: &Record<'_>, id: String, is_weekly: bool) -> RuleResult<Self> {
        Ok(Self {
            id,
            is_weekly,
            cost: rec.require_i64("PeriodicalPointCost")?,
            group_id: rec.require_str("GroupId")?.to_owned(),
            rewards: rewards_of(pkg, rec)?,
        })
    }
}

pub fn load_period_reward(pkg: &Package, reward_id: &str) -> Option<PeriodRewardDef> {
    if let Some(rec) = pkg.record(MISSION_TABLE, "PeriodicalRewards", reward_id) {
        return PeriodRewardDef::from_record(pkg, &rec, reward_id.to_owned(), false).ok();
    }
    let rec = pkg.record(MISSION_TABLE, "WeeklyRewards", reward_id)?;
    PeriodRewardDef::from_record(pkg, &rec, reward_id.to_owned(), true).ok()
}

/// Period 以周一为 1，任务组和奖励组使用不同的 ID。
fn daily_period_groups(pkg: &Package, now: i64) -> Option<(&str, &str)> {
    let root = pkg.root(MISSION_TABLE)?;
    // 星期与任务重置共用 04:00 游戏日；午夜到 04:00 仍属于前一日，不能提前切周末组。
    let weekday = weekday_from_game_day(game_day_key(now));
    root.records("DailyMissionPeriodInfo")
        .find_map(|period| {
            let window = period.i64("StartTime")?..=period.i64("EndTime")?;
            window.contains(&now).then(|| daily_groups_for_weekday(period, weekday))?
        })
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
    pkg.records(MISSION_TABLE, "WeeklyRewards")
        .filter_map(|(_, rec)| {
            let begin = rec.i64("BeginTime")?;
            let end = rec.i64("EndTime")?;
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
        let reward = load_period_reward(pkg, reward_id)?;
        let period = Self::current(pkg, now, reward.is_weekly);
        if period.group.is_empty() || reward.group_id != period.group {
            return None;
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
    _now: i64,
) -> RuleResult<Vec<(i64, PeriodRewardDef)>> {
    if group.is_empty() { return Ok(Vec::new()); }
    let container = if is_weekly {
        "WeeklyRewards"
    } else {
        "PeriodicalRewards"
    };
    let mut out = Vec::new();
    for (key, rec) in pkg.records(MISSION_TABLE, container) {
        if rec.str("GroupId") != Some(group) {
            continue;
        }
        let def = PeriodRewardDef::from_record(pkg, &rec, key.to_owned(), is_weekly)?;
        let sort = rec.require_i64("SortIndex")?;
        out.push((sort, def));
    }
    out.sort_by_key(|(sort, _)| *sort);
    Ok(out)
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
        "CompleteMainStage" if branch == "1" => 1,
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
        // 等级是达标条件，进度记录是否已有干员满足该条件。
        "UpgradeSkill" | "UpgradeSpecialization" if branch == "1" => 1,
        "Rlv2PassZoneSpec" | "Rlv2CandleTimes" | "Rlv2SpZoneSteps" | "Rlv2MeetBandit"
        | "Rlv2MoveCostAp" => param(4),
        "Rlv2PassNodeSpec" => param(5),
        "HasEquipment" | "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt" | "Rlv2RecruitSpecificChar"
        | "Rlv2UpgradeSpecificChar" => param(3),
        "Rlv2StageSimpleEventMore" => param(6),
        "Rlv2GainItem" if branch == "1" => param(1),
        "Rlv2SettleGameTimes" | "GainTeamChar" => param(1),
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

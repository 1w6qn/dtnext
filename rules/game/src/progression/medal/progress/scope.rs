use super::*;
use activity_medals::ActivityScope;

pub fn settle_event_counter_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
) -> RuleResult<Vec<String>> {
    if template.is_empty() {
        return Ok(Vec::new());
    }
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::CounterTemplate(template))?.finished_ids)
}

/// 助战完成事件只结算当前模板与当前赛季，不能顺带回算其它赛季的助战章。
pub fn settle_crisis_v1_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season_id: &str,
) -> RuleResult {
    if !season_id.is_empty() {
        refresh_medals_inner(state, pkg, now, MedalScope::CrisisV1(season_id))?.enqueue(state)?;
    }
    Ok(())
}

pub fn settle_crisis_v2_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season_id: &str,
) -> RuleResult {
    refresh_medals_inner(state, pkg, now, MedalScope::CrisisV2(season_id))?.enqueue(state)
}

pub fn settle_activity_coin_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    shop_id: &str,
) -> RuleResult<Vec<String>> {
    if shop_id.is_empty() {
        return Ok(Vec::new());
    }
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Shop(shop_id)))?.finished_ids)
}

#[derive(Clone, Copy)]
pub(super) enum MedalScope<'a> {
    All,
    StoryGroup(&'a str),
    RecalRuneStage { season: &'a str, stage: &'a str },
    CounterTemplate(&'a str),
    CrisisV1(&'a str),
    CrisisV2(&'a str),
    Activity(ActivityScope<'a>),
    Ids(&'a [&'a str]),
    Rlv2(&'a str),
    Sandbox(&'a str),
}

impl MedalScope<'_> {
    pub(super) fn is_full(self) -> bool {
        matches!(self, Self::All)
    }

    pub(super) fn needs_baselines(self) -> bool {
        if let Self::Activity(scope) = self {
            return scope.needs_baselines();
        }
        !matches!(
            self,
            Self::StoryGroup(_)
                | Self::RecalRuneStage { .. }
                | Self::Ids(_)
        )
    }

    pub(super) fn includes(
        self,
        pkg: &Package,
        def: &MedalDef,
        consumption: &activity_consumption::Targets,
    ) -> bool {
        let template = def.template.as_str();
        let first = def.params.first().map(String::as_str);
        match self {
            Self::All => true,
            Self::StoryGroup(group) => template == "UnlockStoryGroup" && first == Some(group),
            Self::RecalRuneStage { season, stage } => {
                template == "RecalRuneStageScoreSome" && first == Some(season)
                    && def.params.get(1).is_some_and(|id| id == stage)
            }
            Self::Ids(ids) => ids.contains(&def.id.as_str()),
            Self::Activity(scope) => scope.includes(pkg, def, consumption),
            Self::CounterTemplate(name) => template == name && def.counter.is_some(),
            Self::CrisisV1(season) => first == Some(season) && matches!(template,
                "CrisisStageScoreSome" | "CrisisStageScoreBeforeTime" | "CrisisTaskSome"
                | "CrisisUnlockPermRuneSome" | "CrisisTempClearSome" | "CrisisUseAssist"),
            Self::CrisisV2(season) => first == Some(season) && matches!(template,
                "CrisisV2NodeSome" | "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" | "CrisisV2UseAssist"),
            Self::Rlv2(theme) => first == Some(theme),
            Self::Sandbox(topic) => first == Some(topic)
                && (template.starts_with("Sbv2") || template.starts_with("Sbv3")),
        }
    }
}

pub(crate) fn settle_sandbox_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, topic: &str,
) -> RuleResult {
    refresh_medals_inner(state, pkg, now, MedalScope::Sandbox(topic))?.enqueue(state)
}

/// 仅在非预设探索结算时消费一次局内事件，按当前主题的勋章表选择目标。
pub(crate) fn settle_rlv2_action_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, run: &dtnext_rules_rlv2::Settlement<'_>,
) -> RuleResult {
    let defs = medal_defs(pkg, now);
    let scope = MedalScope::Rlv2(run.theme);
    let ordinary = matches!(run.mode, "NORMAL" | "MONTH_TEAM");
    let mut recorded = HashSet::new();
    for def in &defs.rows {
        if def.params.first().is_none_or(|theme| theme != run.theme) {
            continue;
        }
        let Some(counter) = &def.counter else { continue };
        if !recorded.insert(&counter.key) {
            continue;
        }
        let count = |state: &mut PlayerState, field: &str| {
            ext::ext_get_i64(state, &["rlv2", "run", field]).unwrap_or(0)
        };
        let delta = match def.template.as_str() {
            "Rlv2CopperDraw" => count(state, "copperDraws"),
            "Rlv2TotemResonance" => count(state, "totemResonance"),
            "Rlv2CompleteNodeMission" => count(state, "nodeMissions"),
            _ if !ordinary => continue,
            "PermUpgrade" => rlv2::rogue_4_run_count(state, "permUpgrade"),
            "UseAlchemy" => rlv2::rogue_4_run_count(state, "alchemy"),
            "Rlv2Recruit" => count(state, "hiredChars"),
            "Rlv2PassZone" => {
                let Some(zone) = def.params.get(1) else { continue };
                ext::ext_get_i64(state, &["rlv2", "run", "clearedZones", zone]).unwrap_or(0)
            }
            "Rlv2FinishBattleWithSpecChar" => count(state, "specCharWins"),
            "Rlv2PassNode" => run.record["cntArrivedNode"].i64_or_zero()
                .saturating_sub(run.record["cntArrivedNodeType"]["NONE"].i64_or_zero()),
            "Rlv2PassNodeStrict" => count(state, "visitedNodes"),
            "Rlv2SpecialZoneEnter" => count(state, "skyEntries"),
            "Rlv2MoveByScrap" => count(state, "scrapMoves"),
            "Rlv2GainCapsule" => run.record["capsuleList"].array_items().count() as i64,
            _ => continue,
        };
        bump_counter(state, &counter.key, delta)?;
    }
    refresh_with_defs(state, pkg, now, scope, &defs, None)?.enqueue(state)
}

pub(crate) fn record_recruit_medals(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<Vec<String>> {
    record_recruit(state)?;
    settle_event_counter_medals(state, pkg, now, counters::RECRUIT_COUNT)
}

/// 没有内容包时仍记入实际消耗，勋章留待后续刷新。
pub(crate) fn record_shop_spend_medals(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    now: i64,
    shop_id: &str,
    cost: i64,
) -> RuleResult<Vec<String>> {
    record_activity_coin(state, shop_id, cost)?;
    match pkg {
        Some(pkg) if cost > 0 => settle_activity_coin_medals(state, pkg, now, shop_id),
        _ => Ok(Vec::new()),
    }
}

fn with_advanced<'a>(pkg: &'a Package, ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut all: Vec<_> = ids.collect();
    // 仅展开原始列表一层，进阶章统一排在基础章之后。
    for i in 0..all.len() {
        if let Some(variant) = pkg.medal(all[i])
            .and_then(|row| row.nonempty_str("AdvancedMedal"))
        {
            all.push(variant);
        }
    }
    all
}

pub(crate) fn settle_claim_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity: &str,
) -> RuleResult {
    let defs = medal_defs(pkg, now);
    let ids: Vec<_> = defs.iter().filter(|def| {
        matches!(def.template.as_str(),
            "MissionCompleteSome" | "AutoChessMissionsSome" | "GotCharsBeforeTime"
            | "GotItemBeforeTime" | activity_medals::MILESTONE_POINT)
            && defs.groups.activities.get(&def.id).is_some_and(|ids| ids.contains(activity))
    }).map(|def| def.id.as_str()).collect();
    if ids.is_empty() {
        return Ok(());
    }
    refresh_with_defs(state, pkg, now, MedalScope::Ids(&ids), &defs, None)?.enqueue(state)
}

pub(crate) fn settle_ungrouped_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult<Vec<String>> {
    let list = pkg.activity_info(activity_id)
        .and_then(|record| record.list("UngroupedMedalIds"));
    let ids = with_advanced(pkg, dtnext_data::record::strings(list));
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
}

pub(crate) fn settle_medal_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group: Option<&str>,
) -> RuleResult<Vec<String>> {
    let Some(members) = group.and_then(|id| crate::social_ops::medal_group_medals(pkg, id)) else {
        return Ok(Vec::new());
    };
    let ids = with_advanced(pkg, members.iter().map(String::as_str));
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
}

pub(crate) fn settle_recal_rune_stage_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season: &str,
    stage: &str,
) -> RuleResult {
    refresh_medals_inner(state, pkg, now, MedalScope::RecalRuneStage { season, stage })?.enqueue(state)
}

pub(crate) fn settle_activity_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    scope: ActivityScope<'_>,
) -> RuleResult {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(scope))?.enqueue(state)
}

/// 剧情解锁事件只结算该组及其集齐章，不补发其它模板。
pub fn settle_story_group_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> RuleResult<MedalRefresh> {
    if group_id.is_empty() {
        return Ok(MedalRefresh::default());
    }
    refresh_medals_inner(state, pkg, now, MedalScope::StoryGroup(group_id))
}

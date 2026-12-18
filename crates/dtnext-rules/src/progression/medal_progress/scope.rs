//! 按事件选择本轮参与结算的勋章。

use super::*;
use activity_medals::ActivityScope;

/// 同一事件内结算指定累计模板及其集齐章，只返回需要推送的勋章 id。
pub fn settle_event_counter_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
) -> Result<Vec<String>, RuleError> {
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
) -> Result<(), RuleError> {
    if !season_id.is_empty() {
        refresh_medals_inner(state, pkg, now, MedalScope::CrisisV1(season_id))?;
    }
    Ok(())
}

pub fn settle_crisis_v2_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season_id: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::CrisisV2(season_id))?;
    Ok(())
}

/// 购买事件只结算由官方 BasicInfo.TemplateShopId 精确指向当前商店的活动消费章。
pub fn settle_activity_coin_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    shop_id: &str,
) -> Result<Vec<String>, RuleError> {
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
    Rl04Progress,
    Rl02Progress,
    Rl06Ending,
    Rlv2ActionProgress { theme: &'a str, templates: &'a [&'static str] },
    SandboxV2(&'a str),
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
                | Self::Rl06Ending
                | Self::Rl02Progress
        )
    }

    pub(super) fn includes(
        self,
        pkg: &Package,
        def: &MedalDef,
        consumption: &activity_consumption::Targets,
    ) -> bool {
        match self {
            Self::All => true,
            Self::StoryGroup(group) => {
                def.template == "UnlockStoryGroup"
                    && def.params.first().map(String::as_str) == Some(group)
            }
            Self::RecalRuneStage { season, stage } => {
                def.template == "RecalRuneStageScoreSome"
                    && def.params.first().map(String::as_str) == Some(season)
                    && def.params.get(1).map(String::as_str) == Some(stage)
            }
            Self::Ids(ids) => ids.contains(&def.id.as_str()),
            Self::Activity(scope) => scope.includes(pkg, def, consumption),
            Self::CounterTemplate(template) => {
                def.template == template && def.counter_key.is_some()
            }
            Self::CrisisV1(season_id) => {
                matches!(def.template.as_str(), "CrisisStageScoreSome" | "CrisisStageScoreBeforeTime"
                    | "CrisisTaskSome" | "CrisisUnlockPermRuneSome" | "CrisisTempClearSome" | "CrisisUseAssist")
                    && def.params.first().is_some_and(|id| id == season_id)
            }
            Self::CrisisV2(season_id) => {
                matches!(def.template.as_str(), "CrisisV2NodeSome" | "CrisisV2DimScoreTotal"
                    | "CrisisV2DimScoreSome" | "CrisisV2UseAssist")
                    && def.params.first().is_some_and(|id| id == season_id)
            }
            Self::Rl04Progress => def.params.first().is_some_and(|theme| theme == "rogue_4"),
            Self::Rl02Progress => def.params.first().is_some_and(|theme| theme == "rogue_2"),
            Self::Rl06Ending => {
                matches!(def.template.as_str(), "Rlv2EndingCollect" | "Rlv2EndingWithModeGrade")
                    && def.params.first().is_some_and(|theme| theme == "rogue_6")
            }
            Self::Rlv2ActionProgress { theme, templates } => {
                def.counter_key.is_some()
                    && def.params.first().map(String::as_str) == Some(theme)
                    && templates.contains(&def.template.as_str())
            }
            Self::SandboxV2(topic) => def.template.starts_with("Sbv2")
                && def.params.first().is_some_and(|id| id == topic),
        }
    }
}

pub(crate) fn settle_sandbox_v2_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, topic: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::SandboxV2(topic))?;
    Ok(())
}

pub(crate) fn settle_rl04_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, record: &Value,
) -> Result<(), RuleError> {
    let count = |key: &str| record[key].as_i64().unwrap_or(0);
    let passed_nodes = count("cntArrivedNode").saturating_sub(record["cntArrivedNodeType"]["NONE"].as_i64().unwrap_or(0));
    let fixed_chars = record["troopChars"].as_array().into_iter().flatten()
        .filter(|character| character["type"].as_str() == Some("MONTHLY")).count() as i64;
    let counters = [
        ("PermUpgrade", rlv2::sarkaz_run_count(state, "permUpgrade")),
        ("UseAlchemy", rlv2::sarkaz_run_count(state, "alchemy")),
        ("Rlv2Recruit", count("cntRecruitChar").saturating_sub(fixed_chars)),
        ("Rlv2PassZone", rlv2::sarkaz_run_count(state, "passedZone3")),
        ("Rlv2FinishBattleWithSpecChar", rlv2::sarkaz_run_count(state, "tinmanWins")),
        ("Rlv2PassNode", passed_nodes),
    ];
    for (template, delta) in counters {
        bump_counter(state, &format!("{template}|rogue_4"), delta);
    }
    refresh_medals_inner(state, pkg, now, MedalScope::Rl04Progress)?;
    Ok(())
}

/// 当前局完成唯一一次结算时，才把真实事件累积到账号；同步不重复消费局内计数。
pub(crate) fn settle_rlv2_action_medals(
    state: &mut PlayerState, pkg: &Package, now: i64, theme: &str, mode: &str, record: &Value,
) -> Result<(), RuleError> {
    let normal_or_month_team = matches!(mode, "NORMAL" | "MONTH_TEAM");
    let count = |state: &mut PlayerState, key: &str| {
        ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
    };
    let counters = match theme {
        "rogue_5" => [
            Some(("Rlv2CopperDraw", count(state, "copperDraws"))),
            normal_or_month_team.then(|| ("Rlv2SpecialZoneEnter", count(state, "skyEntries"))),
        ],
        "rogue_6" if normal_or_month_team => [
            Some(("Rlv2MoveByScrap", count(state, "scrapMoves"))), None,
        ],
        "rogue_3" => [Some(("Rlv2TotemResonance", count(state, "totemResonance"))), None],
        "rogue_1" if normal_or_month_team => [
            Some(("Rlv2GainCapsule", record["capsuleList"].as_array().map_or(0, |capsules| capsules.len() as i64))),
            None,
        ],
        _ => return Ok(()),
    };
    let mut templates = Vec::new();
    for (template, delta) in counters.into_iter().flatten().filter(|&(_, delta)| delta > 0) {
        bump_counter(state, &format!("{template}|{theme}"), delta);
        templates.push(template);
    }
    if !templates.is_empty() {
        refresh_medals_inner(state, pkg, now, MedalScope::Rlv2ActionProgress {
            theme,
            templates: &templates,
        })?;
    }
    Ok(())
}

pub(crate) fn settle_rl02_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Rl02Progress)?;
    Ok(())
}

pub(crate) fn settle_rl06_ending_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Rl06Ending)?;
    Ok(())
}

impl crate::medal_events::MedalEvents for PlayerState {
    fn record_recruit_medals(&mut self, pkg: &Package, now: i64) -> Result<Vec<String>, RuleError> {
        record_recruit(self);
        settle_event_counter_medals(self, pkg, now, counters::RECRUIT_COUNT)
    }

    fn record_shop_spend_medals(
        &mut self,
        pkg: Option<&Package>,
        now: i64,
        shop_id: &str,
        cost: i64,
    ) -> Result<Vec<String>, RuleError> {
        record_activity_coin(self, shop_id, cost);
        match pkg {
            Some(pkg) if cost > 0 => settle_activity_coin_medals(self, pkg, now, shop_id),
            _ => Ok(Vec::new()),
        }
    }

    fn record_activity_battle_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        started_at: i64,
        stats: &BattleMedalStats<'_>,
    ) -> Result<Vec<String>, RuleError> {
        Ok(record_battle_stats(self, pkg, now, started_at, stats)?.achieved)
    }

    fn settle_ungrouped_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> Result<Vec<String>, RuleError> {
        if let Some(ids) = pkg
            .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)
            .and_then(|record| record.list("UngroupedMedalIds"))
        {
            let mut ids: Vec<_> = (0..ids.len()).filter_map(|index| ids.str(index)).collect();
            let variants: Vec<_> = ids
                .iter()
                .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
                .filter(|id| !id.is_empty())
                .collect();
            ids.extend(variants);
            if !ids.is_empty() {
                let unfinished: Vec<_> = ids.iter().copied().filter(|id| !entry_done(self, id)).collect();
                refresh_medals_inner(self, pkg, now, MedalScope::Ids(&ids))?;
                return Ok(unfinished
                    .into_iter()
                    .filter(|id| entry_done(self, id))
                    .map(str::to_owned)
                    .collect());
            }
        }
        Ok(Vec::new())
    }

    fn settle_medal_group(
        &mut self,
        pkg: &Package,
        now: i64,
        group: Option<&str>,
    ) -> Result<Vec<String>, RuleError> {
        let Some(mut ids) = group.and_then(|id| crate::social_ops::medal_group_medals(pkg, id, false)) else {
            return Ok(Vec::new());
        };
        let variants: Vec<_> = ids
            .iter()
            .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        ids.extend(variants);
        let ids: Vec<_> = ids.iter().map(String::as_str).collect();
        Ok(refresh_medals_inner(self, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
    }
}

pub(crate) fn settle_recal_rune_stage_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    season: &str,
    stage: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::RecalRuneStage { season, stage })?;
    Ok(())
}

pub(crate) fn settle_act32side_recruitment_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Act32SideRecruitment))?;
    Ok(())
}

pub(crate) fn settle_act55side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(
        state,
        pkg,
        now,
        MedalScope::Activity(ActivityScope::Act55SideMissions),
    )?;
    Ok(())
}

pub(crate) fn settle_firework_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Firework))?;
    Ok(())
}

pub(crate) fn settle_casimir_progress_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::CasimirProgress))?;
    Ok(())
}

pub(crate) fn settle_volcano_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Volcano))?;
    Ok(())
}

pub(crate) fn settle_act44side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Act44SideMissions))?;
    Ok(())
}

pub(crate) fn settle_act46side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Act46SideMissions))?;
    Ok(())
}

pub(crate) fn settle_gunsmith_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Gunsmith))?;
    Ok(())
}

pub(crate) fn settle_act19side_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Act19Side))?;
    Ok(())
}

pub(crate) fn settle_tuning_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Tuning))?;
    Ok(())
}

pub(crate) fn settle_wolumonde_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Wolumonde))?;
    Ok(())
}

pub fn settle_siracusano_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Siracusano))?;
    Ok(())
}

pub(crate) fn settle_lone_trail_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::LoneTrail))?;
    Ok(())
}

pub(crate) fn settle_act45side_character_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Act45SideCharacter))?;
    Ok(())
}

pub(crate) fn settle_dossoles_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Activity(ActivityScope::Dossoles))?;
    Ok(())
}

/// 剧情解锁事件只结算该组及其集齐章，不补发其它模板或消费其它事件的 pending。
pub fn settle_story_group_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MedalRefresh, RuleError> {
    if group_id.is_empty() {
        return Ok(MedalRefresh::default());
    }
    refresh_medals_inner(state, pkg, now, MedalScope::StoryGroup(group_id))
}

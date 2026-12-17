//! 按事件选择本轮参与结算的勋章。

use super::*;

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

/// 铭刻勋章根据已完成的课程集合回算，不属于写累计计数器的事件。
pub(crate) fn settle_carving_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Carving)?;
    Ok(())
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
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::ActivityShop(shop_id))?.finished_ids)
}

#[derive(Clone, Copy)]
pub(super) enum MedalScope<'a> {
    All,
    StoryGroup(&'a str),
    RecalRuneStage { season: &'a str, stage: &'a str },
    CounterTemplate(&'a str),
    CrisisV1(&'a str),
    CrisisV2(&'a str),
    ActivityShop(&'a str),
    Ids(&'a [&'a str]),
    ArkOdc(&'a str),
    Newspaper(&'a str),
    Firework,
    Gunsmith,
    Informant,
    Act44SideMissions,
    CasimirProgress,
    Act13Side,
    Tuning,
    Wolumonde,
    Dossoles,
    DeepSea,
    Act19Side,
    Siracusano,
    LoneTrail,
    Carving,
    Act45SideCharacter,
    Volcano,
    Rl04Progress,
    Rl02Progress,
    Rl06Ending,
    SandboxV2(&'a str),
}

impl MedalScope<'_> {
    pub(super) fn is_full(self) -> bool {
        matches!(self, Self::All)
    }

    pub(super) fn needs_baselines(self) -> bool {
        !matches!(
            self,
            Self::StoryGroup(_)
                | Self::RecalRuneStage { .. }
                | Self::Ids(_)
                | Self::ArkOdc(_)
                | Self::Newspaper(_)
                | Self::Firework
                | Self::Informant
                | Self::Act44SideMissions
                | Self::CasimirProgress
                | Self::Act13Side
                | Self::Tuning
                | Self::Dossoles
                | Self::DeepSea
                | Self::Volcano
                | Self::Act45SideCharacter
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
            Self::ArkOdc(topic) => {
                def.template == ARKODC_VAR_MEDAL
                    && def.params.first().is_some_and(|id| id == topic)
            }
            Self::Newspaper(activity_id) => {
                matches!(
                    def.template.as_str(),
                    crate::act55side::MEDAL_ALL | crate::act55side::MEDAL_SCORE
                ) && def.params.first().is_some_and(|id| id == activity_id)
            }
            Self::Firework => def.template == crate::act38side::MEDAL_TEMPLATE
                || matches!(def.id.as_str(), "medal_activity_38side_02" | "medal_activity_38side_05"),
            Self::Informant => def.template == crate::act44side::MEDAL_TEMPLATE
                && !def.id.starts_with("medal_activity_27side_"),
            Self::Gunsmith => def.id.starts_with("medal_activity_42side_"),
            Self::Act44SideMissions => act44side::is_mission_medal(&def.id),
            Self::CasimirProgress => matches!(
                def.id.as_str(),
                "medal_activity_13d5_07" | "medal_activity_13d5_08" | "medal_activity_13d5_09"
            ),
            Self::Act13Side => def.id.starts_with("medal_activity_13side_"),
            Self::Tuning => matches!(
                def.template.as_str(),
                crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY
            ) || matches!(def.id.as_str(), "medal_activity_29side_02" | "medal_activity_29side_05"),
            Self::Wolumonde => def.id.starts_with("medal_activity_11d0_"),
            Self::Dossoles => def.id.starts_with("medal_activity_12side_") && def.template != "ActivityCoinCost",
            Self::DeepSea => matches!(def.template.as_str(), "ActivityTechTreeActive" | "ActivityTreasureGain")
                || def.id == "medal_activity_17side_03",
            Self::Act19Side => def.id.starts_with("medal_activity_19side_"),
            Self::Siracusano => def.id.starts_with("medal_activity_21side_"),
            Self::LoneTrail => def.id.starts_with("medal_activity_25side_"),
            Self::Carving => def.template == crate::act35side::MEDAL_TEMPLATE,
            Self::Act45SideCharacter => def.id == "medal_hidden_45side_01",
            Self::Volcano => def.id.starts_with("medal_activity_27side_"),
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
            Self::SandboxV2(topic) => def.template.starts_with("Sbv2")
                && def.params.first().is_some_and(|id| id == topic),
            Self::ActivityShop(shop) => {
                def.template == "ActivityCoinCost"
                    && ((shop == "shop_act11d0" && def.id == "medal_activity_11d0_09")
                        || (def.id == "medal_activity_12side_05" && crate::act12side::is_shop(shop))
                        || (shop == "shop_act13side" && def.id == "medal_activity_13side_06")
                        || (shop == crate::act17side::ORIGINAL_SHOP && def.id == "medal_activity_17side_04")
                        || (shop == "shop_act19side" && def.id == "medal_activity_19side_04")
                        || consumption.get(def).is_some_and(|policy| policy.has_original_shop(shop))
                        || (shop == "shop_act20side" && def.id == "medal_activity_20side_03")
                        || (shop == crate::act21side::economy::ORIGINAL_SHOP && def.id == "medal_activity_21side_04")
                        || (shop == "shop_act25side" && def.id == "medal_activity_25side_03")
                        || (shop == "shop_act27side" && def.id == "medal_activity_27side_03")
                        || (shop == "shop_act29side" && def.id == "medal_activity_29side_03")
                        || def
                        .params
                        .first()
                        .and_then(|activity| activity_template_shop(pkg, activity))
                        == Some(shop))
            }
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
        ("PermUpgrade", crate::rlv2::sarkaz::progress::run_count(state, "permUpgrade")),
        ("UseAlchemy", crate::rlv2::sarkaz::progress::run_count(state, "alchemy")),
        ("Rlv2Recruit", count("cntRecruitChar").saturating_sub(fixed_chars)),
        ("Rlv2PassZone", crate::rlv2::sarkaz::progress::run_count(state, "passedZone3")),
        ("Rlv2FinishBattleWithSpecChar", crate::rlv2::sarkaz::progress::run_count(state, "tinmanWins")),
        ("Rlv2PassNode", passed_nodes),
    ];
    for (template, delta) in counters {
        bump_counter(state, &format!("{template}|rogue_4"), delta);
    }
    refresh_medals_inner(state, pkg, now, MedalScope::Rl04Progress)?;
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

pub(crate) fn settle_ungrouped_activity_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Vec<String>, RuleError> {
    if let Some(ids) = pkg.record("activity_table", "BasicInfo", activity_id)
        .and_then(|record| record.list("UngroupedMedalIds"))
    {
        let mut ids: Vec<_> = (0..ids.len()).filter_map(|index| ids.str(index)).collect();
        let variants: Vec<_> = ids.iter()
            .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
            .filter(|id| !id.is_empty())
            .collect();
        ids.extend(variants);
        if !ids.is_empty() {
            let unfinished: Vec<_> = ids.iter().copied().filter(|id| !entry_done(state, id)).collect();
            refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?;
            return Ok(unfinished.into_iter()
                .filter(|id| entry_done(state, id))
                .map(str::to_owned)
                .collect());
        }
    }
    Ok(Vec::new())
}

pub(crate) fn settle_activity_medal_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let Some(mut ids) = group.and_then(|id| crate::social_ops::medal_group_medals(pkg, id, false)) else {
        return Ok(Vec::new());
    };
    let variants: Vec<_> = ids.iter()
        .filter_map(|id| pkg.record(MEDAL_TABLE, MEDAL_CONTAINER, id)?.str("AdvancedMedal"))
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    ids.extend(variants);
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    Ok(refresh_medals_inner(state, pkg, now, MedalScope::Ids(&ids))?.finished_ids)
}

pub(crate) fn settle_multiplay_v3_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    group: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let group = group.or_else(|| {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id)?
            .str("MedalGroupId")
    });
    settle_activity_medal_group(state, pkg, now, group)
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

pub(crate) fn settle_arkodc_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    topic_id: &str,
) -> Result<MedalRefresh, RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::ArkOdc(topic_id))
}

pub(crate) fn settle_act32side_recruitment_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Ids(&["medal_hidden_32side_01"]))?;
    Ok(())
}

pub(crate) fn settle_newspaper_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Newspaper(activity_id))?;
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
        MedalScope::Ids(&["medal_activity_55side_02", "medal_activity_55side_05"]),
    )?;
    Ok(())
}

pub(crate) fn settle_firework_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Firework)?;
    Ok(())
}

pub(crate) fn settle_casimir_progress_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::CasimirProgress)?;
    Ok(())
}

pub(crate) fn settle_informant_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Informant)?;
    Ok(())
}

pub(crate) fn settle_volcano_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Volcano)?;
    Ok(())
}

pub(crate) fn settle_act44side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act44SideMissions)?;
    Ok(())
}

pub(crate) fn settle_act46side_mission_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Ids(&[
        "medal_activity_46side_02",
        "medal_activity_46side_04",
    ]))?;
    Ok(())
}

pub(crate) fn settle_gunsmith_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Gunsmith)?;
    Ok(())
}

pub(crate) fn settle_act13side_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act13Side)?;
    Ok(())
}

pub(crate) fn settle_act19side_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act19side::edition_at(pkg, now, true).is_some() && crate::act19side::entered(state) {
        refresh_medals_inner(state, pkg, now, MedalScope::Act19Side)?;
    }
    Ok(())
}

pub(crate) fn settle_tuning_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Tuning)?;
    Ok(())
}

pub(crate) fn settle_wolumonde_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Wolumonde)?;
    Ok(())
}

pub fn settle_siracusano_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act21side::edition_at(pkg, now, true).is_some() {
        refresh_medals_inner(state, pkg, now, MedalScope::Siracusano)?;
    }
    Ok(())
}

pub(crate) fn settle_lone_trail_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if crate::act25side::content::edition_at(pkg, now, true).is_some() {
        refresh_medals_inner(state, pkg, now, MedalScope::LoneTrail)?;
    }
    Ok(())
}

pub(crate) fn settle_act45side_character_medal(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Act45SideCharacter)?;
    Ok(())
}

pub(crate) fn settle_dossoles_medals(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::Dossoles)?;
    Ok(())
}

pub(crate) fn settle_deepsea_medals(
    state: &mut PlayerState, pkg: &Package, now: i64,
) -> Result<(), RuleError> {
    refresh_medals_inner(state, pkg, now, MedalScope::DeepSea)?;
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

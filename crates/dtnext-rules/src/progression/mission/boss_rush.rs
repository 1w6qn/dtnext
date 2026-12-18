use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::activity::boss_rush::{fixed_team_chars, rewarding, season, TYPE as ACTIVITY};
use dtnext_rules_core::character::CHAR_PATCH_TABLE;
use dtnext_rules_core::medal::stat_number;

use super::*;

pub(crate) struct BossRushBattleMissionCtx<'a> {
    pub activity_id: &'a str,
    pub stage_id: &'a str,
    pub started_at: i64,
    pub complete_state: i64,
    pub wave: i64,
    pub kills: i64,
    pub relic_id: &'a str,
    pub team_id: &'a str,
    pub squad: &'a Value,
    pub assist_char: &'a str,
    pub stats: &'a Value,
}

pub(crate) fn refresh_boss_rush_missions(
    state: &mut PlayerState,
    pkg: &Package,
    activity_id: &str,
) -> Result<(), RuleError> {
    update_missions(state, pkg, activity_id, None)
}

pub(crate) fn record_boss_rush_battle(
    state: &mut PlayerState,
    pkg: &Package,
    ctx: &BossRushBattleMissionCtx<'_>,
) -> Result<(), RuleError> {
    if rewarding(pkg, ctx.activity_id, ctx.started_at) {
        update_missions(state, pkg, ctx.activity_id, Some(ctx))?;
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    activity_id: &str,
    battle: Option<&BossRushBattleMissionCtx<'_>>,
) -> Result<(), RuleError> {
    if !state.contains(&["activity", ACTIVITY, activity_id]) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    let custom = battle
        .map(|ctx| custom_chars(state, ctx))
        .unwrap_or_default();
    let mut squad = custom.clone();
    if let Some(ctx) = battle {
        let team = season(pkg, activity_id).and_then(|season| season.team(ctx.team_id));
        squad.extend(fixed_team_chars(team).map(str::to_owned));
    }
    for meta in &missions {
        update_mission(state, pkg, meta, battle, &custom, &squad)?;
    }
    Ok(())
}

fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BossRushBattleMissionCtx<'_>>,
    custom: &[String],
    squad: &[String],
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let param = |index| param_at(meta, index);
    let saved = saved_value(state, meta);
    let stage_hit = |ctx: &BossRushBattleMissionCtx<'_>, index| {
        param(index).split('^').any(|stage| stage == ctx.stage_id)
    };
    let (target, value) = match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0") => (1, saved.max(evaluate_value(state, pkg, meta))),
        ("StageWithCondition", branch @ ("1" | "2")) => {
            let delta = battle.filter(|ctx| stage_hit(ctx, 1)).map_or(0, |ctx| {
                if branch == "1" {
                    skill_count(ctx.stats, "ALL")
                } else {
                    char_count(ctx.stats, "SPAWN", |id| id.starts_with("char_"))
                }
            });
            (int_or(param(2), 0), saved.saturating_add(delta))
        }
        ("StageWithEnemyKill", "5") => {
            let delta = battle
                .filter(|ctx| ctx.complete_state >= int_or(param(3), 2) && stage_hit(ctx, 1))
                .map_or(0, |ctx| ctx.kills.max(0));
            (int_or(param(2), 0), saved.saturating_add(delta))
        }
        ("CompleteStageCondition", _) => {
            let done = battle.is_some_and(|ctx| {
                stage_hit(ctx, 2)
                    && ctx.complete_state >= int_or(param(1), 2)
                    && team_condition(pkg, meta, ctx.stats, custom)
            });
            (1, saved.max(i64::from(done)))
        }
        ("CompleteStageWithRelic", _) => {
            let done = battle.is_some_and(|ctx| {
                ctx.complete_state >= 2
                    && !ctx.relic_id.is_empty()
                    && ctx.relic_id == param(2)
                    && stage_hit(ctx, 1)
                    && relic_condition(pkg, meta, ctx, squad)
            });
            (1, saved.max(i64::from(done)))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    write_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target,
        value.clamp(0, target).max(saved),
    )
}

fn custom_chars(state: &mut PlayerState, ctx: &BossRushBattleMissionCtx<'_>) -> Vec<String> {
    let mut chars: Vec<_> = ctx
        .squad
        .get("slots")
        .unwrap_or(ctx.squad)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|slot| {
            let inst = slot.get("charInstId").and_then(Value::as_i64)?;
            if let Some(id) = slot
                .get("currentTmpl")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            {
                return Some(id.to_owned());
            }
            state
                .get(&["troop", "chars", &inst.to_string(), "charId"])
                .and_then(|value| value.as_str().map(str::to_owned))
        })
        .collect();
    if !ctx.assist_char.is_empty() {
        chars.push(ctx.assist_char.to_owned());
    }
    chars
}

fn stat_rows<'a>(stats: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    stats[key].as_array().into_iter().flatten()
}

fn char_count(stats: &Value, event: &str, accept: impl Fn(&str) -> bool) -> i64 {
    stat_rows(stats, "charStats")
        .filter(|row| row["Key"]["counterType"].as_str() == Some(event))
        .filter(|row| row["Key"]["charId"].as_str().is_some_and(&accept))
        .map(|row| stat_number(row.get("Value")).max(0))
        .fold(0, i64::saturating_add)
}

fn skill_count(stats: &Value, wanted: &str) -> i64 {
    stat_rows(stats, "skillTrigStats")
        .filter(|row| {
            wanted == "ALL"
                || wanted.split('^').any(|id| {
                    row["Key"]["skillId"].as_str() == Some(id)
                        || row["Key"]["charId"].as_str() == Some(id)
                })
        })
        .map(|row| stat_number(row.get("Value")).max(0))
        .fold(0, i64::saturating_add)
}

fn extra_rows(stats: &Value) -> impl Iterator<Item = (&str, i64)> {
    stats["extraBattleInfo"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), stat_number(Some(value)).max(0)))
}

fn is_field(key: &str, token: &str) -> bool {
    !token.is_empty() && key.split(',').any(|field| field == token)
}

fn extra_sum(stats: &Value, event: &str) -> i64 {
    extra_rows(stats)
        .filter(|(key, _)| is_field(key, event))
        .map(|(_, value)| value)
        .fold(0, i64::saturating_add)
}

fn character<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, id)
        .or_else(|| pkg.record(CHAR_PATCH_TABLE, "PatchChars", id))
}

fn has_power(pkg: &Package, char_id: &str, wanted: &str) -> bool {
    let Some(row) = character(pkg, char_id) else {
        return false;
    };
    let matches = |record: &Record<'_>| {
        power_ids_of(record)
            .iter()
            .any(|id| wanted.split('^').any(|power| power == id))
    };
    matches(&row)
        || row.table("MainPower").as_ref().is_some_and(matches)
        || row.list("SubPower").is_some_and(|list| {
            (0..list.len())
                .filter_map(|index| list.table(index))
                .any(|power| matches(&power))
        })
}

fn team_condition(pkg: &Package, meta: &MissionDef, stats: &Value, custom: &[String]) -> bool {
    let param = |index| param_at(meta, index);
    let need = int_or(param(4), i64::MAX);
    match param(0) {
        "0" => skill_count(stats, param(3)) >= need,
        "2" => {
            extra_sum(stats, param(3)).max(char_count(stats, "SPAWN", |id| id == param(3))) >= need
        }
        "10" => extra_sum(stats, param(3)) >= need,
        "16" => char_count(stats, "SPAWN", |id| has_power(pkg, id, param(3))) >= need,
        "17" => {
            custom
                .iter()
                .filter(|id| {
                    character(pkg, id).is_some_and(|row| {
                        str_list(&row, "TagList").iter().any(|tag| tag == param(4))
                    })
                })
                .count() as i64
                >= int_or(param(3), i64::MAX)
        }
        "18" => {
            extra_rows(stats)
                .filter(|(key, _)| is_field(key, param(4)))
                .filter(|(key, _)| {
                    key.split(',').any(|field| {
                        param(3).split('^').any(|power| power == field)
                            || (field.starts_with("char_") && has_power(pkg, field, param(3)))
                    })
                })
                .map(|(_, value)| value)
                .fold(0, i64::saturating_add)
                >= int_or(param(5), i64::MAX)
        }
        _ => false,
    }
}

fn relic_condition(
    pkg: &Package,
    meta: &MissionDef,
    ctx: &BossRushBattleMissionCtx<'_>,
    squad: &[String],
) -> bool {
    let param = |index| param_at(meta, index);
    let number = |index| int_or(param(index), i64::MAX);
    let profession = |id: &str| {
        let row = character(pkg, id)?;
        row.str("Profession")
            .or_else(|| pkg.enum_name(PROFESSION_ENUM, row.i64("Profession")?))
    };
    let profession_matches = |id: &str, wanted: &str| {
        profession(id).is_some_and(|job| wanted.split('^').any(|candidate| candidate == job))
    };
    let profession_count = |wanted| {
        squad
            .iter()
            .filter(|id| profession_matches(id, wanted))
            .count() as i64
    };
    let stats = ctx.stats;
    match param(0) {
        "0" => char_count(stats, "SPAWN", |id| id.starts_with("char_")) >= number(3),
        "1" => {
            extra_rows(stats)
                .filter(|(key, _)| {
                    key.strip_prefix("KILL_COUNT,")
                        .is_some_and(|id| profession_matches(id, param(3)))
                })
                .map(|(_, value)| value)
                .fold(0, i64::saturating_add)
                >= number(4)
        }
        "2" if param(3) == "CURRENT_WAVE_CHAR_USE" => extra_rows(stats)
            .filter(|(key, _)| {
                key.starts_with("SIMPLE,") && key.ends_with(",CURRENT_WAVE_CHAR_USE")
            })
            .any(|(_, value)| value >= number(4)),
        "2" => extra_sum(stats, param(3)) >= number(4),
        "3" => {
            squad
                .iter()
                .filter_map(|id| profession(id))
                .collect::<BTreeSet<_>>()
                .len() as i64
                >= number(3)
        }
        "4" => profession_count(param(4)) >= number(3),
        "5" | "10" => {
            let all_waves = param(0) == "5";
            wave_participation(stats, ctx.wave, all_waves) >= number(3)
        }
        "6" => {
            extra_rows(stats)
                .filter(|(key, _)| is_field(key, param(4)))
                .filter(|(_, value)| *value >= number(5))
                .count() as i64
                >= number(3)
        }
        "7" => skill_count(stats, param(3)) >= number(4),
        "8" => !squad.is_empty() && profession_count(param(4)) <= number(3),
        "9" => char_count(stats, "SPAWN", |id| profession_matches(id, param(3))) >= number(4),
        "11" => stats["leftHp"].as_i64() == Some(number(3)),
        _ => false,
    }
}

fn wave_participation(stats: &Value, wave_count: i64, all_waves: bool) -> i64 {
    // LogExtraBattleInfoForBossRush 在开波与部署时都可能为同一干员、同一波次记账。
    let max_wave = stat_number(stats["extraBattleInfo"].get("SIMPLE,level_max_wave,MAX_BOSS_WAVE"));
    if max_wave <= 0 || max_wave != wave_count {
        return 0;
    }
    let mut waves_by_char: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for (key, _) in extra_rows(stats).filter(|(_, count)| *count > 0) {
        let Some(detail) = key
            .strip_prefix("DETAILED,")
            .and_then(|key| key.strip_suffix(",CURRENT_BOSS_WAVE"))
        else {
            continue;
        };
        let Some((char_id, wave)) = detail.split_once(',') else {
            continue;
        };
        if let Ok(wave) = wave.parse::<i64>() {
            if !char_id.starts_with("char_") || !(1..=max_wave).contains(&wave) {
                continue;
            }
            waves_by_char.entry(char_id).or_default().insert(wave);
        }
    }
    waves_by_char
        .values()
        .filter(|waves| (waves.len() as i64 == max_wave) == all_waves)
        .count() as i64
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(id, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            confirm_mission(state, pkg, now, meta, &group, &mut out)?;
        }
    }
    Ok(out)
}

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let activity_id = meta.mission_group.as_str();
    if !state.contains(&["activity", ACTIVITY, activity_id]) {
        return Ok(());
    }
    let Some(season) = season(pkg, activity_id).filter(|season| season.rewarding(now)) else {
        return Ok(());
    };
    if !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(());
    }
    out.changed |= update_mission(state, pkg, meta, None, &[], &[])?;
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    for reward in &meta.rewards {
        season.add_mission_points(state, &reward.id, reward.count)?;
        merge_items(
            &mut out.items,
            vec![GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.item_type.clone(),
            }],
        );
        out.reward_items.push(json!({
            "id": reward.id, "count": reward.count, "type": reward.item_type, "charGet": null
        }));
    }
    for relic in season.relics()
        .filter(|row| row.str("RelicTaskId") == Some(meta.id.as_str()))
        .filter_map(|row| row.str("RelicId"))
    {
        season.unlock_relic(state, relic)?;
    }
    mark_claimed(state, ACTIVITY_MISSION_TYPE, &meta.id)?;
    complete_rewardless_activity_group(state, activity_id, group)?;
    crate::system_push::settle_activity_medals(state, pkg, now, activity_id)?;
    out.changed = true;
    Ok(())
}

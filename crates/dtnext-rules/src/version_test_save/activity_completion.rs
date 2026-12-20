//! Standard private objective counters on a newly generated full-progress save.

use dtnext_data::Package;
use dtnext_rules_core::{
    activity::act9d0::basic,
    mission::{
        ActivityClaim, MISSION_STATE_ACTIVE, MissionDef, activity_missions, conditions_met,
        group_unlocked, set_node, stage_state,
    },
};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::{RuleError, act9d0, autochess, mission};

pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut draft = state.fork();
    seed_regulation(&mut draft, package, now)?;
    seed_side_stories(&mut draft, package, now)?;
    *state = draft;
    Ok(())
}

fn seed_regulation(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(data) = autochess::AutoChessData::load(package) else {
        return Ok(());
    };
    seed_released_special_terminal_themes(state, package, &data, now)?;
    let Some((activity, version)) = data.active_version(now) else {
        return Ok(());
    };
    if activity != autochess::data::ACTIVITY_ID || data.is_legacy() {
        return Ok(());
    }
    let Some(season) = data.season(activity, version) else {
        return Ok(());
    };
    let Some((group, metas)) = activity_missions(package, activity) else {
        return Ok(());
    };
    if !group.is_open(now) || !group_unlocked(state, &group) {
        return Ok(());
    }
    let Some(modes) = season["modeDataDict"].as_object() else {
        return Ok(());
    };
    let mut ids = Vec::new();
    let mut native_points = 0_i64;
    for meta in metas {
        let [branch, owner, compatible, ..] = meta.param.as_slice() else {
            continue;
        };
        if branch != "0"
            || owner != activity
            || meta.template_type != "0"
            || !matches!(
                meta.template.as_str(),
                "ActAutoChessSeasonPassGame"
                    | "ActAutoChessSeasonPassRound"
                    | "ActAutoChessSeasonBondEffectCntWithoutPassGame"
            )
            || !eligible(state, package, &meta, now)
        {
            continue;
        }
        // Never qualify an exclusively multiplayer objective using this seed.
        let solo = compatible.split(';').any(|id| {
            modes.get(id).is_some_and(|row| {
                let kind = &row["modeType"];
                let name = kind.as_str().or_else(|| {
                    package.enum_name("enum__Torappu_ActAutoChessModeType", kind.as_i64()?)
                });
                name == Some("SINGLE")
                    && state.get(&["autochessPerm", "seasons", activity, "mode", id, "open"])
                        == Some(Value::Bool(true))
                    && state.get(&["autochessPerm", "seasons", activity, "mode", id, "unlock"])
                        == Some(Value::Bool(true))
            })
        });
        if !solo {
            continue;
        }
        let Some(target) = active_target(state, &meta) else {
            continue;
        };
        let [reward] = meta.rewards.as_slice() else {
            continue;
        };
        if reward.item_type != "AUTOCHESS_MISSION_POINT"
            || reward.id != "autochess_mission_point"
            || reward.count <= 0
        {
            continue;
        }
        native_points = native_points
            .checked_add(reward.count)
            .ok_or_else(|| RuleError::internal("AutoChess activity point overflow"))?;
        set_node(state, &meta, MISSION_STATE_ACTIVE, target, target)?;
        ids.push(meta.id);
    }
    if !ids.is_empty() {
        autochess::regulation_missions::seed_template_base_points(state, package, now, native_points)?;
        mission::confirm_activity_missions(state, package, now, activity, ActivityClaim::List(&ids))?;
    }
    autochess::shop::settle_authored_terminal_themes(state, package, &data, now)?;
    Ok(())
}

/// Author visual test entitlements directly in a newly generated local maxed
/// save. The native list makes an owned, limited theme visible after its sale
/// ends; no purchase, shop counter, currency, notice or order is fabricated.
fn seed_released_special_terminal_themes(
    state: &mut PlayerState,
    package: &Package,
    data: &autochess::AutoChessData,
    now: i64,
) -> Result<(), RuleError> {
    if data.is_legacy() {
        return Ok(());
    }
    let Some(catalog) = data.shared["skinDataDict"].as_object() else {
        return Ok(());
    };
    for (id, row) in catalog {
        let Some(kind) = row.get("type") else { continue; };
        let kind = kind.as_str().or_else(|| {
            package.enum_name("enum__Torappu_AutoChessSkinType", kind.as_i64()?)
        });
        if kind != Some("SPECIAL")
            || row["id"].as_str() != Some(id)
            || !row["skinStartTime"].as_i64().is_some_and(|start| start > 0 && start <= now)
            || state.contains(&["autochessPerm", "skins", id])
        {
            continue;
        }
        state.set_value(&["autochessPerm", "skins", id],
            serde_json::json!({"unlockTs": now, "voiceLan": 0}))?;
    }
    Ok(())
}

#[cfg(test)]
mod terminal_theme_fixture_tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "requires the real CN 2.8.01 e79 package"]
    fn e79_special_theme_fixture_only_authors_released_native_ownership() {
        let package = Package::open_tables(
            std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap(), &["activity_table"],
        ).unwrap();
        let data = autochess::AutoChessData::load(&package).unwrap();
        let id = "ac_s_closur";
        let theme = &data.shared["skinDataDict"][id];
        let now = 1_797_664_200;
        let mut state = PlayerState::default_minimal();
        let before = state.storage_bytes();
        seed_released_special_terminal_themes(
            &mut state, &package, &data, theme["skinStartTime"].as_i64().unwrap() - 1,
        ).unwrap();
        assert_eq!(state.storage_bytes(), before);
        assert!(autochess::appearance::execute(
            &mut state, &package, &data, now, "chooseSkin", &json!({"skinId":id}),
        ).is_err());
        assert_eq!(state.storage_bytes(), before);

        seed_released_special_terminal_themes(&mut state, &package, &data, now).unwrap();
        let mut expected = PlayerState::default_minimal();
        expected.set_value(&["autochessPerm", "skins", id],
            json!({"unlockTs":now, "voiceLan":0})).unwrap();
        assert_eq!(state.storage_bytes(), expected.storage_bytes());
        seed_released_special_terminal_themes(&mut state, &package, &data, now + 1).unwrap();
        assert_eq!(state.storage_bytes(), expected.storage_bytes());
        autochess::appearance::execute(
            &mut state, &package, &data, now, "chooseSkin", &json!({"skinId":id}),
        ).unwrap();
        assert_eq!(state.get_str(&["autochessPerm", "skinSelect"]).as_deref(), Some(id));
    }
}

fn seed_side_stories(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for edition in act9d0::active_ids(package, now, true).filter(|id| !act9d0::custom_edition(id)) {
        if !act9d0::rewarding(package, edition, now) || !act9d0::entered(state, package, edition) {
            continue;
        }
        let Some((group, metas)) = activity_missions(package, edition) else {
            continue;
        };
        if !group.is_open(now) || !group_unlocked(state, &group) {
            continue;
        }
        let playing = act9d0::playing(package, edition, now);
        // Used only to validate that an archived stage belonged to this edition.
        // Every mutation and claim still runs at now, never at an invented date.
        let stage_catalogue_at = if playing {
            now
        } else if let Some(end) = basic(package, edition)
            .and_then(|row| row.i64("EndTime"))
            .filter(|end| *end > 0 && *end < now)
        {
            end
        } else {
            continue;
        };
        for _ in 0..=metas.len() {
            let mut ids = Vec::new();
            for meta in &metas {
                if !eligible(state, package, meta, now) {
                    continue;
                }
                let [branch, stages, argument, ..] = meta.param.as_slice() else {
                    continue;
                };
                let number = |s: &str| s.parse::<i64>().ok().filter(|n| *n > 0);
                let (target, rank) = match (meta.template.as_str(), branch.as_str()) {
                    ("CompleteAnyStage", "0") => (Some(1), number(argument)),
                    ("CompleteStageAct", "1") => {
                        (number(argument), meta.param.get(3).and_then(|s| number(s)))
                    }
                    ("CompleteStageAct", "0") => (number(argument), Some(2)),
                    _ => continue,
                };
                let Some((target, rank)) =
                    target.zip(rank).filter(|(_, rank)| (2..=3).contains(rank))
                else {
                    continue;
                };
                if active_target(state, meta) != Some(target) {
                    continue;
                }
                let matching_seeded_stage = stages.split('^').any(|stage| {
                    stage_state(state, stage) >= rank
                        && act9d0::edition_for_stage(package, stage, stage_catalogue_at)
                            == Some(edition)
                });
                if !matching_seeded_stage {
                    continue;
                }
                set_node(state, meta, MISSION_STATE_ACTIVE, target, target)?;
                ids.push(meta.id.clone());
            }
            if ids.is_empty()
                || !mission::confirm_activity_missions(
                    state,
                    package,
                    now,
                    edition,
                    ActivityClaim::List(&ids),
                )?
                .changed
            {
                break;
            }
        }
    }
    Ok(())
}

fn eligible(state: &mut PlayerState, package: &Package, meta: &MissionDef, now: i64) -> bool {
    (meta.count_end_ts <= 0 || now <= meta.count_end_ts) && conditions_met(state, package, meta)
}

fn active_target(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    let node = state.get(&["mission", "missions", &meta.ty, &meta.id])?;
    if node["state"] != MISSION_STATE_ACTIVE {
        return None;
    }
    let [row] = node["progress"].as_array()?.as_slice() else {
        return None;
    };
    let target = row["target"].as_i64()?;
    let value = row["value"].as_i64()?;
    (target > 0 && (0..=target).contains(&value)).then_some(target)
}

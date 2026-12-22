use dtnext_data::Package;
use dtnext_rules::{rlv2, RuleError};
use dtnext_rules_core::tables::RLV2_TABLE;
use dtnext_state::PlayerState;
use serde_json::json;

fn regression_package() -> Result<Package, RuleError> {
    let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("e79 package"))?;
    match std::env::var_os("DTNEXT_REGRESSION_RULE_DATA") {
        Some(dir) => Ok(package.with_rule_data_dir(dir)?),
        None => Ok(package),
    }
}

#[test]
#[ignore = "requires DTNEXT_REGRESSION_PACKAGE with CN 2.8.01 e79 resources"]
fn focused_template_uses_owned_squads_and_released_modes() -> Result<(), RuleError> {
    let package = regression_package()?;
    let now = 1_797_800_000;
    let mut player = PlayerState::default_minimal();
    let unlock = package.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|table| table.table("Constant")?.str("RogueSystemUnlockStage"))
        .expect("native topic unlock stage");
    let mut stage = player.dungeon_stage_entry_with_defaults(unlock)?;
    stage.set(dtnext_state::DungeonStageField::State, 3);
    player.put_dungeon_stage_entry(stage)?;
    let context = rlv2::context(&package);
    for theme in package.keys(RLV2_TABLE, "Topics").unwrap_or_default() {
        if let Some(detail) = package.record(RLV2_TABLE, "Details", &theme) {
            if let Some(init) = detail.records("Init").find(|row| row.i64("ModeId") == Some(2)) {
                rlv2::ensure_outer_theme(&mut player, &package, &theme, &detail, &init)?;
            }
        }
    }
    rlv2::seed_template_mode_access(&mut player, &context, now)?;
    check_native_modes(&package, &mut player, now)
}

#[test]
#[ignore = "requires DTNEXT_REGRESSION_PACKAGE with CN 2.8.01 e79 resources"]
fn full_template_uses_owned_squads_and_released_modes() -> Result<(), RuleError> {
    let package = regression_package()?;
    let now = 1_797_800_000;
    let mut full = dtnext_rules::save_template(dtnext_rules::SaveTemplate::Maxed, Some(&package), now)?;
    let mut beginner = dtnext_rules::save_template(dtnext_rules::SaveTemplate::NewPlayer, Some(&package), now)?;
    assert!(beginner.object_keys(&["rlv2", "outer"]).unwrap_or_default().is_empty());
    check_native_modes(&package, &mut full, now)
}

fn check_native_modes(package: &Package, full: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let context = rlv2::context(package);
    assert!(full.get_str(&["rlv2","current","game","theme"]).is_none_or(|value| value.is_empty()));
    for theme in ["rogue_1", "rogue_2", "rogue_3", "rogue_4", "rogue_5", "rogue_6"] {
        let outer = full.get(&["rlv2", "outer", theme]).unwrap();
        let normal = &outer["collect"]["modeGrade"]["NORMAL"];
        let modes = outer["collect"]["mode"].as_object().unwrap();
        let grades: Vec<i64> = normal.as_object().unwrap().iter()
            .filter(|(_, row)| row["state"].as_i64().unwrap_or(0) >= if theme == "rogue_2" { 2 } else { 1 })
            .filter_map(|(grade, _)| grade.parse().ok()).collect();
        let squads = outer["collect"]["band"].as_object().unwrap();
        println!("{theme}: modes {modes:?}; grades {grades:?}; squads {}/{}; growth {}", squads.values().filter(|row| row["state"] == 1).count(), squads.len(), outer["buff"]["pointCost"]);
        if matches!(theme, "rogue_4" | "rogue_5") {
            let left: Vec<_> = squads.iter().filter(|(_, row)| row["state"] == 0).map(|(id, _)| id.as_str()).collect();
            assert!(left.is_empty() || (theme == "rogue_5" && left == ["rogue_5_band_4"]), "{theme}: unexpected locked squads {left:?}");
        }
        assert!(outer["record"]["history"].as_array().is_none_or(Vec::is_empty), "{theme} must not contain fabricated history");
        assert!(outer["buff"]["pointCost"].as_i64().is_some_and(|n| n > 0), "{theme} did not apply its authored growth nodes");
        assert!(grades.len() > 1, "{theme} did not open any higher grade");
        let max = grades.iter().copied().max().unwrap();
        let mut isolated = full.fork();
        let args = rlv2::CreateGameArgs {
            theme: theme.into(), mode: "NORMAL".into(), mode_grade: max,
            predefined_id: None, activity_id: None,
            blackstream_pool_revision: rlv2::BlackstreamPoolRevision::Legacy,
        };
        let opening = rlv2::create_game(&mut isolated, &context, now, &args, None, None);
        if theme == "rogue_5" && package.rule_data("rlv2-jiyuan-settlement").is_none() {
            assert!(opening.err().is_some_and(|err| err.message().contains("rlv2-jiyuan-settlement")));
        } else {
            opening?;
            assert_eq!(isolated.get(&["rlv2", "current", "game", "modeGrade"]), Some(json!(max)), "{theme}");
            let pending = isolated.get(&["rlv2", "current", "player", "pending"]).unwrap();
            let items = pending.as_array().unwrap().iter()
                .find(|row| row["type"] == "GAME_INIT_RELIC")
                .and_then(|row| row.pointer("/content/initRelic/items")).and_then(|rows| rows.as_object())
                .unwrap_or_else(|| panic!("{theme} highest grade did not offer a squad"));
            assert!(!items.is_empty(), "{theme} highest grade has no choices");
            if theme == "rogue_1" {
                assert!(items.values().any(|row| row["id"] == "rogue_1_band_10"));
            }
            if theme == "rogue_4" {
                assert!(items.values().any(|row| row["id"] == "rogue_4_band_27"));
                assert!(items.values().all(|row| row["id"] != "rogue_4_band_20"));
                assert!(items.values().any(|row| row["id"] == "rogue_4_band_24"));
                assert!(items.values().all(|row| row["id"] != "rogue_4_band_14" && row["id"] != "rogue_4_band_15"));
            }
            if theme == "rogue_5" {
                assert!(items.values().any(|row| row["id"] == "rogue_5_band_27"));
                assert!(items.values().all(|row| row["id"] != "rogue_5_band_15" && row["id"] != "rogue_5_band_16"));
            }
        }
        for (mode, id) in [
            ("MONTH_TEAM", outer["monthTeam"]["valid"].as_array().and_then(|ids| ids.first()).and_then(|id| id.as_str())),
            ("CHALLENGE", outer["challenge"]["grade"].as_object().and_then(|rows| rows.iter().find(|(_, row)| **row == json!(1))).map(|(id, _)| id.as_str())),
        ] {
            let Some(id) = id else { continue; };
            let mut sample = full.fork();
            let args = rlv2::CreateGameArgs {
                theme: theme.into(), mode: mode.into(), mode_grade: 0,
                predefined_id: Some(id.into()), activity_id: None,
                blackstream_pool_revision: rlv2::BlackstreamPoolRevision::Legacy,
            };
            rlv2::create_game(&mut sample, &context, now, &args, None, None)
                .unwrap_or_else(|err| panic!("{theme}/{mode}/{id} appeared open but rejected CreateGame: {err}"));
            assert_eq!(sample.get(&["rlv2", "current", "game", "mode"]), Some(json!(mode)));
        }
    }
    assert_eq!(full.get_i64(&["rlv2","outer","rogue_6","collect","band","rogue_6_band_25","state"]), Some(1));
    assert!(full.get_str(&["rlv2","current","game","theme"]).is_none_or(|value| value.is_empty()));
    Ok(())
}

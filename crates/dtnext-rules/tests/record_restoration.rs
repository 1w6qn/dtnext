//! Exercise the public repair and template entry points using same-version content.
use dtnext_data::Package;
use dtnext_rules::{SaveTemplate, claim_earned_retro_trails, retro_trail_reward, save_template};
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};

#[test]
#[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real e79 data"]
fn existing_record_restoration_claims_earned_rewards_once() {
    let package = Package::open(std::env::var_os("DTNEXT_REGRESSION_PACKAGE").unwrap()).unwrap();
    let now = 1_797_650_000;
    let archive = "permanent_sub_7_Ending_A_Grand_Overture";
    let reward = "trailReward_sub_7_5";
    let path = ["retro", "trail", archive, reward];
    let mut existing = PlayerState::default_minimal();
    let trail = package.record("retro_table", "RetroTrailList", archive).unwrap();
    let stages = trail.list("StageList").unwrap();
    assert!(!stages.is_empty());
    for index in 0..stages.len() {
        let stage = stages.str(index).unwrap();
        let mut entry = DungeonStageEntry::new(stage);
        entry.set(DungeonStageField::State, 3);
        existing.put_dungeon_stage_entry(entry).unwrap();
    }
    // A completed but closed archive is not opened as a side effect of repair.
    assert_eq!(claim_earned_retro_trails(&mut existing, &package, now).unwrap(), 0);
    assert_eq!(existing.get_i64(&path), None);
    existing.set_value(&["retro", "block", archive, "locked"], false.into()).unwrap();
    existing.set_value(&["retro", "block", archive, "open"], true.into()).unwrap();

    let mut manual = existing.fork();
    retro_trail_reward(&mut manual, &package, now, archive, reward).unwrap();
    assert_eq!(manual.get_i64(&path), Some(1));
    let existing_before = existing.storage_bytes();
    assert!(claim_earned_retro_trails(&mut existing, &package, now).unwrap() > 0);
    assert_eq!(existing.get_i64(&path), Some(1));
    assert_ne!(existing.storage_bytes(), existing_before);
    let first = existing.storage_bytes();
    assert_eq!(claim_earned_retro_trails(&mut existing, &package, now).unwrap(), 0);
    assert_eq!(first, existing.storage_bytes());
    let mut fresh = save_template(SaveTemplate::Maxed, Some(&package), now).unwrap();
    assert_eq!(fresh.get_i64(&path), Some(1), "fresh templates must settle permanent archives too");
}

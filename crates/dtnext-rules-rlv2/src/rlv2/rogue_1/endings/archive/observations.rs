//! Typed observations of real accepted Castle exploration actions. Exact
//! package predicates consume these facts; neither path grants a collectible.
use super::{THEME, count, between};
use crate::rlv2::{common, content::RogueTables, economy::NativeResource, ending_details};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const FLOOR: &[&str] = &["rlv2", "run", "archiveFloor3"];
const ROSTER: &[&str] = &["rlv2", "run", "archiveRoster"];
const NON_BATTLE: &[&str] = &["rlv2", "run", "archiveNonBattleVisits"];
const HANDBOOK: &str = "enemy_handbook_table";
const PROFESSIONS: [(&str, &str); 8] = [
    ("先锋", "PIONEER"), ("近卫", "WARRIOR"), ("重装", "TANK"), ("辅助", "SUPPORT"),
    ("医疗", "MEDIC"), ("狙击", "SNIPER"), ("术师", "CASTER"), ("特种", "SPECIAL"),
];

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Totals {
    healing_milli: i64,
    recruits: i64,
    upgrades: i64,
    hope: i64,
    gold_spent: i64,
    life_lost: i64,
    single_battle_loss: i64,
    one_life_wins: i64,
    relics: i64,
    coins: i64,
    coins_one_node: i64,
    non_battle_visits: i64,
    floor_three_six_same_position: i64,
    floor_three_without_gold: bool,
    floor_three_hp: i64,
    best_rarity: Roster,
    clear_deployments: i64,
    clear_life_lost: i64,
    bosses: BTreeMap<String, i64>,
    race_exits: BTreeMap<String, i64>,
    race_kills: BTreeMap<String, i64>,
    flawless_stages: BTreeSet<String>,
    victory_professions: BTreeMap<String, i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Roster {
    melee: i64,
    ranged: i64,
    five_star: i64,
    six_star: i64,
}

impl Roster {
    fn read(pkg: &Package, members: &Value) -> Self {
        let mut roster = Self::default();
        for member in members.object_values() {
            let Some(id) = common::member_form_id(member) else { continue; };
            let Some(row) = pkg.record("character_table", "Characters", id)
                .or_else(|| pkg.record("char_patch_table", "PatchChars", id)) else { continue; };
            if !dtnext_rules_core::character::record_profession(pkg, &row)
                .is_some_and(|role| PROFESSIONS.iter().any(|pair| pair.1 == role))
            { continue; }
            match row.i64("Position").and_then(|n| pkg.enum_name("enum__Torappu_BuildableType", n)) {
                Some("MELEE") => roster.melee += 1,
                Some("RANGED") => roster.ranged += 1,
                _ => {}
            }
            match row.i64("Rarity").and_then(|n| pkg.enum_name("enum__Torappu_RarityRank", n)) {
                Some("TIER_5") => roster.five_star += 1,
                Some("TIER_6") => roster.six_star += 1,
                _ => {}
            }
        }
        roster
    }

    fn merge(&mut self, other: &Self) {
        self.melee = self.melee.max(other.melee);
        self.ranged = self.ranged.max(other.ranged);
        self.five_star = self.five_star.max(other.five_star);
        self.six_star = self.six_star.max(other.six_star);
    }
}

#[derive(Deserialize, Serialize)]
struct FloorPassed {
    gold: Option<i64>,
    hp: Option<i64>,
    roster: Roster,
}

pub(in crate::rlv2) fn enabled(detail: &Record<'_>, game: &Value) -> bool {
    if game["theme"].as_str() != Some(THEME) { return false; }
    let mode = crate::rlv2::mode_id(game["mode"].str_or_empty());
    let grade = game["modeGrade"].i64_or_zero();
    detail.records("Difficulties").any(|row| {
        row.i64("ModeDifficulty") == Some(mode)
            && row.i64_or_zero("Grade") == grade && row.bool("CanUnlockItem") == Some(true)
    })
}

pub(in crate::rlv2) fn note_roster(
    state: &mut PlayerState, pkg: &Package, game: &Value, members: &Value,
) -> RuleResult {
    if game["theme"].as_str() != Some(THEME) { return Ok(()); }
    let Some(detail) = pkg.rogue_detail(THEME).filter(|row| enabled(row, game)) else { return Ok(()); };
    if detail.table("ArchiveComp").and_then(|a| a.table("Relic")).is_none() { return Ok(()); }
    let mut largest = crate::ext::ext_read::<Roster>(state, ROSTER)?.unwrap_or_default();
    largest.merge(&Roster::read(pkg, members));
    crate::ext::ext_write(state, ROSTER, &largest).map(|_| ())
}

pub(in crate::rlv2) fn note_floor(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value, source_zone: i64,
) -> RuleResult {
    if current["game"]["theme"].as_str() != Some(THEME) { return Ok(()); }
    let Some(detail) = pkg.rogue_detail(THEME).filter(|row| enabled(row, &current["game"])) else { return Ok(()); };
    // The alternate portal area has the same display name, but not this ID.
    let source = &current["map"]["zones"][source_zone.to_string()];
    if source["id"].as_str() != Some("zone_3")
        || detail.dict_record("Zones", "zone_3").and_then(|row| row.str("Name")) != Some("故土残躯")
        || crate::ext::ext_read::<FloorPassed>(state, FLOOR)?.is_some()
    { return Ok(()); }
    let property = &player["property"];
    let proof = FloorPassed {
        gold: property["gold"].as_i64(),
        hp: property["hp"]["current"].as_i64(),
        roster: Roster::read(pkg, &current["troop"]["chars"]),
    };
    crate::ext::ext_write(state, FLOOR, &proof).map(|_| ())
}

pub(in crate::rlv2) fn note_landing(
    state: &mut PlayerState, pkg: &Package, current: &Value, kind: i64,
) -> RuleResult {
    if current["game"]["theme"].as_str() != Some(THEME) { return Ok(()); }
    const TYPE: &str = "enum__Torappu_RoguelikeEventType";
    let Some(name) = pkg.enum_name(TYPE, kind) else { return Ok(()); };
    // Battle-shop is a separate authored enum outside the BATTLES bit set.
    if matches!(name, "NONE" | "ALL" | "BATTLES" | "CHOICES" | "EVENTS" | "UNKNOWN" | "EMPTY" | "BATTLE_SHOP")
        || name.starts_with("BATTLE_")
        || !pkg.rogue_detail(THEME).is_some_and(|row| enabled(&row, &current["game"]))
    { return Ok(()); }
    let next = crate::ext::ext_get_i64(state, NON_BATTLE).unwrap_or(0).saturating_add(1);
    crate::ext::ext_set_i64(state, NON_BATTLE, next).map(|_| ())
}

fn race_tags(pkg: &Package, id: &str, list: &mut BTreeMap<String, i64>, amount: i64) {
    let Some(tags) = common::native_enemy_races(pkg, id) else { return; };
    for tag in tags {
        if let Some(name) = pkg.record(HANDBOOK, "RaceData", tag).and_then(|row| row.nonempty_str("RaceName")) {
            let total = list.entry(name.to_owned()).or_default();
            *total = total.saturating_add(amount);
        }
    }
}

pub(super) fn accumulate(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
    facts: &mut Totals, clear: bool,
) -> RuleResult {
    let counter = |state: &mut PlayerState, id: &str| {
        crate::ext::ext_get_i64(state, &["rlv2", "run", id]).unwrap_or(0).max(0)
    };
    // Castle records ordinary/mercenary and borrowed hires in disjoint counters.
    facts.recruits = facts.recruits.saturating_add(counter(state, "hiredChars"))
        .saturating_add(counter(state, "assistRecruits"));
    facts.upgrades = facts.upgrades.saturating_add(counter(state, "upgradedChars"));
    facts.hope = facts.hope.saturating_add(counter(state, "hopeGained"));
    facts.relics = facts.relics.saturating_add(counter(state, "gainedRelics"));
    if let Some(resource) = NativeResource::Gold.id(detail) {
        facts.gold_spent = facts.gold_spent.saturating_add(ending_details::purchase_spent(state, resource)?);
    }
    let (coins, single_visit) = ending_details::coin_insertions(state)?;
    facts.coins = facts.coins.saturating_add(coins);
    facts.coins_one_node = facts.coins_one_node.max(single_visit);
    facts.non_battle_visits = facts.non_battle_visits
        .saturating_add(crate::ext::ext_get_i64(state, NON_BATTLE).unwrap_or(0));
    if let Some(floor) = crate::ext::ext_read::<FloorPassed>(state, FLOOR)? {
        facts.floor_three_without_gold |= floor.gold == Some(0);
        facts.floor_three_hp = facts.floor_three_hp.max(floor.hp.unwrap_or(0));
        if floor.roster.melee >= 6 || floor.roster.ranged >= 6 {
            facts.floor_three_six_same_position = facts.floor_three_six_same_position.saturating_add(1);
        }
        facts.best_rarity.merge(&floor.roster);
    }
    if let Some(roster) = crate::ext::ext_read::<Roster>(state, ROSTER)? {
        facts.best_rarity.merge(&roster);
    }
    facts.best_rarity.merge(&Roster::read(pkg, &current["troop"]["chars"]));

    let boss_ids = detail.table("GameConst").and_then(|row| row.list("BossIds"));
    let mut run_loss = 0_i64;
    let mut run_deployments = 0_i64;
    for battle in ending_details::observed_battles(state) {
        if detail.dict_record("Stages", &battle.stage).is_none() { continue; }
        let lost = battle.life_lost.unwrap_or(0);
        run_loss = run_loss.saturating_add(lost);
        facts.single_battle_loss = facts.single_battle_loss.max(lost);
        facts.healing_milli = facts.healing_milli.saturating_add(battle.healing_milli.unwrap_or(0));
        if battle.victory {
            if battle.life_left == Some(1) { facts.one_life_wins = facts.one_life_wins.saturating_add(1); }
            if battle.life_lost == Some(0) { facts.flawless_stages.insert(battle.stage); }
            let mut professions = BTreeMap::<String, i64>::new();
            for member in &battle.squad {
                if let Some(role) = common::member_profession(pkg, member) {
                    *professions.entry(role).or_default() += 1;
                }
            }
            for (role, count) in professions {
                let best = facts.victory_professions.entry(role).or_default();
                *best = (*best).max(count);
            }
        }
        for (id, amount) in battle.enemy_kills {
            if boss_ids.is_some_and(|ids| (0..ids.len()).any(|index| ids.str(index) == Some(&id))) {
                if let Some(name) = pkg.record(HANDBOOK, "EnemyData", &id).and_then(|row| row.nonempty_str("Name")) {
                    let kills = facts.bosses.entry(name.to_owned()).or_default();
                    *kills = kills.saturating_add(amount);
                }
            }
            race_tags(pkg, &id, &mut facts.race_kills, amount);
        }
        for (id, amount) in battle.enemy_exits {
            race_tags(pkg, &id, &mut facts.race_exits, amount);
        }
        for (id, amount) in battle.deployments {
            if dtnext_rules_core::character::char_profession(pkg, &id)
                .is_some_and(|role| PROFESSIONS.iter().any(|pair| pair.1 == role))
            { run_deployments = run_deployments.saturating_add(amount); }
        }
    }
    facts.life_lost = facts.life_lost.saturating_add(run_loss);
    if clear {
        facts.clear_life_lost = facts.clear_life_lost.max(run_loss);
        facts.clear_deployments = facts.clear_deployments.max(run_deployments);
    }
    Ok(())
}

impl Totals {
    pub(super) fn threshold(&self, detail: &Record<'_>, fresh_clear: bool, condition: &str) -> Option<(i64, i64)> {
        let one = |yes| Some((i64::from(yes), 1));
        match condition {
            "在源石锭恰好等于0时通过第三层【故土残躯】" => return one(self.floor_three_without_gold),
            "【内容拓展 · 二】后，完成一次游戏结局" => return one(fresh_clear),
            _ => {}
        }
        for (prefix, suffix, value) in [
            ("在多局游戏中累计治疗总量不小于", "", self.healing_milli / 1_000),
            ("在一次【微型舞台】事件中，连续投硬币不小于", "次", self.coins_one_node),
            ("在多局游戏中累计在事件【微型舞台】中投硬币不小于", "次", self.coins),
            ("在多局游戏中累计招募总共", "名干员", self.recruits),
            ("在多局游戏中累计进阶总共", "名干员", self.upgrades),
            ("在多局游戏中累计获得", "希望", self.hope),
            ("在多局游戏中累计在商店消费", "源石锭", self.gold_spent),
            ("在多局游戏中累计损失", "目标生命", self.life_lost),
            ("在多局游戏中累计失去", "目标生命", self.life_lost),
            ("在一次战斗中累计失去", "目标生命（包含战斗失败）", self.single_battle_loss),
            ("累计失去不小于", "目标生命的情况下完成游戏结局", self.clear_life_lost),
            ("累计在战斗中部署干员不小于", "次的情况下完成游戏结局", self.clear_deployments),
            ("在多局游戏中累计在目标生命值为1的情况下战斗胜利", "次", self.one_life_wins),
            ("在多局游戏中累计进入", "次非战斗格", self.non_battle_visits),
            ("在多局游戏中累计获得收藏品", "次", self.relics),
            ("通过第三层【故土残躯】时已招募大于等于6名远程位干员或大于等于6名近战位干员，累计", "次", self.floor_three_six_same_position),
            ("在目标生命值不小于", "时通过第三层【故土残躯】", self.floor_three_hp),
            ("在任意时刻拥有", "个五星干员", self.best_rarity.five_star),
            ("在任意时刻拥有", "个六星干员", self.best_rarity.six_star),
        ] {
            if let Some(target) = between(condition, prefix, suffix).and_then(count) {
                return Some((value, target));
            }
        }
        if let Some((titles, times)) = between(condition, "在多局游戏中累计击败领袖【", "次")
            .and_then(|tail| tail.rsplit_once('】'))
        {
            let won = titles.split("】或【").filter_map(|name| self.bosses.get(name).copied())
                .fold(0_i64, i64::saturating_add);
            return Some((won, count(times)?));
        }
        if let Some((times, race)) = between(condition, "在多局游戏中累计使", "】敌人进入目标点")
            .and_then(|tail| tail.split_once("个【"))
        {
            return Some((*self.race_exits.get(race)?, count(times)?));
        }
        if let Some((times, race)) = between(condition, "在多局游戏中累计击败", "】敌人")
            .and_then(|tail| tail.split_once("个【"))
        {
            return Some((*self.race_kills.get(race)?, count(times)?));
        }
        if let Some((number, role)) = between(condition, "携带不小于", "干员胜利一场战斗")
            .and_then(|tail| tail.split_once('名'))
        {
            let native = PROFESSIONS.iter().find(|pair| pair.0 == role)?.1;
            return Some((self.victory_professions.get(native).copied().unwrap_or(0), count(number)?));
        }
        for (prefix, elite) in [("在不损失目标生命的情况下胜利战斗【", false), ("在不损失目标生命的情况下胜利紧急作战【", true)] {
            let Some(name) = between(condition, prefix, "】") else { continue; };
            let mut candidates = detail.records("Stages").filter_map(|row| row.table("Value")).filter(|stage| {
                stage.str("Name") == Some(name)
                    && (stage.bool("IsElite") == Some(true) || stage.i64("IsElite") == Some(1)) == elite
            });
            let id = candidates.next()?.nonempty_str("Id")?;
            if candidates.next().is_none() { return one(self.flawless_stages.contains(id)); }
        }
        None
    }
}

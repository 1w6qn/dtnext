use super::{between, count};
use crate::{common, economy::NativeResource, ending_details};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const THEME: &str = "rogue_1";
const FLOOR: &[&str] = &["rlv2", "run", "archiveFloor3"];
const ROSTER: &[&str] = &["rlv2", "run", "archiveRoster"];
const NON_BATTLE: &[&str] = &["rlv2", "run", "archiveNonBattleVisits"];
const HANDBOOK: &str = "enemy_handbook_table";
use dtnext_rules_core::character::OperatorProfession;

#[derive(Clone, Default, Deserialize, Serialize)]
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
    low_loss_wins: BTreeMap<String, i64>,
    named_kills: BTreeMap<String, i64>,
    vision_gained: i64,
    contest_plays: i64,
    gold_gained: i64,
    professions: BTreeMap<String, i64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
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
            let Some(row) = pkg.character_or_patch(id) else { continue; };
            if !dtnext_rules_core::character::record_profession(pkg, &row)
                .is_some_and(|role| OperatorProfession::by_code(&role).is_some())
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

pub(crate) fn note_roster(
    state: &mut PlayerState, pkg: &Package, game: &Value, members: &Value,
) -> RuleResult {
    if game["theme"].as_str() != Some(THEME) { return Ok(()); }
    let Some(detail) = pkg.rogue_detail(THEME).filter(|row| common::can_unlock_item(row, game)) else { return Ok(()); };
    if detail.table("ArchiveComp").and_then(|a| a.table("Relic")).is_none() { return Ok(()); }
    let mut largest = crate::ext::ext_read::<Roster>(state, ROSTER)?.unwrap_or_default();
    largest.merge(&Roster::read(pkg, members));
    crate::ext::ext_write(state, ROSTER, &largest).map(|_| ())
}

pub(crate) fn note_floor(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value, source_zone: i64,
) -> RuleResult {
    if current["game"]["theme"].as_str() != Some(THEME) { return Ok(()); }
    let Some(detail) = pkg.rogue_detail(THEME).filter(|row| common::can_unlock_item(row, &current["game"])) else { return Ok(()); };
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

pub(crate) fn note_landing(
    state: &mut PlayerState, pkg: &Package, current: &Value, kind: i64,
) -> RuleResult {
    let game = &current["game"];
    let theme = game["theme"].str_or_empty();
    if !matches!(theme, "rogue_1" | "rogue_3" | "rogue_4" | "rogue_5") { return Ok(()); }
    let zone = current["player"]["cursor"]["zone"].i64_or_zero();
    if theme == "rogue_5" && crate::portal::is_sky_zone(current, zone) { return Ok(()); }
    if !common::non_battle_node(pkg, kind)
        || !pkg.rogue_detail(theme).is_some_and(|row| common::can_unlock_item(&row, game))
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
    facts: &mut Totals, record: &Value, clear: bool,
) -> RuleResult {
    let counter = |state: &mut PlayerState, id: &str| {
        common::run_count(state, id).max(0)
    };
    let theme = current["game"]["theme"].str_or_empty();
    let castle = theme == THEME;
    let progression = |state: &mut PlayerState, key, field: &str| {
        if castle { counter(state, key) } else { record[field].i64_or_zero() }
    };
    facts.recruits = facts.recruits.saturating_add(progression(state, "hiredChars", "cntRecruitChar"));
    facts.upgrades = facts.upgrades.saturating_add(progression(state, "upgradeChar", "cntUpgradeChar"));
    facts.hope = facts.hope.saturating_add(counter(state, "hopeGained"));
    facts.relics = facts.relics.saturating_add(counter(state, "gainedRelics"));
    facts.non_battle_visits = facts.non_battle_visits
        .saturating_add(crate::ext::ext_get_i64(state, NON_BATTLE).unwrap_or(0));
    if castle {
        if let Some(resource) = NativeResource::Gold.id(detail) {
            facts.gold_spent = facts.gold_spent.saturating_add(ending_details::purchase_spent(state, resource)?);
        }
        let (coins, single_visit) = ending_details::coin_insertions(state)?;
        facts.coins = facts.coins.saturating_add(coins);
        facts.coins_one_node = facts.coins_one_node.max(single_visit);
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
    } else {
        facts.floor_three_six_same_position = facts.floor_three_six_same_position
            .saturating_add(counter(state, "zone3Qualified"));
        let gold = if theme == "rogue_4" {
            crate::rogue_4_progress::run_count(state, "goldGained")
        } else {
            counter(state, "goldGained")
        };
        facts.gold_gained = facts.gold_gained.saturating_add(gold);
        if theme == "rogue_3" {
            facts.vision_gained = facts.vision_gained.saturating_add(counter(state, "samiVisionGained"));
            facts.contest_plays = facts.contest_plays.max(ending_details::sami_contest_plays(state)?);
        }
    }

    let boss_ids = detail.table("GameConst").and_then(|row| row.list("BossIds"));
    let mut run_loss = counter(state, "nonBattleHpLost");
    let mut run_deployments = 0_i64;
    for battle in ending_details::observed_battles(state) {
        if detail.dict_record("Stages", &battle.stage).is_none() { continue; }
        let lost = battle.life_lost.unwrap_or(0);
        run_loss = run_loss.saturating_add(lost);
        facts.single_battle_loss = facts.single_battle_loss.max(lost);
        facts.healing_milli = facts.healing_milli.saturating_add(battle.healing_milli.unwrap_or(0));
        if battle.victory {
            if battle.life_left == Some(1) { facts.one_life_wins = facts.one_life_wins.saturating_add(1); }
            if let Some(loss) = battle.life_lost {
                let best = facts.low_loss_wins.entry(battle.stage).or_insert(loss);
                *best = (*best).min(loss);
            }
        }
        if battle.victory || theme == "rogue_5" {
            let mut professions = BTreeMap::<String, i64>::new();
            for member in &battle.squad {
                if let Some(role) = common::member_profession(pkg, member) {
                    *professions.entry(role).or_default() += 1;
                }
            }
            for (role, count) in professions {
                let best = facts.professions.entry(role).or_default();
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
            if castle {
                race_tags(pkg, &id, &mut facts.race_kills, amount);
            } else if matches!(id.as_str(), "enemy_1067_snslime" | "enemy_1067_snslime_2" | "enemy_2043_smsbr") {
                if let Some(name) = pkg.record(HANDBOOK, "EnemyData", &id).and_then(|row| row.nonempty_str("Name")) {
                    let total = facts.named_kills.entry(name.to_owned()).or_default();
                    *total = total.saturating_add(amount);
                }
            }
        }
        if castle {
            for (id, amount) in battle.enemy_exits {
                race_tags(pkg, &id, &mut facts.race_exits, amount);
            }
        }
        for (id, amount) in battle.deployments {
            if dtnext_rules_core::character::char_profession(pkg, &id)
                .is_some_and(|role| OperatorProfession::by_code(&role).is_some())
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
    pub(super) fn threshold(&self, detail: &Record<'_>, condition: &str) -> Option<(i64, i64)> {
        let one = |yes| Some((i64::from(yes), 1));
        if condition == "在源石锭恰好等于0时通过第三层【故土残躯】" {
            return one(self.floor_three_without_gold);
        }
        for (prefix, suffix, value) in [
            ("在多局游戏中累计治疗总量不小于", "", self.healing_milli / 1_000),
            ("在一次【北地巫师竞技】事件中，连续参与不小于", "次", self.contest_plays),
            ("在一次【微型舞台】事件中，连续投硬币不小于", "次", self.coins_one_node),
            ("在一次战斗中累计失去", "目标生命（包含战斗失败）", self.single_battle_loss),
            ("累计失去不小于", "目标生命的情况下完成游戏结局", self.clear_life_lost),
            ("累计在战斗中部署干员不小于", "次的情况下完成游戏结局", self.clear_deployments),
            ("在目标生命值不小于", "时通过第三层【故土残躯】", self.floor_three_hp),
            ("在任意时刻拥有", "个五星干员", self.best_rarity.five_star),
            ("在任意时刻拥有", "个六星干员", self.best_rarity.six_star),
        ] {
            if let Some(target) = between(condition, prefix, suffix).and_then(count) {
                return one(value >= target);
            }
        }
        for (prefix, suffix, value) in [
            ("在多局游戏中累计在事件【微型舞台】中投硬币不小于", "次", self.coins),
            ("在多局游戏中累计招募总共", "名干员", self.recruits),
            ("在多局游戏中累计进阶总共", "名干员", self.upgrades),
            ("在多局游戏中累计获得", "希望", self.hope),
            ("在多局游戏中累计获得", "抗干扰指数", self.vision_gained),
            ("在多局游戏中累计获得", "源石锭", self.gold_gained),
            ("在多局游戏中累计进入", "次非战斗节点", self.non_battle_visits),
            ("在多局游戏中累计进入", "次界园非战斗节点", self.non_battle_visits),
            ("在多局游戏中累计在商店消费", "源石锭", self.gold_spent),
            ("在多局游戏中累计损失", "目标生命", self.life_lost),
            ("在多局游戏中累计失去", "目标生命", self.life_lost),
            ("在多局游戏中累计在目标生命值为1的情况下战斗胜利", "次", self.one_life_wins),
            ("在多局游戏中累计进入", "次非战斗格", self.non_battle_visits),
            ("在多局游戏中累计获得收藏品", "次", self.relics),
        ] {
            if let Some(target) = between(condition, prefix, suffix).and_then(count) {
                return Some((value, target));
            }
        }
        if let Some((_, times)) = between(condition, "通过第三层【", "次")
            .and_then(|tail| tail.split_once("】时已招募大于等于6名远程位干员或大于等于6名近战位干员，累计"))
        {
            return Some((self.floor_three_six_same_position, count(times)?));
        }
        if let Some(names) = between(condition, "找到并消灭一个“", "”") {
            return one(names.split("”或“").any(|name| self.named_kills.contains_key(name)));
        }
        if let Some((times, name)) = between(condition, "在多局游戏中累计击败", "”")
            .and_then(|tail| tail.split_once("个“"))
        {
            return Some((self.named_kills.get(name).copied().unwrap_or(0), count(times)?));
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
            return Some((self.race_exits.get(race).copied().unwrap_or(0), count(times)?));
        }
        if let Some((times, race)) = between(condition, "在多局游戏中累计击败", "】敌人")
            .and_then(|tail| tail.split_once("个【"))
        {
            return Some((self.race_kills.get(race).copied().unwrap_or(0), count(times)?));
        }
        for suffix in ["干员胜利一场战斗", "干员完成一场战斗"] {
            if let Some((number, role)) = between(condition, "携带不小于", suffix)
                .and_then(|tail| tail.split_once('名'))
            {
                let native = OperatorProfession::by_label(role)?.code;
                return one(self.professions.get(native).copied().unwrap_or(0) >= count(number)?);
            }
        }
        let battle = [
            ("在不损失目标生命的情况下胜利战斗【", Some(false)),
            ("在不损失目标生命的情况下胜利紧急作战【", Some(true)),
            ("在不损失目标生命的情况下胜利作战【", None),
        ].into_iter().find_map(|(prefix, elite)| Some((between(condition, prefix, "】")?, elite, 0)))
            .or_else(|| {
                let (amount, name) = between(condition, "在损失不超过", "】")?.split_once("点目标生命的情况下胜利战斗【")?;
                Some((name, None, count(amount)?))
            });
        if let Some((name, elite, maximum)) = battle {
            return one(dtnext_data::record::key_values(detail.list("Stages")).any(|(id, stage)| {
                stage.str("Name") == Some(name)
                    && elite.is_none_or(|required| stage.i64("IsElite") == Some(i64::from(required)))
                    && self.low_loss_wins.get(id).is_some_and(|lost| *lost <= maximum)
            }));
        }
        None
    }
}

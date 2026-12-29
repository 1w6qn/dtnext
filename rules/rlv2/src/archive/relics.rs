//! 收藏品解锁资格和图鉴进度，实际入手由结算单独登记。
use crate::rlv2::{common, content, ending_details, ExplorationCounts};
use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn families<'a>(detail: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(detail.list("DifficultyUpgradeRelicGroups")).filter_map(|(_, group)| {
        let root = group.list("RelicData")?.find_by_i64("EquivalentGrade", 0)?.nonempty_str("RelicId")?;
        Some((root, group))
    })
}

pub(in crate::rlv2) fn unlocked(state: &mut PlayerState, theme: &str, id: &str) -> bool {
    state.get_i64(&["rlv2", "outer", theme, "collect", "relic", id, "state"]).is_some_and(|n| n > 0)
}

pub(in crate::rlv2) fn unavailable<'a>(
    state: &mut PlayerState, detail: &Record<'a>, current: &Value, theme: &str,
) -> BTreeSet<&'a str> {
    let game = &current["game"];
    let start = game["start"].i64_or_zero();
    let challenge = game["mode"] == "CHALLENGE";
    let mut held: BTreeSet<_> = current["inventory"]["relic"].object_values()
        .filter_map(|item| item["id"].as_str()).collect();
    if theme == "rogue_5" {
        // 易与离店后仍保留未购商品，同一件藏品不能同时出现在另一处。
        held.extend(current["module"]["sky"]["zones"].object_values()
            .flat_map(|zone| zone["nodes"].object_values())
            .flat_map(|node| node["shopGoodIds"].array_items())
            .filter_map(Value::as_str));
    }
    let archive = state.object_row(&["rlv2", "outer", theme, "collect", "relic"]);
    let rows = detail.table("ArchiveComp").and_then(|row| row.table("Relic")).and_then(|row| row.list("Relic"));
    let mut locked = BTreeSet::new();
    for (id, row) in key_values(rows) {
        if held.contains(id) || !common::enrollment_open(detail, row.str("EnrollId"), start)
            || !challenge && !archive.as_ref().and_then(|rows| rows.member(id))
                .and_then(|entry| entry.get_i64("state")).is_some_and(|n| n > 0)
        {
            locked.insert(id);
        }
    }
    // 池里只放基础编号，抽中后才按难度换档。持有任一档都要排除整组。
    for (root, group) in families(detail) {
        for id in group.records("RelicData").filter_map(|row| row.nonempty_str("RelicId")) {
            if id != root {
                locked.insert(id);
            }
            if held.contains(id) {
                locked.insert(root);
            }
        }
    }
    locked
}

pub(in crate::rlv2) fn pool(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, theme: &str,
) -> Vec<String> {
    let locked = unavailable(state, detail, current, theme);
    crate::rlv2::scene::item_pool(detail, theme, "relic").into_iter()
        .filter(|id| !locked.contains(id.as_str()))
        .filter(|id| theme != "rogue_5" || !crate::rlv2::rogue_5_mechanics::reserved_for_shop(id))
        .collect()
}

mod observations {
    use super::{between, count};
    use crate::rlv2::{common, economy::NativeResource, ending_details};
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

    pub(in crate::rlv2) fn note_roster(
        state: &mut PlayerState, pkg: &Package, game: &Value, members: &Value,
    ) -> RuleResult {
        if game["theme"].as_str() != Some(THEME) { return Ok(()); }
        let Some(detail) = pkg.rogue_detail(THEME).filter(|row| common::can_unlock_item(row, game)) else { return Ok(()); };
        if detail.table("ArchiveComp").and_then(|a| a.table("Relic")).is_none() { return Ok(()); }
        let mut largest = crate::ext::ext_read::<Roster>(state, ROSTER)?.unwrap_or_default();
        largest.merge(&Roster::read(pkg, members));
        crate::ext::ext_write(state, ROSTER, &largest).map(|_| ())
    }

    pub(in crate::rlv2) fn note_floor(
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

    pub(in crate::rlv2) fn note_landing(
        state: &mut PlayerState, pkg: &Package, current: &Value, kind: i64,
    ) -> RuleResult {
        let game = &current["game"];
        let theme = game["theme"].str_or_empty();
        if !matches!(theme, "rogue_1" | "rogue_3" | "rogue_4" | "rogue_5") { return Ok(()); }
        let zone = current["player"]["cursor"]["zone"].i64_or_zero();
        if theme == "rogue_5" && crate::rlv2::portal::is_sky_zone(current, zone) { return Ok(()); }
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
                crate::rlv2::rogue_4_progress::run_count(state, "goldGained")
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
}
pub(in crate::rlv2) use observations::{note_floor, note_landing, note_roster};

fn totals(theme: &str) -> [&str; 4] {
    ["rlv2", "progress", theme, "authoredRelicFacts"]
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Totals {
    observations: observations::Totals,
    victories: i64,
    small_squad_at_lock: bool,
    scene_visits: BTreeMap<String, i64>,
    passed: BTreeSet<String>,
    largest_squad_capacity: i64,
    cleared_bands: BTreeSet<String>,
    clear_roster: i64,
    clear_gold: i64,
    clear_hope: i64,
    clear_hope_max: i64,
}

fn between<'a>(text: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix)?.strip_suffix(suffix)
}
fn count(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<i64>().ok()).flatten().filter(|n| *n > 0)
}

fn threshold(
    detail: &Record<'_>, outer: &Value, facts: &Totals, text: &str,
) -> Option<(i64, i64)> {
    let one = |yes| Some((i64::from(yes), 1));
    if let Some((key, goal)) = crate::rlv2::trader::investment_goal(text) {
        return one(outer["bank"][key].i64_or_zero() >= goal);
    }
    if let Some((name, times)) = between(text, "在“印象重建”中固化【", "次")
        .and_then(|tail| tail.split_once("】节点"))
    {
        let kind = match name { "诡意行商" => "BATTLE_SHOP", "去伪存真" => "ALCHEMY", _ => return None };
        let unlocked = outer["collect"]["nodeUpgrade"][kind]["unlockList"].array_items().count();
        return one(unlocked as i64 >= count(times)?);
    }
    if let Some(name) = between(text, "选择【", "】完成游戏结局") {
        let mut bands = key_values(detail.list("Items")).filter(|(_, row)| {
            row.str("Name") == Some(name) && content::item_type_name(row) == Some("BAND")
        });
        let (id, _) = bands.next()?;
        if bands.next().is_some() { return None; }
        return one(facts.cleared_bands.contains(id) || outer["record"]["bandCnt"][id].object_entries().any(|(ending, count)| {
            count.i64_or_zero() > 0 && detail.dict_record("Endings", ending).is_some()
        }));
    }
    if let Some((floor, name)) = between(text, "通过第", "】").and_then(|tail| tail.split_once("层【")) {
        let digit = match floor {
            "一" => 1, "二" => 2, "三" => 3, "四" => 4, "五" => 5, "六" => 6, _ => return None,
        };
        let id = format!("zone_{digit}");
        if detail.dict_record("Zones", &id)?.str("Name") != Some(name) { return None; }
        return one(facts.passed.contains(&id)
            || facts.passed.contains(&format!("{id}_b")) && detail.dict_record("Zones", &format!("{id}_b"))
                .is_some_and(|zone| zone.str("Name") == Some(name)));
    }
    if let Some(target) = between(text, "在多局游戏中累计胜利", "场战斗").and_then(count) {
        return Some((facts.victories, target));
    }
    if let Some((title, times)) = between(text, "在多局游戏中累计进入事件【", "次")
        .and_then(|tail| tail.split_once('】'))
    {
        // A defined scene title can occur in several pages of one encounter.
        // The accepted trace counts the title only once per real visit.
        let exists = detail.records("ChoiceScenes").filter_map(|row| row.table("Value"))
            .any(|row| row.str("Title") == Some(title));
        if exists { return Some((facts.scene_visits.get(title).copied().unwrap_or(0), count(times)?)); }
    }
    for (prefix, suffix, value) in [
        ("在任意时刻拥有不小于", "个可携带干员数", facts.largest_squad_capacity),
        ("拥有不小于", "名干员时完成游戏结局", facts.clear_roster),
        ("剩余不小于", "源石锭时完成游戏结局", facts.clear_gold),
        ("剩余不小于", "点希望时完成游戏结局", facts.clear_hope),
        ("拥有不小于", "点以上希望上限时完成游戏结局", facts.clear_hope_max),
    ] {
        if let Some(target) = between(text, prefix, suffix).and_then(count) {
            return one(value >= target);
        }
    }
    None
}

pub(in crate::rlv2) fn record(
    state: &mut PlayerState, pkg: &Package, current: &Value, outer: &mut Value,
    brief: &Value, record: &Value, success: bool, now: i64,
) -> RuleResult {
    let theme = current["game"]["theme"].str_or_empty();
    if theme == "rogue_2" { return Ok(()); }
    let detail = &common::theme_detail(pkg, theme)?;
    if !common::can_unlock_item(detail, &current["game"]) { return Ok(()); }

    let previous = crate::ext::ext_read::<Totals>(state, &totals(theme))?.unwrap_or_default();
    let mut facts = previous.clone();
    let steps = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
    facts.small_squad_at_lock |= steps.object_values().any(|row| {
        let battle = &row["battle"];
        battle["stage"].as_str() == Some("ro1_b_7")
            && battle["squadChars"].as_array().is_some_and(|squad| squad.len() <= 8)
    });
    if let Some(wins) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        facts.victories = facts.victories.saturating_add(common::sum_counts(&wins));
    }
    for (title, visits) in ending_details::visited_scenes(state, detail)? {
        let count = facts.scene_visits.entry(title).or_default();
        *count = count.saturating_add(visits);
    }
    facts.passed.extend(ending_details::passed_regions(state)?);
    if let Some(zones) = crate::ext::ext_get(state, &["rlv2", "run", "clearedZones"]) {
        facts.passed.extend(zones.object_entries().filter(|(_, n)| n.i64_or_zero() > 0).map(|(id, _)| id.clone()));
    }
    facts.largest_squad_capacity = facts.largest_squad_capacity.max(common::run_count(state, "maxCapacity"));
    facts.largest_squad_capacity = facts.largest_squad_capacity.max(current["player"]["property"]["capacity"].i64_or_zero());
    let fresh_clear = success && brief["ending"].as_str().is_some_and(|id| detail.dict_record("Endings", id).is_some());
    if fresh_clear {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            facts.cleared_bands.insert(content::normal_band_id(detail, band).to_owned());
        }
        if let Some(id) = brief["endZoneId"].as_str().filter(|id| detail.dict_record("Zones", id).is_some()) {
            facts.passed.insert(id.to_owned());
        }
        let end = &brief["endProperty"];
        facts.clear_gold = facts.clear_gold.max(end["gold"].i64_or_zero());
        facts.clear_hope_max = facts.clear_hope_max.max(end["populationMax"].i64_or_zero());
        facts.clear_hope = facts.clear_hope.max(end["populationMax"].i64_or_zero().saturating_sub(end["populationCost"].i64_or_zero()));
        let roster = current["troop"]["chars"].as_object().map_or(0, |chars| chars.len() as i64);
        facts.clear_roster = facts.clear_roster.max(roster);
    }
    observations::accumulate(state, pkg, detail, current, &mut facts.observations, record, fresh_clear)?;
    crate::ext::ext_write(state, &totals(theme), &facts)?;
    let ending = brief["ending"].as_str().filter(|_| fresh_clear);
    project_facts(state, detail, theme, outer, &facts, &previous, ending, now);
    Ok(())
}

pub(super) fn project(
    state: &mut PlayerState, detail: &Record<'_>, theme: &str, outer: &mut Value, now: i64,
) -> RuleResult {
    let facts = crate::ext::ext_read::<Totals>(state, &totals(theme))?.unwrap_or_default();
    project_facts(state, detail, theme, outer, &facts, &facts, None, now);
    Ok(())
}

// 这些条目在内容包中只写了“？？？”，前置结局取对应主题的 PRTS 图鉴。
fn hidden_ending(id: &str) -> Option<&'static str> {
    Some(match id {
        "rogue_1_relic_q32" | "rogue_1_relic_m19" | "rogue_1_relic_m20" | "rogue_1_relic_m21" => "ro_ending_2",
        "rogue_1_relic_sp07" => "ro_ending_3",
        "rogue_1_relic_n16" => "ro_ending_4",
        "rogue_3_relic_fight_10" => "ro3_ending_1",
        "rogue_3_relic_fight_11" | "rogue_3_relic_boss_2" | "rogue_3_relic_boss_2b" => "ro3_ending_2",
        "rogue_3_relic_legacy_170" => "ro3_ending_3",
        "rogue_3_relic_fight_29" => "ro3_ending_4",
        "rogue_4_relic_fight_16" => "ro4_ending_1",
        "rogue_4_relic_legacy_149" => "ro4_ending_2",
        "rogue_4_relic_fight_5" => "ro4_ending_3",
        "rogue_5_relic_legacy_19" | "rogue_5_relic_fight_4" | "rogue_5_relic_explore_2"
        | "rogue_5_relic_final_1" | "rogue_5_relic_final_2" => "ro5_ending_2",
        "rogue_5_relic_blockg_3" => "ro5_ending_3",
        _ => return None,
    })
}

fn project_facts(
    state: &mut PlayerState, detail: &Record<'_>, theme: &str, outer: &mut Value, facts: &Totals,
    previous: &Totals, ending: Option<&str>, now: i64,
) {
    let Some(archive) = detail.table("ArchiveComp").and_then(|row| row.table("Relic")) else { return };
    let counts = ExplorationCounts::load(state, theme);
    let clears: BTreeSet<_> = key_values(detail.list("Endings"))
        .filter_map(|(id, _)| (ending == Some(id) || counts.cleared(outer, id)).then_some(id)).collect();
    let items: BTreeMap<_, _> = key_values(detail.list("Items"))
        .filter(|(_, item)| content::item_type_name(item) == Some("RELIC"))
        .collect();
    for (id, entry) in key_values(archive.list("Relic")) {
        if outer["collect"]["relic"][id]["state"].i64_or_zero() >= 1
            || !common::enrollment_open(detail, entry.str("EnrollId"), now)
        { continue; }
        let Some(item) = items.get(id) else { continue };
        let rule = match id {
            "rogue_1_relic_c13" | "rogue_1_relic_c14" | "rogue_1_relic_c15" | "rogue_1_relic_c16" => "完成游戏结局",
            // 官表把第二层误写成第五层的“无瑕花园”。
            "rogue_3_relic_legacy_99" => "通过第二层【密静林地】",
            _ => item.nonempty_str("UnlockCondDesc").unwrap_or_default(),
        };
        let expansion = rule.starts_with("【内容拓展");
        let body = rule.split_once("】后，").filter(|_| expansion).map_or(rule, |(_, text)| text);
        let condition = |totals: &Totals| {
            let met = match body {
                "" => true,
                "？？？" if id == "rogue_1_relic_sp03" => totals.small_squad_at_lock,
                "？？？" => clears.contains(hidden_ending(id)?),
                "完成游戏结局" => !clears.is_empty(),
                _ if expansion && body.replace(char::is_whitespace, "") == "完成一次游戏结局" => {
                    ending.is_some() || outer["record"]["history"].array_items().any(|row| {
                        row["result"].as_i64() == Some(1)
                            && matches!(row["mode"].as_str(), Some("NORMAL" | "HARD"))
                            && row["endTs"].as_i64().is_some_and(|ts| common::enrollment_open(detail, entry.str("EnrollId"), ts))
                    })
                }
                _ => return threshold(detail, outer, totals, body)
                    .or_else(|| totals.observations.threshold(detail, body)),
            };
            Some((i64::from(met), 1))
        };
        let Some((mut value, target)) = condition(facts) else { continue };
        if target > 1 {
            let saved = &outer["collect"]["relic"][id]["progress"];
            let progress = if saved[1].as_i64() == Some(target) { saved[0].i64_or_zero() } else { 0 };
            if let Some((before, _)) = condition(previous) {
                let delta = value.saturating_sub(before).max(0);
                // 拓展条件从开放后开始累计，导入的已有进度只叠加本局增量。
                let accumulated = progress.saturating_add(delta);
                value = if expansion { accumulated } else { value.max(accumulated) };
            }
        }
        outer["collect"]["relic"][id] = if value >= target {
            json!({"state":1,"progress":null})
        } else {
            json!({"state":0,"progress":[value,target]})
        };
    }
    // 难度变体共用解锁资格，是否已入手逐项保存。
    for (root, group) in families(detail) {
        if outer["collect"]["relic"][root]["state"].i64_or_zero() < 1 { continue; }
        for member in group.records("RelicData") {
            let Some(id) = member.nonempty_str("RelicId") else { continue };
            let entry = &mut outer["collect"]["relic"][id];
            if entry["state"].i64_or_zero() < 1 {
                *entry = json!({"state":1,"progress":null});
            }
        }
    }
}

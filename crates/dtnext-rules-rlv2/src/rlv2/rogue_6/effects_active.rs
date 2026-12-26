//! The original band and difficulty effects are independent sources.

pub(in crate::rlv2) mod bands {
    use crate::rlv2::content::RogueTables;
    use crate::rlv2::buffs::{ActiveEffects, EffectQuery, Phase, Stack, View};
    use std::collections::BTreeSet;
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::{EV_STORY, has_relic};
    use crate::rlv2::recruit_effects::HopeProfession;
    use crate::rlv2::{
        RelicBuff, add_property_i64, pick_n, recruit,
        rng_below, seed,
    };
    use dtnext_rules_core::character::GAME_DATA_TABLE;
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, record_profession};
    use crate::ext::{ext_get, ext_get_i64, ext_get_str, ext_set, ext_set_i64};
    use dtnext_rules_core::random::SeededRng;

    const THEME: &str = "rogue_6";
    const RIVER_RITE: &str = "rogue_6_relic_fight_22";
    const GEOLOGY_NOTES: &str = "rogue_6_relic_cargo_14";
    const TREAD: &str = "rogue_6_relic_cargo_20";
    const CHESSBOX: &str = "rogue_6_relic_cargo_22";
    const FAILURE_RELIC: &str = "rogue_6_relic_fight_29";
    const BAND_DIRECT: &str = "UPGRADE_BUFF";
    const TICKET_DIRECT: &str = "UPGRADE_BONUS";

    pub(in crate::rlv2) const DIRECT_RECRUITS_USED: &[&str] = &["rlv2", "run", "bandDirectRecruitsUsed"];
    const GEOLOGY_NODE_TYPES: &[&str] = &["rlv2", "run", "bandGeologyNodeTypes"];

    fn entered_path(map_key: &str) -> [&str; 4] {
        ["rlv2", "run", "bandZoneEntries", map_key]
    }

    fn reveal_paid_path(zone_id: &str) -> [&str; 4] {
        ["rlv2", "run", "bandZoneRevealPaid", zone_id]
    }

    fn is_rogue_6(current: &Value) -> bool {
        current["game"]["theme"].as_str() == Some(THEME)
    }

    fn held_effects(pkg: &Package, current: &Value, phase: Phase, id: &str) -> ActiveEffects {
        // These named features have always been presence-based, even for used
        // inventory slots. Do not broaden them to any held source with the same key.
        let view = View::new(THEME);
        if is_rogue_6(current) && has_relic(current, id) {
            view.with_package(pkg).definition(phase, id)
        } else {
            view.definition(phase, id)
        }
    }

    pub(in crate::rlv2) struct RecruitEffects {
        buffs: Vec<RelicBuff>,
        direct_recruits_used: i64,
    }

    pub(in crate::rlv2) fn recruit_effect(
        pkg: &Package,
        current: &Value,
        direct_recruits_used: i64,
    ) -> RecruitEffects {
        let buffs = if is_rogue_6(current) {
            View::new(THEME).with_package(pkg).with_current(current)
                .bands(Phase::Recruit, false).into_buffs().collect()
        } else {
            Vec::new()
        };
        RecruitEffects {
            buffs,
            direct_recruits_used: direct_recruits_used.max(0),
        }
    }


    fn text_contains(buff: &RelicBuff, name: &str, value: &str) -> bool {
        buff.label_value(name).is_some_and(|list| list.split(',').any(|item| item.trim() == value))
    }

    fn applies_to_char(pkg: &Package, buff: &RelicBuff, char: &Record<'_>) -> bool {
        let rarity = char
            .i64("Rarity")
            .and_then(|v| pkg.enum_name("enum__Torappu_RarityRank", v));
        if !rarity.is_some_and(|rarity| text_contains(buff, "rarity", rarity)) {
            return false;
        }
        if buff.label_value("sub_profession").is_some() {
            return char
                .str("SubProfessionId")
                .is_some_and(|id| text_contains(buff, "sub_profession", id));
        }
        record_profession(pkg, char)
            .is_some_and(|profession| text_contains(buff, "profession", profession))
    }

    impl RecruitEffects {
        /// 返回有符号增量；与难度、培训等希望修正汇总后再下限钳位。
        pub(in crate::rlv2) fn hope_delta(
            &self, pkg: &Package, char_id: &str, alternative_professions: &[HopeProfession<'_>],
            best_profession_only: bool, upgrading: bool,
        ) -> i64 {
            if self.buffs.is_empty() {
                return 0;
            }
            let char = some_or!(pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id), return 0);
            let deltas = self.buffs
                .iter()
                .filter(|buff| {
                    matches!(
                        (upgrading, buff.key.as_str()),
                        (false, "recruit_cost" | "recruit_cost_sub_profession")
                            | (true, "upgrade_cost" | "upgrade_cost_sub_profession")
                    ) && (applies_to_char(pkg, buff, &char)
                        || (buff.num("delta").is_some_and(|delta| delta < 0.)
                            && char.i64("Rarity").and_then(|v| pkg.enum_name("enum__Torappu_RarityRank", v))
                                .is_some_and(|rarity| text_contains(buff, "rarity", rarity))
                            && alternative_professions.iter().any(|form| {
                                if buff.label_value("sub_profession").is_some() {
                                    form.sub_profession.as_deref()
                                        .is_some_and(|id| text_contains(buff, "sub_profession", id))
                                } else {
                                    form.profession.is_some_and(|id| text_contains(buff, "profession", id))
                                }
                            })))
                })
                .filter_map(|buff| buff.num("delta").map(|delta| delta as i64))
                ;
            if best_profession_only {
                let (sum, best) = deltas.fold((0_i64, 0_i64), |(sum, best), delta| {
                    if delta < 0 { (sum, best.min(delta)) } else { (sum.saturating_add(delta), best) }
                });
                sum.saturating_add(best)
            } else {
                deltas.sum()
            }
        }

        pub(in crate::rlv2) fn allows_direct_recruit(&self, pkg: &Package, candidate: &Value) -> bool {
            if candidate["isUpgrade"].as_bool() == Some(true)
                || !matches!(
                    candidate["type"].as_str(),
                    Some("NORMAL" | "THIRD_LOW" | BAND_DIRECT | TICKET_DIRECT)
                )
            {
                return false;
            }
            let Some(buff) = self.buffs.iter().find(|buff| {
                buff.key == "limited_direct_upgrade"
                    && self.direct_recruits_used < buff.num("limit").unwrap_or_default() as i64
                    && buff.num("count").unwrap_or_default() > 0.
                    && buff.num("pr") == Some(1.)
            }) else {
                return false;
            };
            candidate["charId"]
                .as_str()
                .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
                .is_some_and(|char| applies_to_char(pkg, buff, &char))
        }

        /// 为普通自有候选投影直升；在临时候选的类型确定之后调用，且不超过账号养成。
        pub(in crate::rlv2) fn project_direct_recruit(
            &self,
            pkg: &Package,
            source: &Value,
            candidate: &mut Value,
        ) {
            if source["charId"] != candidate["charId"] || !self.allows_direct_recruit(pkg, candidate) {
                return;
            }
            recruit::project_direct_upgrade(source, candidate);
            if candidate["type"].as_str() != Some(TICKET_DIRECT) {
                candidate["type"] = json!(BAND_DIRECT);
            }
        }

        /// 允许先打开多张券，但后结算的候选不能沿用已被其他券消耗的分队直升。
        /// 仅撤销分队标记，不影响招募券自身的直升。
        pub(in crate::rlv2) fn reconcile_direct_recruit(
            &self,
            pkg: &Package,
            source: &Value,
            candidate: &mut Value,
        ) -> RuleResult {
            if candidate["type"].as_str() != Some(BAND_DIRECT)
                || source["charId"] != candidate["charId"]
                || self.allows_direct_recruit(pkg, candidate)
            {
                return Ok(());
            }
            let rarity = source["charId"].as_str()
                .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
                .and_then(|row| dtnext_rules_core::character::character_rarity(&row))
                .or_internal("干员稀有度配置无效")?;
            let max_levels = pkg.root(GAME_DATA_TABLE)
                .and_then(|record| record.int_lists("MaxLevel"))
                .or_internal("干员等级上限配置缺失")?;
            let baseline = recruit::build_recruit_candidate(source, 0, rarity, 0, &max_levels)
                .or_internal("干员精一等级上限缺失")?;
            for field in [
                "type",
                "evolvePhase",
                "level",
                "exp",
                "upgradeLimited",
                "upgradePhase",
            ] {
                candidate[field] = baseline[field].clone();
            }
            Ok(())
        }

    }

    pub(in crate::rlv2) fn ordinary_battle_rewards(
        detail: &Record<'_>,
        stage: &str,
        gold: i64,
        now: i64,
        battle_id: &str,
        rewards: &mut Vec<Value>,
    ) {
        let mut add = |id: &str, count: i64| {
            let index = rewards.len();
            rewards.push(json!({"index":index,"done":0,"items":[{"id":id,"count":count,"sub":0}]}));
        };
        if gold > 0 {
            add("rogue_6_gold", gold);
        }
        if stage.starts_with("ro6_duel_") {
            return;
        }
        let mut rng = SeededRng::new(seed(now, THEME, &format!("battle-ticket|{battle_id}")));
        let tickets = recruit::profession_tickets(detail, THEME);
        if let Some(id) = tickets.get(rng_below(&mut rng, tickets.len())) {
            add(id, 1);
        }
    }

    pub(in crate::rlv2) fn command_recovery(
        pkg: &Package,
        current: &Value,
        property: &mut Value,
        earn: &mut Value,
    ) {
        let recover = EffectQuery::new("battle_extra_reward", "count", Stack::Sum)
            .with_label("id", "rogue_6_hp");
        let shield = EffectQuery::new("battle_extra_drop", "count", Stack::Sum)
            .with_label("id", "rogue_6_shield");
        let bands = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::AfterBattle, false);
        for buff in bands.into_buffs() {
            if recover.matches(&buff) {
                let hp = &mut property["hp"];
                let before = hp["current"].i64_or_zero();
                let max = hp["max"].as_i64().unwrap_or(before);
                let after = before.saturating_add(buff.num("count").unwrap_or_default() as i64).min(max);
                hp["current"] = json!(after);
                earn["hp"] = json!(earn["hp"].i64_or_zero() + after - before);
            } else if shield.matches(&buff) {
                let before = property["shield"].i64_or_zero();
                if before < buff.num("has_less").unwrap_or_default() as i64 {
                    let amount = buff.num("count").unwrap_or_default() as i64;
                    property["shield"] = json!(before.saturating_add(amount));
                    earn["shield"] = json!(earn["shield"].i64_or_zero() + amount);
                }
            }
        }
    }

    pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value) -> Vec<Value> {
        [
            (RIVER_RITE, "global_buff_normal"),
            (CHESSBOX, "level_char_limit_add"),
            (FAILURE_RELIC, "char_attribute_mul"),
        ]
        .into_iter()
        .flat_map(|(id, key)| {
            held_effects(pkg, current, Phase::Battle, id)
                .into_buffs()
                .filter(move |buff| buff.key == key)
        })
        .map(RelicBuff::into_rune)
        .collect()
    }

    #[derive(Default)]
    struct ZoneEntryEffects {
        gold: i64,
        mercenary_count: usize,
    }

    fn zone_entry_effects(pkg: &Package, current: &Value, zone_id: &str) -> ZoneEntryEffects {
        let mut effects = ZoneEntryEffects::default();
        for (relic, item) in [(TREAD, "rogue_6_gold"), (CHESSBOX, "employ_6star")] {
            let active = held_effects(pkg, current, Phase::EnterFloor, relic);
            let query = EffectQuery::new("zone_into_reward", "count", Stack::Sum)
                .with_label("zone", zone_id).with_label("id", item);
            for count in active.numbers(query).map(|n| n as i64) {
                if relic == TREAD {
                    effects.gold += count.max(0);
                } else {
                    effects.mercenary_count += count.max(0) as usize;
                }
            }
        }
        effects
    }

    fn zone_mercenary_ids(pkg: &Package, current: &Value, count: usize, seed: u64) -> Vec<String> {
        if count == 0 || !is_rogue_6(current) {
            return Vec::new();
        }
        let items = some_or!(pkg.rogue_detail(THEME).and_then(|detail| detail.list("Items")), return Vec::new());
        let pool: BTreeSet<_> = items.records()
            .filter_map(|row| {
                let id = row.str("Key")?;
                (row.table("Value")?.i64("Type") == Some(50)
                    && pkg
                        .record(CHARACTER_TABLE, CHARS_CONTAINER, id)?
                        .i64("Rarity")
                        == Some(5)
                    && !crate::rlv2::mercenary::in_troop(current, id, false))
                .then(|| id.to_owned())
            })
            .collect();
        pick_n(seed, &pool.into_iter().collect::<Vec<_>>(), count)
    }

    /// 在 enter_floor 已投影地图后调用；传 cursor.zone，不是楼层号。首层先处理开局奖励与初始干员。
    /// 返回局内队伍是否改变；佣兵直接写入候选队伍，和商店招募使用同样的实例结构。
    pub(in crate::rlv2) fn on_enter_floor(
        state: &mut PlayerState,
        pkg: &Package,
        current: &mut Value,
        player: &mut Value,
        zone: i64,
        recalled: bool,
        now: i64,
    ) -> RuleResult<bool> {
        if !is_rogue_6(current)
            || !(1000..=1005).contains(&zone)
            || (!has_relic(current, CHESSBOX) && !has_relic(current, TREAD))
        {
            return Ok(false);
        }
        let key = zone.to_string();
        let projected = current["map"]["zones"][&key]["id"]
            .as_str().or_internal("黑流树海分队进层时缺少区域 ID")?;
        let zone_id = if recalled && projected == "zone_4" {
            "zone_4_1"
        } else {
            projected
        };
        let entry = entered_path(&key);
        if ext_get_str(state, &entry).as_deref() == Some(zone_id) {
            return Ok(false);
        }
        let effects = zone_entry_effects(pkg, current, zone_id);
        let ids = zone_mercenary_ids(
            pkg,
            current,
            effects.mercenary_count,
            seed(now, THEME, &format!("band-employ|{key}|{zone_id}")),
        );
        let mut chars = None;
        if !ids.is_empty() {
            let mut next = current["troop"]["chars"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let first = recruit::next_troop_inst(state, &next)?;
            for (offset, id) in ids.iter().enumerate() {
                let inst = first.checked_add(offset as i64).or_internal("对局干员实例编号已耗尽")?;
                let character = crate::rlv2::mercenary::character(pkg, id, inst)
                    .or_internal("黑流树海应急干员定义缺失")?;
                next.insert(inst.to_string(), character);
            }
            chars = Some(next);
        }
        ext_set(state, &entry, json!(zone_id))?;
        if let Some(chars) = chars {
            current["troop"]["chars"] = Value::Object(chars);
        }
        if effects.gold > 0 {
            add_property_i64(player, "gold", effects.gold);
        }
        on_zone_revealed(state, pkg, current, player, zone, &current["map"])?;
        Ok(!ids.is_empty())
    }

    /// 加工品移动提交后、自然揭露之后执行；随机选择仍隐藏的节点，不将其标记为已访问。
    pub(in crate::rlv2) fn vehicle_reveals(
        pkg: &Package,
        current: &Value,
        nodes: &Map<String, Value>,
        seed: u64,
    ) -> Vec<String> {
        let active = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::VehicleMove, false);
        let count = active.rows("random_node_clear_on_vehicle_move").next()
            .and_then(|buff| buff.num("count"))
            .unwrap_or_default() as usize;
        if count == 0 {
            return Vec::new();
        }
        let mut hidden: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| matches!(node["visibility"].as_i64(), Some(1 | 2)))
            .map(|(id, _)| id.clone())
            .collect();
        hidden.sort_unstable();
        pick_n(seed, &hidden, count)
    }

    /// 节点揭露落入候选 map 后调用，不要求当前操作使用了加工品。
    /// map 可与 current.map 分离；同一个区域只发一次，追忆的 zone_4_1 独立。
    pub(in crate::rlv2) fn on_zone_revealed(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
        player: &mut Value,
        zone: i64,
        map: &Value,
    ) -> RuleResult<i64> {
        if !is_rogue_6(current) || !(1000..=1005).contains(&zone) || !has_relic(current, TREAD) {
            return Ok(0);
        }
        let key = zone.to_string();
        let area = &map["zones"][&key];
        let nodes = some_or!(area["nodes"].as_object(), return Ok(0));
        if nodes.is_empty()
            || nodes
                .values()
                .any(|node| node["visibility"].as_i64() != Some(0))
        {
            return Ok(0);
        }
        let entered = ext_get(state, &entered_path(&key));
        let zone_id = some_or!(entered.as_ref().and_then(Value::as_str).or_else(|| area["id"].as_str()), return Ok(0));
        let paid = reveal_paid_path(zone_id);
        if ext_get_i64(state, &paid).unwrap_or_default() != 0 {
            return Ok(0);
        }
        let source = held_effects(pkg, current, Phase::Map, TREAD);
        let target = EffectQuery::new("zone_clear_reward", "count", Stack::First)
            .with_label("zone_id", zone_id).with_label("id", "rogue_6_gold");
        let gold = source.rows("zone_clear_reward").find(|buff| target.matches(buff))
            .and_then(|buff| buff.num("count"))
            .unwrap_or_default() as i64;
        if gold > 0 {
            ext_set_i64(state, &paid, 1)?;
            add_property_i64(player, "gold", gold);
        }
        Ok(gold)
    }

    /// 在节点探访时记真实节点类别（不是迷雾显示类型或流窜居民临时覆盖）。
    /// PRTS 拟造物质编目 r450947 的已观测类别；同名的剧情节点只算一类。
    fn geology_node_kind(pkg: &Package, node_type: i64) -> Option<i64> {
        match pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
            Some("STORY_HIDDEN") => Some(EV_STORY),
            Some(
                "BATTLE_NORMAL" | "BATTLE_ELITE" | "BATTLE_SAVAGE" | "BATTLE_BOSS" | "SCRAP_SHOP"
                | "BATTLE_SHOP" | "EMPLOY" | "DOOR" | "LIGHT" | "FINAL" | "EVACUATE" | "EMPTY"
                | "STORY" | "PORTAL" | "INCIDENT" | "SACRIFICE" | "REST" | "DUEL" | "WISH"
                | "EXPEDITION",
            ) => Some(node_type),
            _ => None,
        }
    }

    fn geology_node_types(state: &mut PlayerState) -> BTreeSet<i64> {
        match ext_get(state, GEOLOGY_NODE_TYPES) {
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_i64).collect(),
            _ => BTreeSet::new(),
        }
    }

    pub(in crate::rlv2) fn record_geology_nodes(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
        kinds: impl IntoIterator<Item = i64>,
    ) -> RuleResult {
        if !is_rogue_6(current) || !has_relic(current, GEOLOGY_NOTES) {
            return Ok(());
        }
        let mut seen = geology_node_types(state);
        let before = seen.len();
        seen.extend(
            kinds
                .into_iter()
                .filter_map(|kind| geology_node_kind(pkg, kind)),
        );
        if before != seen.len() {
            ext_set(state, GEOLOGY_NODE_TYPES, json!(seen))?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn project_geology(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
        if !has_relic(current, GEOLOGY_NOTES) {
            return;
        }
        let layers = geology_stacks(state, pkg, current);
        if let Some(relics) = current["inventory"]["relic"].as_object_mut() {
            for relic in relics
                .values_mut()
                .filter(|relic| relic["id"].as_str() == Some(GEOLOGY_NOTES))
            {
                relic["layer"] = json!(layers);
            }
        }
    }

    pub(in crate::rlv2) fn geology_stacks(state: &mut PlayerState, pkg: &Package, current: &Value) -> usize {
        held_effects(pkg, current, Phase::Map, GEOLOGY_NOTES)
            .rows("layer_meet_node_types").next()
            .and_then(|buff| buff.num("max"))
            .map_or(0, |max| geology_node_types(state).len().min(max as usize))
    }

    pub(in crate::rlv2) fn note_geology_reward_modifier(
        state: &mut PlayerState, pkg: &Package, current: &Value, receipt: &str,
    ) -> RuleResult {
        let layers = geology_stacks(state, pkg, current);
        if layers > 0 {
            // This changes the probability of the base collectible, not its count.
            crate::rlv2::rogue_6::reward_pools::defer(state, "battlePoolModifier", receipt,
                &format!("{GEOLOGY_NOTES}:{layers}"), "drop_extra_pool", None)?;
        }
        Ok(())
    }
}

pub(in crate::rlv2) mod difficulty {
    //! Difficulties 的附加条件累计生效，BossValue 只读所选档。

    use crate::rlv2::add_property_i64;
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::runes::Runes;

    const THEME: &str = "rogue_6";
    const DOG_EXIT_EVENT: &str = "rogue_6_level_11";
    const REGIONS_ENTERED: &[&str] = &["rlv2", "run", "blackstreamRegionsEntered"];

    #[derive(Default)]
    pub(in crate::rlv2) struct DifficultyEffects(std::sync::Arc<crate::rlv2::difficulty_effects::Effects>);

    impl DifficultyEffects {
        pub(in crate::rlv2) fn for_run(pkg: &Package, current: &Value) -> Self {
            let game = &current["game"];
            if game["theme"].as_str() != Some(THEME) {return Self::default();}
            let (Some(mode),Some(grade))=(game["mode"].as_str(),game["modeGrade"].as_i64()) else {return Self::default();};
            Self::for_mode(pkg,mode,grade)
        }
        pub(in crate::rlv2) fn for_mode(pkg:&Package,mode:&str,grade:i64)->Self {
            if !matches!(mode,"NORMAL"|"MONTH_TEAM") {return Self::default();}
            Self(crate::rlv2::difficulty_effects::at(pkg,THEME,mode,grade))
        }
        pub(in crate::rlv2) fn blur_exit(&self)->bool {self.0.enabled("exit.blur")}
        pub(in crate::rlv2) fn resident_camps(&self)->bool {self.0.enabled("camp.resident")}
        pub(in crate::rlv2) fn weather_grade(&self)->i64 {self.0.count("weather.phase")}
    }

    pub(in crate::rlv2) fn apply_floor_toll(pkg: &Package, current: &Value, player: &mut Value) {
        let pct = DifficultyEffects::for_run(pkg, current)
            .0.count("floor.goldLoss")
            .clamp(0, 100);
        let gold = player["property"]["gold"].i64_or_zero()
            .max(0);
        let loss = (i128::from(gold) * i128::from(pct) / 100) as i64;
        add_property_i64(player, "gold", -loss);
    }

    pub(in crate::rlv2) fn exit_scrap_disabled(pkg: &Package, current: &Value) -> bool {
        DifficultyEffects::for_run(pkg, current).0.enabled("exit.noScrap")
    }

    pub(in crate::rlv2) fn final_exit_choice<'a>(pkg: &Package, current: &Value, choice: &'a str) -> &'a str {
        let without_scrap = match choice {
            "choice_ro6_final1_1" => "choice_ro6_final1_6",
            "choice_ro6_final1_5" => "choice_ro6_final1_7",
            _ => return choice,
        };
        if exit_scrap_disabled(pkg, current) {
            without_scrap
        } else {
            choice
        }
    }

    pub(in crate::rlv2) fn project_exit_choices(pkg: &Package, current: &Value, scene: &mut Value) {
        for source in ["choice_ro6_final1_1", "choice_ro6_final1_5"] {
            let target = final_exit_choice(pkg, current, source);
            if target == source {
                continue;
            }
            for field in ["choices", "choiceAdditional"] {
                if let Some(map) = scene[field].as_object_mut() {
                    if let Some(value) = map.remove(source) {
                        map.insert(target.to_owned(), value);
                    }
                }
            }
        }
    }

    pub(in crate::rlv2) fn relic_variant<'a>(pkg: &'a Package, current: &Value, id: &str) -> Option<&'a str> {
        if current["game"]["theme"].as_str() != Some(THEME) { return None; }
        crate::rlv2::content::resolve_relic_family(pkg,current,id)
    }

    pub(in crate::rlv2) fn count_region_entry(
        state: &mut PlayerState,
        floor: i64,
        recalled: bool,
    ) -> RuleResult {
        let count = if floor == 1 && !recalled {
            1
        } else {
            crate::ext::ext_get_i64(state, REGIONS_ENTERED)
                .unwrap_or(floor - 1 + i64::from(recalled))
                .saturating_add(1)
        };
        crate::ext::ext_set_i64(state, REGIONS_ENTERED, count)?;
        Ok(())
    }

    /// The D14 name is bound to the same package's enemy by the cargo relic's
    /// native selector and the handbook. No type/name guesses from the stage id.
    fn hound_proto(pkg: &Package) -> Option<&str> {
        let buffs = crate::rlv2::relic_buffs(pkg, THEME, "rogue_6_relic_cargo_12")?;
        let mut candidates = buffs.iter().filter_map(|buff| {
            let id = buff.label_value("selector.enemy")?;
            let enemy = pkg.record("enemy_handbook_table", "EnemyData", id)?;
            (enemy.nonempty_str("Name") == Some("猎犬proto"))
                .then(|| enemy.nonempty_str("EnemyId")).flatten().filter(|actual| *actual == id)
        });
        let first = candidates.next()?;
        candidates.all(|id| id == first).then_some(first)
    }

    pub(in crate::rlv2) fn dog_exit_count(
        pkg: &Package, report: &Value, enemy_exits: &std::collections::BTreeMap<String, i64>,
    ) -> i64 {
        let Some(hound) = hound_proto(pkg) else { return 0; };
        if let Some(&count) = enemy_exits.get(hound) {
            return count;
        }
        // Legacy clients that produce the explicit report counter instead of
        // enemyStats still work. Never add the same exit from two encodings.
        let event = &report["battleData"]["stats"]["extraBattleInfo"];
        let matches = |key: &str| {
            key.strip_prefix("SIMPLE,").and_then(|key| key.split_once(',')) == Some((hound, DOG_EXIT_EVENT))
        };
        let keyed = event.object_entries()
            .filter(|(key, _)| matches(key))
            .filter_map(|(_, value)| value.as_i64());
        let pairs = event.array_items()
            .filter(|row| row["Key"].as_str().is_some_and(matches))
            .filter_map(|row| row["Value"].as_i64());
        keyed.chain(pairs).max().unwrap_or(0).max(0)
    }

    pub(in crate::rlv2) fn apply_battle_ap_penalty(pkg: &Package, current: &mut Value, dog_exits: i64) {
        if dog_exits <= 0 {
            return;
        }
        let cost = (-DifficultyEffects::for_run(pkg,current).0.count("dog.exit")).max(0);
        if cost != 0 {
            if let Some(ap) = current.pointer_mut("/module/gridZone/stepRemain") {
                let remain = ap.i64_or_zero()
                    .saturating_sub(cost.saturating_mul(dog_exits));
                *ap = json!(remain.max(0));
            }
        }
    }

    pub(in crate::rlv2) fn battle_runes(
        state: &mut PlayerState,
        pkg: &Package,
        current: &Value,
        zone: i64,
    ) -> RuleResult<Vec<Value>> {
        let effects = DifficultyEffects::for_run(pkg, current).0;
        let mut runes = Runes::new(THEME);
        // 特殊区域继承父层的倍率，不多叠一层。
        let parent = if (1000..=1005).contains(&zone) {
            zone
        } else {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"]).unwrap_or(1000)
        };
        let depth = crate::ext::ext_get_i64(state, REGIONS_ENTERED)
            .unwrap_or(parent.saturating_sub(999))
            .clamp(1, 64) as i32;
        let floor_atk = (1.0 + effects.fraction("floor.atk")).powi(depth);
        let floor_hp = (1.0 + effects.fraction("floor.hp")).powi(depth);
        let profile = crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current);
        let low = effects.indexed.then(|| profile.amount("battle","rogue_6.lowAtk").zip(profile.amount("battle","rogue_6.lowHp"))).flatten();
        if let Some((atk, hp)) = low {
            let selector = ("selector.profession", "none");
            runes.targeted("enemy_atk_down", &[("atk", atk)], &[selector]);
            runes.targeted("enemy_max_hp_down", &[("max_hp", hp)], &[selector]);
        } else {
            let hp = floor_hp * (1.0 + effects.fraction("enemy.hp"));
            for role in ["NORMAL", "ELITE", "BOSS"] {
                let selector = ("selector.enemy_level_type", role);
                let role_atk = if role == "NORMAL" {
                    1.0
                } else {
                    1.0 + effects.fraction("elite.atk")
                };
                let atk = floor_atk * role_atk;
                if atk != 1.0 {
                    runes.targeted("enemy_atk_down", &[("atk", atk)], &[selector]);
                }
                if hp != 1.0 {
                    runes.targeted("enemy_max_hp_down", &[("max_hp", hp)], &[selector]);
                }
            }
        }
        if effects.enabled("deploy") {
            runes.attr("level_char_limit_add", &[("value", effects.count("deploy") as f64)]);
        }
        if effects.enabled("boss.resist") {
            runes.targeted(
                "enemy_damage_resistance[inf]",
                &[("damage_resistance", effects.fraction("boss.resist"))],
                &[("selector.enemy_level_type", "BOSS")],
            );
        }
        crate::rlv2::difficulty_effects::custom_runes(pkg, THEME, &effects, "", &mut runes)?;
        if effects.count("dog.exit") < 0 {
            if let Some(hound) = hound_proto(pkg) {
                runes.targeted(DOG_EXIT_EVENT, &[], &[("selector.enemy", hound)]);
            }
        }
        for id in current["inventory"]["relic"].object_values()
            .filter_map(|slot| slot["id"].as_str())
            .filter_map(|id| relic_variant(pkg, current, id))
        {
            runes.entries.extend(
                crate::rlv2::relic_buffs(pkg, THEME, id)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|buff| {
                        matches!(
                            buff.key.as_str(),
                            "char_attribute_add" | "char_attribute_mul" | "level_char_limit_add"
                        )
                    })
                    .map(crate::rlv2::RelicBuff::into_rune),
            );
        }
        Ok(runes.entries)
    }
}

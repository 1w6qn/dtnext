//! Theme-specific story and continuation adapters.

pub(in crate::rlv2) mod grid {
    use crate::rlv2::{
        self as engine, rogue_6_difficulty as difficulty, rogue_6_mechanics as mechanics,
        rogue_6_relic_exchange as exchange, rogue_6_relics as relics, rogue_6_story as story,
        scene::ChoiceRow,
    };
    use dtnext_rules_core::prelude::*;

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) struct GridChoices;

    pub(in crate::rlv2) struct StoryFollowup {
        pub events: Vec<Value>,
        pub pushes: Vec<Value>,
        pub map_changed: bool,
    }

    impl GridChoices {
        pub(in crate::rlv2) fn prepare_quiet_room(
            self, state: &mut PlayerState, pkg: &Package, current: &Value, scene: &Value,
            row: &mut ChoiceRow, event: &str,
        ) -> RuleResult<bool> {
            let quiet = scene["id"].as_str().is_some_and(|id| id.starts_with("scene_ro6_surprise_"));
            if quiet {
                let seed = engine::random::keyed(state, current, "rogue_6.quiet-branch", &format!("{event}|{}", row.id));
                if let Some(next) = relics::surprise::next_scene(pkg, &row.id, seed)? {
                    row.next_scene = next.to_owned();
                } else if row.id == "choice_ro6_surprise_1" {
                    row.item_id = relics::SOURCE_KEY.into();
                }
            }
            Ok(quiet)
        }

        pub(in crate::rlv2) fn show(
            self, state: &mut PlayerState, detail: &Record<'_>, current: &Value, choice: &str, now: i64,
        ) -> bool {
            story::show_choice(state, detail, current, choice, now)
        }

        pub(in crate::rlv2) fn resolves_story(self, choice: &str) -> bool {
            story::handles(choice)
        }

        pub(in crate::rlv2) fn resolve_story(
            self, state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>, current: &mut Value,
            player: &mut Value, now: i64, choice: &ChoiceRow, saved_preview: Option<&str>,
            scene: &Value, event: &str,
        ) -> RuleResult<StoryFollowup> {
            if let Some(offer) = story::upgrade_wish(state, pkg, detail, current, player, scene, &choice.id, event)? {
                engine::portal::resolve_scene_node(current);
                return Ok(StoryFollowup { events: vec![offer], pushes: Vec::new(), map_changed: false });
            }
            let saved_preview = if choice.id.starts_with("choice_ro6_wish_") {
                Some(story::saved_wish_reward(detail, current, scene, &choice.id)
                    .or_bad_request("没有可兑现的无人商店奖励")?)
            } else { saved_preview };
            engine::portal::resolve_scene_node(current);
            let change = story::resolve(
                state, pkg, detail, current, player, now, &choice.id, &choice.next_scene, &choice.item_id, saved_preview,
            )?;
            Ok(StoryFollowup { events: change.events, pushes: change.pushes, map_changed: change.map_changed })
        }

        pub(in crate::rlv2) fn project_followup(
            self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>,
            current: &Value, events: &mut [Value], now: i64, story_override: bool,
        ) {
            for event in events {
                if let Some(scene) = event.pointer_mut("/content/scene") {
                    if !story_override {
                        difficulty::project_exit_choices(pkg, current, scene);
                    }
                    story::filter_options(state, pkg, detail, current, scene, now);
                    engine::scene::ensure_exit(scene);
                }
            }
        }

        pub(in crate::rlv2) fn after_action(
            self, state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, current: &mut Value,
            player: &mut Value, pushes: &mut Vec<Value>,
        ) -> RuleResult<bool> {
            mechanics::after_action(state, pkg, now, current, player, pushes)
        }
    }

    /// These two authored stories use literal offer and follow-up scene IDs; their
    /// terminal actions are the only native MOVE/VISION pairs in the topic.
    pub(in crate::rlv2) fn authored_task_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
        let (title, options): (&str, &[&str]) = match scene {
            "scene_ro6_task1_enter" => ("和平守卫者", &["choice_ro6_task1_1", "choice_ro6_task1_2"]),
            "scene_ro6_task1_1" => ("和平守卫者", &["choice_ro6_task1_3", "choice_ro6_task1_4"]),
            "scene_ro6_task1_2" => ("和平守卫者", &["choice_leave"]),
            "scene_ro6_task2_enter" => ("独活", &["choice_ro6_task2_1", "choice_ro6_task2_2"]),
            "scene_ro6_task2_1" => ("独活", &["choice_ro6_task2_3", "choice_ro6_task2_4"]),
            "scene_ro6_task2_2" => ("独活", &["choice_leave"]),
            "scene_ro6_hire1_1" | "scene_ro6_hire1_2" | "scene_ro6_hire1_3" => ("临时中介所", &["choice_leave"]),
            _ => return None,
        };
        (detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some(title))
            .then(|| options.iter().map(|id| (*id).to_owned()).collect())
    }

    pub(in crate::rlv2) use exchange::is_relic as is_relic_exchange;
    pub(in crate::rlv2) use difficulty::exit_scrap_disabled;
    pub(in crate::rlv2) use relics::{grant_effect as grant_encounter_effect, instances as relic_instances, SOURCE_KEY};

    pub(in crate::rlv2) fn queue_marked_hunt(
        state: &mut PlayerState, current: &mut Value, detail: &Record<'_>, stage: &str, seq: i64,
    ) -> RuleResult<Value> {
        let event = story::queue_battle(state, current, detail, stage, seq)?;
        crate::ext::ext_set(state, relics::HUNT_MARK_EVENT, event["index"].clone())?;
        Ok(event)
    }
}

pub(in crate::rlv2) mod routes {
    use crate::rlv2::{self as engine, scene::ChoiceRow};
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) struct AfterSelection<'a, 'p, 'd> {
        pub state: &'a mut PlayerState,
        pub pkg: &'a crate::Context<'p>,
        pub detail: &'a Record<'d>,
        pub current: &'a mut Value,
        pub player: &'a mut Value,
        pub choice: &'a ChoiceRow,
        pub now: i64,
        pub finale_scene: bool,
        pub pushes: &'a mut Vec<Value>,
    }

    type StoryEffect = fn(AfterSelection<'_, '_, '_>) -> RuleResult<bool>;

    /// Optional scene state effect between applying grants and scheduling the next
    /// event. Topic-specific state and stage semantics never enter the queue reducer.
    #[derive(Clone, Copy)]
    pub(in crate::rlv2) struct StorySelection(Option<StoryEffect>);

    impl StorySelection {
        pub(in crate::rlv2) const NONE: Self = Self(None);
        pub(in crate::rlv2) const FINALE: Self = Self(Some(rogue_1_finale));
        pub(in crate::rlv2) const OMEN: Self = Self(Some(omen_story));
        pub(in crate::rlv2) const BADGE: Self = Self(Some(badge_story));
        pub(in crate::rlv2) const COIN: Self = Self(Some(coin_story));

        pub(in crate::rlv2) fn apply(self, request: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
            match self.0 {
                Some(apply) => apply(request),
                None => Ok(false),
            }
        }
    }

    fn rogue_1_finale(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
        if a.finale_scene {
            engine::rogue_1_endings::update_route(a.current, a.player);
        }
        Ok(false)
    }

    fn omen_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
        let (changed, pushes) = engine::rogue_3_story::select(a.state, a.current, a.player, &a.choice.id)?;
        a.pushes.extend(pushes);
        Ok(changed)
    }

    fn badge_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
        let changed = engine::rogue_4_story::apply_choice(
            a.state, a.pkg, a.detail, a.current, a.player, &a.choice.id, a.now, a.pushes,
        )?;
        if matches!(a.choice.id.as_str(), "choice_ro4_normal6_1" | "choice_ro4_normal6_2") {
            a.pushes.extend(engine::rogue_4_era::start_prosperity(a.state, a.pkg, a.current)?);
        }
        Ok(changed)
    }

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) enum GardenPacifyFee {
        Gold,
        Candle(i64),
    }

    pub(in crate::rlv2) fn garden_pacify_fee(choice: &ChoiceRow) -> Option<GardenPacifyFee> {
        if choice.ty != 17 || choice.next_scene != "scene_ro5_market_22" { return None; }
        match choice.id.as_str() {
            "choice_ro5_market_35" if choice.description == "消耗<@ro5.lose>所有</>源石锭，变化1个岁时" =>
                Some(GardenPacifyFee::Gold),
            "choice_ro5_market_41" => choice.description.strip_prefix("消耗<@ro5.lose>")?
                .strip_suffix("</>烛火，变化1个岁时")?.parse::<i64>().ok()
                .filter(|&amount| amount > 0).map(GardenPacifyFee::Candle),
            _ => None,
        }
    }

    fn garden_pacify_target(pkg: &Package, current: &Value) -> Option<(usize, String)> {
        let module = pkg.rogue_module("rogue_5")?.table("Wrath")?;
        let active = current["module"]["wrath"]["wraths"].as_array()?;
        let mut target = None;
        for (slot, value) in active.iter().enumerate() {
            let original = module.dict_record("WrathData", value.as_str()?)?;
            if original.bool("IsPacified") == Some(true) { continue; }
            // The original event does not identify a target among several active
            // calamities. A unique unresolved group is enough; priority is not.
            if target.is_some() { return None; }
            let group = original.nonempty_str("Group")?;
            let mut matches = dtnext_data::record::key_values(module.list("WrathData"))
                .filter(|(_, row)| row.str("Group") == Some(group) && row.bool("IsPacified") == Some(true));
            let (id, _) = matches.next()?;
            if matches.next().is_some() { return None; }
            target = Some((slot, id.to_owned()));
        }
        target
    }

    pub(in crate::rlv2) fn can_pacify_garden(pkg: &Package, current: &Value, player: &Value, fee: GardenPacifyFee) -> bool {
        garden_pacify_target(pkg, current).is_some()
            && match fee {
                GardenPacifyFee::Gold => player["property"]["gold"].as_i64().is_some_and(|value| value >= 0),
                GardenPacifyFee::Candle(cost) => player["cursor"]["zone"].as_i64().is_some_and(|zone| {
                    engine::portal::is_sky_zone(current, zone)
                        && current["module"]["sky"]["zones"][zone.to_string()]["ap"].i64_or_zero() >= cost
                }),
            }
    }

    pub(in crate::rlv2) fn apply_garden_pacification(
        state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value,
        scene: &str, choice: &ChoiceRow,
    ) -> RuleResult {
        use engine::economy::{ResourceQuote, SpendKind};
        let fee = garden_pacify_fee(choice).or_bad_request("当前原包缺少确切的岁时变化费用")?;
        let (slot, target) = garden_pacify_target(pkg, current)
            .or_bad_request("没有可以唯一确定的岁时，未扣除资源")?;
        match fee {
            GardenPacifyFee::Gold => {
                RuleError::reject_if(scene != "scene_ro5_market_21", "该场景不能用源石锭改换岁时")?;
                let cost = player["property"]["gold"].i64_or_zero().max(0);
                ResourceQuote::single(SpendKind::Gold, cost)?.pay_parts(player, current)?;
                engine::run_counter_add(state, &["goldSpent"], cost);
            }
            GardenPacifyFee::Candle(cost) => {
                RuleError::reject_if(scene != "scene_ro5_market_25", "该场景不能用烛火改换岁时")?;
                RuleError::reject_if(!engine::portal::change_sky_ap(current, player, -cost)?, "不在本次岁兽残识中")?;
            }
        }
        engine::rogue_5_copper::gain_wrath(state, pkg, current, &target)?;
        RuleError::internal_if(current["module"]["wrath"]["wraths"][slot].as_str() != Some(target.as_str()),
            "岁时没有发生原包指定的变化")
    }

    fn coin_story(a: AfterSelection<'_, '_, '_>) -> RuleResult<bool> {
        use engine::rogue_5_mechanics as garden;
        let Some((zone, stage)) = garden::ending_boss_choice(a.pkg, &a.choice.id, &a.choice.item_id)? else {
            return Ok(false);
        };
        if !engine::choice::stage_exists(a.detail, &stage) || !garden::replace_boss(&mut a.current["map"], zone, &stage) {
            return Err(RuleError::internal("界园结局关卡或地图缺失"));
        }
        if zone == 5 && !garden::continues(a.current, zone) {
            garden::change_ending(a.player, "ro5_ending_2");
        }
        Ok(true)
    }

    /// LOWER is the native requirement whose lock copy says 严格大于. It
    /// never spends vision. An unproven comparator does not open the option.
    pub(in crate::rlv2) fn vision_choice_allows(
        pkg: &Package, theme: &str, current: &Value, id: &str,
    ) -> Option<bool> {
        if theme != engine::rogue_3_story::THEME {
            return None;
        }
        let rule = pkg.rogue_module(theme)?.table("Vision")?.dict_record("VisionChoices", id)?;
        Some(
            rule.enum_name("Type", "enum__Torappu_RoguelikeVisionModuleData_VisionChoiceCheckType")
                == Some("LOWER")
                && rule.i64("Value").is_some_and(|threshold| current["module"]["vision"]["value"].i64_or_zero() > threshold),
        )
    }

    fn music_round(row: &ChoiceRow) -> Option<(u8, usize)> {
        let number = row.id.strip_prefix("choice_3_")?.parse::<u8>().ok()?;
        if !(1..=5).contains(&number) || row.ty != 3 { return None; }
        let chance = row.description.strip_prefix("消耗<@ro.lose>3</>源石锭，<@ro1.get>")?
            .strip_suffix("%</>概率获得“那个东西”")?.parse().ok()?;
        (1..=100).contains(&chance).then_some(())?;
        (number != 5 || chance == 100).then_some((number, chance))
    }

    pub(in crate::rlv2) fn castle_music_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
        let suffix = scene.strip_prefix("scene_3_")?;
        let row = detail.dict_record("ChoiceScenes", scene)?;
        if row.str("Title") != Some("音乐挑战") { return None; }
        if suffix == "5" {
            let reward = engine::scene::find_choice(detail, "choice_3_6")?;
            return (reward.item_id == "rogue_1_relic_m03" && reward.ty == 4)
                .then(|| vec![reward.id]);
        }
        let step = if suffix == "enter" { 0 } else { suffix.parse::<u8>().ok()? };
        if step >= 5 { return None; }
        let row = engine::scene::find_choice(detail, &format!("choice_3_{}", step + 1))?;
        music_round(&row)?;
        let leave = if step == 0 { "choice_3_7" } else { "choice_3_8" };
        detail.dict_record("Choices", leave)?;
        Some(vec![row.id, leave.into()])
    }

    pub(in crate::rlv2) fn authored_chance_destination(
        menus: crate::rlv2::catalog::SceneMenus<'_>,
        detail: &Record<'_>, theme: &str, scene: &Value, row: &ChoiceRow, roll: u64,
    ) -> RuleResult<Option<String>> {
        if theme == "rogue_2" {
            return engine::rogue_2_events::feeding_branch(menus, detail, scene, row, roll);
        }
        if theme == "rogue_3" && matches!(row.id.as_str(), "choice_ro3_ent1_1" | "choice_ro3_ent1_4") {
            // 官表给出结果幕与奖项，抽取比例见 PRTS「探索者的银凇止境/事件一览」。
            let mut rng = engine::SeededRng::new(roll);
            let result = match engine::rng_below(&mut rng, 100) {
                0..=19 => 1,
                20..=39 => 2,
                40..=54 => 3,
                55..=59 => 4,
                _ => 5,
            };
            return Ok(Some(format!("scene_ro3_ent1_{result}")));
        }
        if row.id == "choice_ro6_bat5_8" {
            return Ok(Some(engine::rogue_6_story::lake_outcome(roll)));
        }
        if theme != "rogue_1" || !matches!(row.id.as_str(),
            "choice_3_1" | "choice_3_2" | "choice_3_3" | "choice_3_4" | "choice_3_5") {
            return Ok(None);
        }
        let (round, chance) = music_round(row).or_bad_request("原包缺少音乐挑战本轮的明确概率")?;
        let origin = if round == 1 { "scene_3_enter".to_owned() } else { format!("scene_3_{}", round - 1) };
        RuleError::reject_if(scene["id"].as_str() != Some(origin.as_str()), "音乐挑战选项不属于当前轮")?;
        let mut rng = engine::SeededRng::new(roll);
        let next = if engine::rng_below(&mut rng, 100) < chance { 5 } else { round };
        let next = format!("scene_3_{next}");
        RuleError::reject_if(castle_music_menu(detail, &next).is_none(), "原包缺少音乐挑战对应的续幕")?;
        Ok(Some(next))
    }

    pub(in crate::rlv2) fn project_destination(theme: &str, scene_seed: i64, index: &str, row: &mut ChoiceRow) {
        if row.id == "choice_ro3_ex3_1" {
            let mut rng = engine::SeededRng::new(engine::seed(scene_seed, theme, index));
            row.next_scene = format!("scene_ro3_ex3_{}", 1 + engine::rng_below(&mut rng, 5));
        } else if let Some(scene) = engine::rogue_4_story::auction_result(&row.id, scene_seed, index) {
            row.next_scene = scene;
        }
    }

    pub(in crate::rlv2) fn choice_dequantization(
        pkg: &Package, theme: &str, current: &Value, kind: &str, event: &str, choice: &str,
    ) -> Option<engine::rogue_3_chaos::ChoiceDequantization> {
        use engine::event_kind::{BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL};
        if theme != engine::rogue_3_story::THEME || kind != "SCENE" {
            return None;
        }
        let node_type = engine::choice::cursor_node(current)?.node.field_i64("type")?;
        let battle = BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | BATTLE_SHOP | DUEL;
        if node_type <= 0 || node_type & battle != 0 {
            return None;
        }
        engine::rogue_3_chaos::prepare_choice_dequantization(pkg, current, event, choice)
    }

    pub(in crate::rlv2) fn raise_collapse(
        state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value, amount: i64,
    ) -> RuleResult {
        let before = current["module"]["chaos"]["value"].i64_or_zero();
        engine::rogue_3_chaos::change(state, current, pkg, amount)?;
        engine::rogue_3_chaos::growth_reward(state, pkg, current, player, before);
        Ok(())
    }

    pub(in crate::rlv2) fn spend_vision(
        pkg: &Package, theme: &str, current: &mut Value, player: &mut Value, amount: i64,
    ) {
        if theme == engine::rogue_3_story::THEME {
            engine::runtime::with_player(current, player, |current| {
                engine::rogue_3_chaos::change_vision(current, pkg, -amount);
            });
        } else {
            let value = current["module"]["vision"]["value"].i64_or_zero();
            if let Some(module) = current.get_mut("module") {
                engine::exploration::set_vision_value(module, value - amount, engine::exploration::vision_max(pkg, theme));
            }
        }
    }

    pub(in crate::rlv2) fn project_commission_followups(
        state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value,
        before: Option<i64>, events: &mut [Value],
    ) {
        engine::rogue_2_commission::resources(player, current, before);
        for event in events {
            engine::rogue_2_commission::continue_reward(state, pkg, current, event);
            let seq = event["index"].str_or_empty().to_owned();
            if let Some(scene) = event.pointer_mut("/content/scene") {
                engine::rogue_2_events::project_terminal(state, current, scene, &seq);
            }
        }
    }

    pub(in crate::rlv2) fn project_badge_followups(state: &mut PlayerState, current: &Value, events: &mut [Value]) {
        for event in events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                engine::rogue_4_story::filter_options(state, current, scene);
            }
        }
    }

    pub(in crate::rlv2) use engine::rogue_1_battle::{
        drama_id as theater_act, carnival_active, carnival_record_payment, carnival_redeem,
    };
    pub(in crate::rlv2) use engine::rogue_5_combat::record_hp_cost as record_copper_hp_cost;
    pub(in crate::rlv2) use engine::rogue_1_endings::event_battle as route_battle;
    pub(in crate::rlv2) use engine::rogue_2_archive::printer_roll as printer_followup;
    pub(in crate::rlv2) use engine::rogue_2_commission::{
        accept as accept_commission, resource as commission_resource, gold_spent as commission_gold_spent,
    };
    pub(in crate::rlv2) use engine::rogue_2_progress::run_development as archive_development;
    pub(in crate::rlv2) use engine::rogue_2_story::{choice_cost as archive_choice_cost, story_scene as is_archive_story};
    pub(in crate::rlv2) use engine::rogue_3_chaos::sync_vision_cap;
    pub(in crate::rlv2) use engine::rogue_3_exchange::battle_stage as exchange_battle;
    pub(in crate::rlv2) use engine::rogue_3_story::{
        choice_stage as omen_battle, consume_relic as consume_story_relic, enter_portal as enter_omen_portal,
        portal_destination as omen_portal, relic_cost as story_relic_cost,
    };
    pub(in crate::rlv2) use engine::rogue_4_era::on_node_leave as era_node_leave;
    pub(in crate::rlv2) use engine::rogue_4_story::{
        duel_stage as badge_duel, uses_idea as uses_idea_instead,
    };
    pub(in crate::rlv2) use engine::rogue_4_wish::is_all as unconditional_wish;
    pub(in crate::rlv2) use engine::rogue_4_rescue::{
        TERMINAL_STAGE as TERMINAL_RESCUE_STAGE,
        TERMINAL_ZONE as TERMINAL_RESCUE_ZONE,
    };
}

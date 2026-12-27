//! Coin-enabled scenes and the separate collectible trade.

pub(in crate::rlv2) mod agent {
    use crate::rlv2::rogue_5::copper::*;
    use crate::rlv2::buffs::View;

    const USED_DRAW: &[&str] = &["rlv2", "run", "agentDrawUsed"];

    #[derive(Deserialize)]
    struct WeightedChoice(String, usize);

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Menu {
        scene: String,
        fixed: Vec<String>,
        once: String,
        extra: Vec<WeightedChoice>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(in crate::rlv2) struct Menus {
        menus: BTreeMap<String, Menu>,
        boxes: BTreeMap<String, Vec<WeightedChoice>>,
    }

    fn total(rows: &[WeightedChoice]) -> Option<usize> {
        let mut seen = BTreeSet::new();
        rows.iter().try_fold(0usize, |sum, WeightedChoice(id, w)| {
            if *w == 0 || id.is_empty() || !seen.insert(id.as_str()) { return None; }
            sum.checked_add(*w)
        }).filter(|n| *n > 0)
    }

    pub(in crate::rlv2) fn decode_agent_menus(row: &serde_json::Value) -> RuleResult<Menus> {
        let result: Menus = serde_json::from_value(row.clone())
            .map_err(|e| RuleError::internal(format!("代理人额外菜单格式无效：{e}")))?;
        RuleError::internal_if(result.menus.is_empty() || result.boxes.is_empty(), "代理人额外菜单缺少分组")?;
        for (entry, menu) in &result.menus {
            let mut choices = BTreeSet::new();
            let valid = !entry.is_empty() && !menu.scene.is_empty() && !menu.fixed.is_empty()
                && total(&menu.extra).is_some()
                && menu.fixed.iter().chain([&menu.once]).chain(menu.extra.iter().map(|e| &e.0))
                    .all(|id| !id.is_empty() && choices.insert(id.as_str()));
            RuleError::internal_if(!valid, "代理人自定义菜单的选项或权重无效")?;
        }
        RuleError::internal_if(result.boxes.iter().any(|(entry, options)| entry.is_empty() || total(options).is_none()),
            "代理人自定义宝盒的选项或权重无效")?;
        Ok(result)
    }



    fn weighted<'a>(rows: &'a [WeightedChoice], rng: &mut SeededRng) -> Option<&'a str> {
        let mut roll = rng_below(rng, total(rows)?);
        rows.iter().find_map(|WeightedChoice(id, weight)| {
            if roll < *weight { Some(id.as_str()) } else { roll -= *weight; None }
        })
    }

    pub(in crate::rlv2) fn grant_node_rewards(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        detail: &Record<'_>,
        current: &mut Value,
        zone: i64,
        node: &str,
        node_type: i64,
        event: i64,
        now: i64,
    ) -> RuleResult {
        let sky = crate::rlv2::portal::is_sky_zone(current, zone);
        let (field, kind) = if sky {
            let Some(kind) = crate::rlv2::portal::sky_node_kind(current, zone, node) else { return Ok(()); };
            ("node_sky", Some(kind))
        } else {
            ("node", pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type))
        };
        let nonbattle = if sky {
            !matches!(kind, Some("ORIGIN" | "NONE" | "BATTLE" | "BATTLE_HARD") | None)
        } else {
            node_type != 0 && pkg.enum_value("enum__Torappu_RoguelikeEventType","BATTLES")
                .is_some_and(|battles| node_type & battles == 0)
        };
        let phase = "enterNode";
        let held = View::new(THEME).with_package(pkg).with_current(current).phase(phase);
        let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("agent-node|{event}")));
        let mut rewards = Vec::new();
        for buff in held.iter(phase, "node_into_reward") {
            let applies = buff.text(field).is_some_and(|masks| masks.split(',').map(str::trim).any(|mask| {
                kind == Some(mask) || match mask {
                    "NOBAT" => nonbattle,
                    "NOBAT_EXCLUDE_TRAIL_GATE" if sky => nonbattle && kind != Some("TRIAL_GATE"),
                    _ => false,
                }
            }));
            if !applies { continue; }
            let (Some(id), Some(count)) = (buff.text("id"), buff.num("count")) else { continue; };
            let probability = buff.num("prob").unwrap_or(1.0);
            if count.is_finite() && count.fract() == 0.0 && count > 0.0 && count < i64::MAX as f64
                && (0.0..=1.0).contains(&probability) && rng_chance(&mut rng, probability)
            {
                rewards.push((id, count as i64));
            }
        }
        if rewards.is_empty() { return Ok(()); }

        // The first successful move owns these rewards; the caller commits fts and
        // the balances together. Projection and scene choice never grant them again.
        let mut player = current["player"].take();
        let mut stash_delta = 0i64;
        for (id, count) in rewards {
            if id == "rogue_5_stash_recruit_limit" {
                stash_delta = stash_delta.saturating_add(count);
            } else {
                RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
            }
        }
        current["player"] = player;
        if stash_delta > 0 {
            let inventory = &mut current["inventory"];
            let old_limit = inventory["stashRecruitLimit"].clone();
            crate::rlv2::training_effects::adjust_stash(detail, inventory, stash_delta)?;
            if inventory["stashRecruitLimit"] != old_limit {
                state.set_value(&["rlv2", "current", "inventory", "stashRecruitLimit"], &inventory["stashRecruitLimit"])?;
            }
        }
        Ok(())
    }

    fn entry_choices(pkg: &Package, current: &Value, scene: &str) -> BTreeSet<String> {
        let phase = "scene";
        let buffs = View::new(THEME).with_package(pkg).with_current(current).phase(phase);
        buffs.iter(phase, "force_add_choice").filter_map(|buff| {
            buff.text("scene_ids")?.split(',').map(str::trim).any(|id| id == scene)
                .then(||buff.text("choice_id")).flatten()
                .filter(|id| !id.is_empty())
        }).collect()
    }

    fn add_option(scene: &mut Value, choice: &str, enabled: bool) {
        scene["choices"][choice] = json!(i64::from(enabled));
        if scene["choiceAdditional"].get(choice).is_none() {
            scene["choiceAdditional"][choice] = json!({"rewards": []});
        }
    }

    pub(in crate::rlv2) fn add_entry(pkg: &Package, detail: &Record<'_>, current: &Value,
        player: &Value, scene: &mut Value) -> RuleResult {
        let Some(scene_id) = scene["id"].as_str() else {return Ok(());};
        let additions = entry_choices(pkg, current, scene_id);
        if additions.is_empty() {return Ok(());}
        for id in additions {
            if detail.dict_record("Choices", &id).is_none() {continue;}
            let enabled = scene_choice_available_id(current, player, detail, &id);
            add_option(scene, &id, enabled);
        }
        Ok(())
    }

    pub(in crate::rlv2) struct BoxOutcome<'p> {
        pub(in crate::rlv2) scene_id: String,
        choice_id: &'p str,
    }

    pub(in crate::rlv2) fn box_outcome<'p>(
        state: &mut PlayerState,
        pkg: &'p Package,
        detail: &Record<'_>,
        current: &Value,
        choice: &str,
        event: &str,
    ) -> RuleResult<Option<BoxOutcome<'p>>> {
        let Some(rows) = crate::rlv2::catalog::loaded(pkg)?.agent_menus.boxes.get(choice) else {return Ok(None);};
        let is_random = detail.dict_record("Choices", choice).and_then(|r| r.i64("Type"))
            .and_then(|ty| pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType",ty)) == Some("NEXT_PROB");
        RuleError::reject_if(!is_random, "当前内容包没有这个代理人随机宝盒")?;
        let mut target = None;
        for WeightedChoice(id, _) in rows {
            let next = detail.dict_record("Choices", id).and_then(|r| r.nonempty_str("NextSceneId"))
                .or_bad_request("当前内容包缺少代理人宝盒候选的下一场景")?;
            RuleError::reject_if(target.is_some_and(|previous|previous != next), "代理人宝盒候选不属于同一原包场景")?;
            target = Some(next);
        }
        let scene_id = target.filter(|id| detail.dict_record("ChoiceScenes", id).is_some())
            .or_bad_request("当前内容包缺少代理人宝盒结果场景")?;
        let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("agent-box|{event}")));
        let choice_id = weighted(rows, &mut rng).or_internal("代理人宝盒缺少有效自定义候选")?;
        Ok(Some(BoxOutcome {scene_id:scene_id.to_owned(),choice_id}))
    }

    pub(in crate::rlv2) fn project_box(scene: &mut Value, outcome: &BoxOutcome<'_>) {
        scene["choices"] = json!({});
        scene["choiceAdditional"] = json!({});
        add_option(scene, outcome.choice_id, true);
    }

    pub(in crate::rlv2) fn record_draw(pkg: &Package, state: &mut PlayerState, choice: &str) -> RuleResult {
        if crate::rlv2::catalog::loaded(pkg)?.agent_menus.menus.values().any(|menu| menu.once == choice) {
            RuleError::reject_if(crate::ext::ext_get_i64(state, USED_DRAW).is_some(), "本局已进行过代理人的投钱检定")?;
            crate::ext::ext_set_i64(state, USED_DRAW, 1)?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn reroll_coins(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        current: &mut Value,
        player: &mut Value,
        pool: &str,
        rng: &mut SeededRng,
        now: i64,
    ) -> RuleResult<Vec<String>> {
        let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
        let coins = records(&module, "CopperData");
        let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("界园钱盒缺失")?;
        let mut gained = Vec::with_capacity(bag.len());
        let mut lost = Vec::with_capacity(bag.len());
        for coin in bag.values_mut() {
            let id = random_coin(
                pkg,
                &coins,
                pool,
                coin["id"].str_or_empty(),
                rng,
            )
            .or_internal("代理人事件缺少通宝候选")?;
            lost.push(std::mem::replace(coin, coin_instance(pkg, &coins[id], id, now)));
            gained.push(id);
        }
        current["player"] = player.take();
        for item in &lost {
            coin_lost(state, pkg, &coins, current, item, now)?;
        }
        for &id in &gained {
            coin_gained(state, pkg, &coins[id], current, now, CoinReceipt::Added)?;
        }
        *player = current["player"].take();
        crate::rlv2::rogue_5_combat::update_copper_owned(pkg, current);
        Ok(gained.into_iter().map(str::to_owned).collect())
    }

    pub(in crate::rlv2) fn jump(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        current: &Value,
        player: &Value,
        choice: &str,
        position: usize,
        event: &str,
    ) -> RuleResult<bool> {
        let Some(menu) = crate::rlv2::catalog::loaded(pkg)?.agent_menus.menus.get(choice) else {return Ok(false);};
        let origin = player["pending"][position]["content"]["scene"]["id"].str_or_empty();
        RuleError::reject_if(!entry_choices(pkg, current, origin).contains(choice), "当前没有代理人的额外选项")?;
        RuleError::reject_if(detail.dict_record("ChoiceScenes",&menu.scene).is_none(),
            "当前内容包缺少代理人额外菜单场景")?;
        if menu.fixed.iter().chain([&menu.once]).chain(menu.extra.iter().map(|e| &e.0))
            .any(|id|detail.dict_record("Choices",id).is_none()) {
            return Err(RuleError::bad_request("当前内容包缺少代理人额外菜单选项"));
        }
        let mut rng = SeededRng::new(random::keyed(state, current, THEME, &format!("agent|{event}")));
        let extra = weighted(&menu.extra, &mut rng).or_internal("代理人额外菜单缺少有效自定义候选")?;
        let mut scene = json!({
            "id": menu.scene,
            "choices": {}, "choiceAdditional": {}, "independent": false,
        });
        for id in menu.fixed.iter().map(String::as_str).chain([extra]) {
            add_option(&mut scene, id, scene_choice_available_id(current, player, detail, id));
        }
        if crate::ext::ext_get_i64(state, USED_DRAW).is_none() {
            add_option(&mut scene, &menu.once, scene_choice_available_id(current, player, detail, &menu.once));
        }
        let seq = next_event_index(state)?;
        let mut player = player.clone();
        player["pending"][position] = pending_event("SCENE", seq, json!({"scene": scene}));
        state.save_part("player", player)?;
        Ok(true)
    }
}

pub(in crate::rlv2) mod relic_exchange {
    use crate::rlv2::rogue_5::copper::*;
    use crate::ext::{ext_get, ext_remove, ext_set};

    const EXCHANGE: &[&str] = &["rlv2", "run", "jiyuanRelicExchange"];
    const CUP: &str = "rogue_5_relic_legacy_120";
    const LOCK: &str = "rogue_5_relic_farmer_1";
    pub(in crate::rlv2) const UPGRADED_LOCK: &str = "rogue_5_relic_farmer_2";

    enum Trade {
        Normal,
        FlowerFirst,
        FlowerSecond,
        FlowerThird,
    }

    impl Trade {
        fn from_choice(choice: &str) -> Option<Self> {
            match choice {
                "choice_ro5_sacrifice1_1" => Some(Self::Normal),
                "choice_ro5_sacrifice1_9" => Some(Self::FlowerFirst),
                "choice_ro5_sacrifice1_11" => Some(Self::FlowerSecond),
                "choice_ro5_sacrifice1_18" => Some(Self::FlowerThird),
                _ => None,
            }
        }

        fn origin(&self) -> &'static str {
            match self {
                Self::Normal => "scene_ro5_sacrifice1_enter",
                Self::FlowerFirst => "scene_ro5_sacrifice1_10",
                Self::FlowerSecond => "scene_ro5_sacrifice1_12",
                Self::FlowerThird => "scene_ro5_sacrifice1_19",
            }
        }

        fn result(&self, variant: usize) -> (String, String) {
            // 普通、稀有、珍奇、桂花杯、易锁的结果幕按内容包对应的剧情文本排列。
            let results = match self {
                Self::Normal => [(2, 2), (3, 3), (4, 4), (6, 6), (7, 7)],
                Self::FlowerFirst => [(11, 10), (13, 12), (17, 16), (15, 14), (16, 15)],
                Self::FlowerSecond => [(18, 17), (21, 20), (22, 21), (23, 22), (24, 23)],
                Self::FlowerThird => [(25, 24), (27, 25), (28, 26), (29, 27), (30, 28)],
            };
            let (scene, choice) = results[variant];
            (
                format!("scene_ro5_sacrifice1_{scene}"),
                format!("choice_ro5_sacrifice1_{choice}"),
            )
        }
    }

    fn inventory_ids(current: &Value) -> impl Iterator<Item = &str> {
        current["inventory"]["relic"]
            .as_object()
            .into_iter()
            .flat_map(|relics| relics.values().filter_map(|item| item["id"].as_str()))
    }

    pub(in crate::rlv2) fn choice_available(
        detail: &Record<'_>,
        current: &Value,
        choice: &str,
    ) -> Option<bool> {
        Trade::from_choice(choice)?;
        Some(inventory_ids(current).any(|id| common::sacrifice_rarity(detail, id, 9).is_some()))
    }

    pub(in crate::rlv2) fn enqueue(
        state: &mut PlayerState,
        detail: &Record<'_>,
        current: &Value,
        scene: &Value,
        choice: &str,
    ) -> RuleResult<Value> {
        let trade = Trade::from_choice(choice).or_bad_request("当前不能选择该收藏品交换")?;
        if scene["type"].as_str() != Some("SCENE")
            || scene["content"]["scene"]["id"].as_str() != Some(trade.origin())
        {
            return Err(RuleError::bad_request("收藏品交换选项与当前场景不符"));
        }
        RuleError::reject_if(choice_available(detail, current, choice) != Some(true), "没有可以交换的收藏品")?;
        let event = common::sacrifice_event(state, false, None)?;
        ext_set(
            state,
            EXCHANGE,
            json!({"index": event["index"], "cursor": current["player"]["cursor"], "scene": scene, "choice": choice}),
        )?;
        Ok(event)
    }

    pub(in crate::rlv2) fn resolve(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        choice: Option<&str>,
        leave: bool,
    ) -> RuleResult<Vec<Value>> {
        let mut candidate = state.fork();
        let current = candidate.get(&["rlv2", "current"]).unwrap_or_default();
        let event = &current["player"]["pending"][0];
        let context = ext_get(&mut candidate, EXCHANGE)
            .filter(|trade| {
                event["type"].as_str() == Some("SACRIFICE")
                    && trade["index"] == event["index"]
                    && trade["cursor"] == current["player"]["cursor"]
            }).or_bad_request("当前没有可处理的界园收藏品交换")?;
        let mut player = current["player"].clone();
        if leave {
            player["pending"][0] = context["scene"].clone();
        } else {
            let instance = choice.filter(|id| !id.is_empty()).or_bad_request("未选择要交换的收藏品")?;
            let id = current["inventory"]["relic"][instance]["id"]
                .as_str().or_bad_request("待交换收藏品实例不存在")?;
            let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
            let tier = common::sacrifice_rarity(&detail, id, 9).or_bad_request("该收藏品不可交换")?;
            let trade = context["choice"]
                .as_str().and_then(Trade::from_choice).or_internal("收藏品交换选项缺失")?;
            let variant = match id {
                CUP => 3,
                LOCK => 4,
                _ => (tier - 2) as usize,
            };
            let (scene, accept) = trade.result(variant);
            let config = active_pool_config(&mut candidate, THEME)?;
            let pool = rogue_5_mechanics::relic_pool(&mut candidate, &detail, &current, false).into_iter()
                .filter(|item| common::sacrifice_rarity(&detail, item, 9).is_some()
                    && relic_buffs(pkg, THEME, item).is_some())
                .collect::<Vec<_>>();
            let mut excluded = current["inventory"]["relic"].object_values()
                .filter_map(|slot| slot.field_str("id"))
                .map(|id| content::base_relic_id(pkg, THEME, id).to_owned())
                .collect::<BTreeSet<_>>();
            // 按原条目和权重抽取，命中同族变体才补抽。预览和领取共用当前难度的实际奖励。
            let mut draw = |seed, mut candidates: Vec<String>, count: usize| {
                let mut rng = SeededRng::new(seed);
                let mut ids = Vec::new();
                while ids.len() < count {
                    candidates.retain(|item| !excluded.contains(content::base_relic_id(pkg, THEME, item)));
                    let picked = pool_pick_indices(
                        &mut rng, &candidates, count - ids.len(), config.as_ref(), PoolKind::ItemRelic,
                    );
                    if picked.is_empty() { break; }
                    for index in picked {
                        let item = &candidates[index];
                        if excluded.insert(content::base_relic_id(pkg, THEME, item).to_owned()) {
                            ids.push(content::effective_relic_id(pkg, &current, item).to_owned());
                        }
                    }
                }
                ids
            };
            let mut ids = if id == LOCK {
                vec![UPGRADED_LOCK.to_owned()]
            } else {
                let same_tier = pool.iter()
                    .filter(|item| common::sacrifice_rarity(&detail, item, 9) == Some(tier))
                    .cloned().collect::<Vec<_>>();
                let count = if id == CUP { 2 } else { 1 };
                let random = random::keyed(
                    &mut candidate, &current, "relic-exchange", &format!("{}|{instance}", event["index"]),
                );
                let picked = draw(random, same_tier, count);
                RuleError::reject_if(picked.len() < count, "该收藏品的交换池没有足够可用奖励")?;
                picked
            };
            let extra: usize = active_buffs(pkg, &current).into_iter()
                .filter(|buff| buff.key == "gift_on_sacrifice"
                    && buff.text("id").as_deref() == Some("pool_sacrifice_rdm"))
                .filter_map(|buff| buff.num("count"))
                .map(|count| count as usize)
                .sum();
            if extra > 0 {
                // 备用梁的额外随机池与原交换档位独立，奖励随同一场景落盘。
                let random = random::keyed(
                    &mut candidate, &current, "sacrifice-gift", &format!("{}|{instance}", event["index"]),
                );
                ids.extend(draw(random, pool, extra));
            }
            rogue_5_mechanics::trade_hope(pkg, &current, &mut player, "gift_on_sacrifice");
            player["pending"][0] = common::exchange_result(&mut candidate, &scene, &accept, ids)?;
            candidate.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", instance])?;
        }
        ext_remove(&mut candidate, EXCHANGE)?;
        candidate.save_part("player", player)?;
        crate::rlv2::endbook::note_current_scene(&mut candidate, pkg, now)?;
        *state = candidate;
        Ok(Vec::new())
    }
}

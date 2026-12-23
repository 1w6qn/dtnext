//! Mode admission and the independent SAN/difficulty runtime effects.

pub(in crate::rlv2) mod difficulty {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;
    use crate::rlv2::difficulty_effects;
    use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
    use crate::rlv2::rogue_2_progress::{THEME, run_development};

    pub(in crate::rlv2) fn opening(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        current: &mut Value,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let difficulty = difficulty_effects::current(pkg, current);
        let mut pushes = Vec::new();
        let before = current["module"]["san"]["sanity"].as_i64();
        if let Some(before) = before.filter(|_| difficulty.enabled("sanity")) {
            let after = (before + difficulty.count("sanity")).max(0);
            current["module"]["san"]["sanity"] = json!(after);
            pushes.push(push::message("rlv2SanRangeChg", json!({"sanAfter":after,"sanBefore":before})));
        }
        let Some(relic) = difficulty.opening_relic() else { return Ok(pushes) };
        gain_difficulty_relic(state, pkg, current, relic, now)?;
        pushes.push(push::random_relic(relic));
        Ok(pushes)
    }

    pub(in crate::rlv2) fn enter_floor(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        current: &mut Value,
        zone: i64,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let detail=pkg.rogue_detail(THEME);
        let zone_id=format!("zone_{zone}");
        let floor_buffs = View::new(THEME).with_package(pkg).with_current(current).active(Phase::EnterFloor);
        let draws = floor_buffs.numbers(EffectQuery::new("zone_into_random_relic", "count", Stack::Sum)
            .with_label("zone", &zone_id).with_label("sub_type", "CURSE"))
            .map(|n| n as i64).sum();
        let gifts=curse_rewards(pkg,current,detail.as_ref(),draws,now)?;
        crate::rlv2::rogue_2_progress::note_zone(state, current, zone)?;
        let mut module = current["module"].take();
        grant_floor_dice(pkg, current, &mut module);
        current["module"] = module;
        let mut mutation = false;
        if held_buffs(pkg, current).any(|buff| buff.key == "zone_into_mutation") {
            if let Some(detail) = detail.as_ref() {
                crate::rlv2::dice::grant_immediate_mutation(state, pkg, detail, current, now, &format!("relic-mutation|{zone}"))?;
                mutation = true;
            }
        }
        if mutation {
            state.save_part(crate::rlv2::common::RunSection::Troop, &current["troop"])?;
            crate::rlv2::rogue_2_progress::note_symbols(state, current)?;
        }
        let mut pushes=Vec::new();
        for relic in gifts {
            gain_difficulty_relic(state, pkg, current, &relic, now)?;
            let relic_effects = View::new(THEME).with_package(pkg).definition(Phase::EnterFloor, &relic);
            let count = relic_effects.numbers(EffectQuery::new("immediate_mutation", "count", Stack::Sum))
                .map(|n| n as i64).sum::<i64>();
            if let Some(detail)=detail.as_ref().filter(|_|count>0) {
                for i in 0..count {
                    let salt=if i==0 {relic.clone()} else {format!("{relic}|{i}")};
                    crate::rlv2::dice::grant_immediate_mutation(state,pkg,detail,current,now,&salt)?;
                }
                state.save_part(crate::rlv2::common::RunSection::Troop,&current["troop"])?;
                crate::rlv2::rogue_2_progress::note_symbols(state,current)?;
            }
            pushes.push(push::random_relic(&relic));
        }
        Ok(pushes)
    }

    fn gain_difficulty_relic(state: &mut PlayerState, pkg: &crate::Context<'_>, current: &mut Value, relic: &str, now: i64) -> RuleResult {
        gain_exploration_relic(state, pkg, current, THEME, relic, now)?;
        let mut player = current["player"].take();
        crate::rlv2::economy::RewardSource::Effect.record_challenge(pkg, current, &mut player, "RELIC", 1);
        current["player"] = player;
        Ok(())
    }

    /// Only the mandatory grant is native. Local pool membership, roll weights and
    /// entry dates are opt-in, and an exhausted pool never duplicates an owned item.
    fn curse_rewards(pkg:&Package,current:&Value,detail:Option<&Record<'_>>,count:i64,now:i64)->RuleResult<Vec<String>> {
        if count<=0 {return Ok(Vec::new());}
        let missing=|| RuleError::bad_request("当前内容包未列出本层必获遭诅古物的候选和抽取权重，进层未执行");
        if !pkg.allows_custom_rlv2_rules() {return Err(missing());}
        let detail=detail.ok_or_else(missing)?;
        let pool=difficulty_effects::curse_pool(pkg)?;
        if pool.is_empty() {return Err(missing());}
        let mut candidates=Vec::new();
        for slot in pool {
            let id=slot.id.as_str();
            let weight=u64::from(slot.weight);
            if detail.dict_record("Relics",id).is_none()
                || detail.dict_record("Items",id).and_then(|item|item.i64("SubType"))
                    .and_then(|v|pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType",v))!=Some("CURSE") {return Err(missing());}
            if let Some(enroll)=&slot.enroll {
                let gate=detail.dict_record("Enrolls",enroll)
                    .and_then(|r|r.i64("EnrollTime")).ok_or_else(missing)?;
                if now<gate {continue;}
            }
            if !has_relic(current,id) {candidates.push((id,weight));}
        }
        let mut result=Vec::new();
        let mut rng=SeededRng::new(seed(now,THEME,"pure_curse_gift"));
        while (result.len() as i64)<count && !candidates.is_empty() {
            let total=candidates.iter().try_fold(0u64,|n,(_,w)|n.checked_add(*w)).ok_or_else(missing)?;
            let mut roll=(rng.next_f64()*total as f64) as u64;
            let index=candidates.iter().position(|(_,w)|{if roll<*w {true} else {roll-=*w;false}}).ok_or_else(missing)?;
            result.push(candidates.remove(index).0.to_owned());
        }
        Ok(result)
    }

    pub(in crate::rlv2) fn grant_floor_dice(pkg: &Package, current: &Value, module: &mut Value) {
        let effects = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::EnterFloor, true);
        let dice: i64 = effects.numbers(EffectQuery::new("zone_into_reward", "count", Stack::Sum)
            .with_label("id", "rogue_2_dice"))
            .map(|n| n as i64)
            .sum();
        if dice > 0 {
            let before = module["dice"]["count"].i64_or_zero();
            module["dice"]["count"] = json!(before.saturating_add(dice));
        }
    }

    pub(in crate::rlv2) fn battle_runes(state: &mut PlayerState, pkg: &Package, zone: i64) -> Vec<Value> {
        let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
        let effects = difficulty_effects::current(pkg, &current);
        let unlocked = run_development(state);
        let mut runes = Vec::new();
        if let Some(card) = battle_dice_card(pkg, &current) {
            let count = battle_dice_limit(pkg, &current);
            runes.push(json!({"key":"misc_insert_token_card","blackboard":[
                {"key":"token_key","valueStr":card},number("level",1.0),number("skill",0.0),number("cnt",count as f64)
            ]}));
        }
        // Owned status intentionally includes used slots here: old Caerula saves
        // keep passive battle properties in those slots. Other themes opt out.
        let event = View::new(THEME).with_package(pkg).with_current(&current)
            .with_unlocked(unlocked.as_ref()).active_with_used(Phase::Battle, true);
        for buff in event.into_buffs().filter(|b| matches!(b.key.as_str(),
            "char_attribute_mul" | "char_attribute_add" | "level_char_limit_add" |
            "global_buff_normal" | "global_buff_stack" | "enemy_attribute_add" | "enemy_attribute_mul")) {
            // This theme's original wire contract preserves nullable numbers on
            // label entries; blackboard order and independent items are untouched.
            let board: Vec<_> = buff.entries.into_iter().map(|(key,value,text)|
                json!({"key":key,"value":value,"valueStr":text})).collect();
            runes.push(json!({"key":buff.key,"blackboard":board}));
        }
        for (effect, prefab, attr, selector, percent) in [
            ("ep", "rogue_2_ep_damage_scale", "ep_damage_scale", None, true),
            ("boss.atkDef", "enemy_atk_down", "atk", Some("BOSS"), true),
            ("boss.atkDef", "enemy_def_down", "def", Some("BOSS"), true),
            ("enemy.move", "enemy_move_speed_down", "move_speed", None, true),
            ("enemy.asp", "enemy_attack_speed_down", "attack_speed", None, false),
            ("elite.hp", "enemy_max_hp_down", "max_hp", Some("ELITE|BOSS"), true),
            ("elite.atkDefHp", "enemy_atk_down", "atk", Some("ELITE|BOSS"), true),
            ("elite.atkDefHp", "enemy_def_down", "def", Some("ELITE|BOSS"), true),
            ("elite.atkDefHp", "enemy_max_hp_down", "max_hp", Some("ELITE|BOSS"), true),
        ] {
            if effects.enabled(effect) {
                let n = if percent { 1.0 + effects.fraction(effect) } else { effects.count(effect) as f64 };
                runes.push(global(prefab, attr, n, selector));
            }
        }
        if effects.enabled("spawn.duration") {
            runes.push(json!({"key":"global_buff_normal","blackboard":[
                {"key":"key","valueStr":"rogue_2_enroll_3_difficulty_18"},
                number("duration", effects.count("spawn.duration") as f64),
                number("atk", effects.fraction("spawn.atk")),
                number("damage_resistance", -effects.fraction("spawn.resist")),
            ]}));
        }
        if effects.enabled("floor.atk") || effects.enabled("floor.hp") {
            // 抓包每个楼层重复一组倍率，客户端逐组叠乘。
            let layers = if zone == 7 {
                crate::ext::ext_get(state, &["rlv2", "portal", "hidden", "7"])
                    .and_then(|origin| origin["returnZone"].as_i64())
                    .unwrap_or(5)
            } else {
                zone
            }
            .clamp(1, 6);
            for _ in 0..layers {
                runes.push(global(
                    "enemy_atk_down",
                    "atk",
                    1.0 + effects.fraction("floor.atk"),
                    None,
                ));
                runes.push(global(
                    "enemy_max_hp_down",
                    "max_hp",
                    1.0 + effects.fraction("floor.hp"),
                    None,
                ));
            }
        }
        runes
    }

    // 战斗卡、预投结果及实际结算共用分队配置的总次数，并非额外增加的次数。
    pub(in crate::rlv2) fn battle_dice_limit(pkg: &Package, current: &Value) -> i64 {
        let effects = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::Battle, true);
        effects.numbers(EffectQuery::new("battle_dice_up", "count", Stack::Max))
            .map(|count| count as i64)
            .max()
            .unwrap_or(1)
    }

    pub(in crate::rlv2) fn battle_dice_card(pkg: &Package, current: &Value) -> Option<String> {
        let id = current["module"]["dice"]["id"]
            .as_str()
            .unwrap_or("rogue_2_dice_1");
        let dice = pkg.rogue_module(THEME)?.table("Dice")?;
        let card = dice.dict_record("Dice", id)?.str("BattleDiceId")?;
        let detail = pkg.rogue_detail(THEME)?;
        detail.dict_record("Traps", card)?
            .str("TrapId")
            .map(str::to_owned)
    }

    pub(in crate::rlv2) fn band_buffs<'a>(
        pkg: &'a Package,
        current: &'a Value,
        phase: &str,
    ) -> impl Iterator<Item = RelicBuff> + 'a {
        crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current).bands_at(phase,true)
    }

    pub(in crate::rlv2) fn held_buffs<'a>(
        pkg: &'a Package,
        current: &'a Value,
    ) -> impl Iterator<Item = RelicBuff> + 'a {
        crate::rlv2::content::inventory_buffs(pkg, current, THEME, true)
    }

    fn number(key: &str, value: f64) -> Value {
        json!({"key":key,"value":value})
    }

    fn global(key: &str, attr: &str, value: f64, selector: Option<&str>) -> Value {
        let mut board = vec![json!({"key":"key","valueStr":key}), number(attr, value)];
        if let Some(selector) = selector {
            board.push(json!({"key":"selector.enemy_level_type","valueStr":selector}));
        }
        json!({"key":"global_buff_normal","blackboard":board})
    }
}

pub(crate) mod modes {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::opening::sync_months;
    use crate::rlv2::*;

    const THEME: &str = "rogue_2";
    const MONTH_TEAM: &str = "MONTH_TEAM";
    const CHALLENGE: &str = "CHALLENGE";

    fn topic_stored(pkg: &Package, now: i64) -> bool {
        pkg.rogue_topic(THEME)
            .and_then(|topic| topic.i64("FullStoredTime"))
            .is_some_and(|end| end > 0 && now >= end)
    }

    fn challenges<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
        detail.records("Challenges").filter_map(|row| row.table("Value"))
    }

    pub(crate) fn sync_outer(pkg: &Package, outer: &mut Value, now: i64) {
        let detail = some_or!(pkg.rogue_detail(THEME), return);
        let normal_ending = outer["record"]["endingCnt"]["NORMAL"].as_object()
            .is_some_and(|counts| counts.values().any(|count| count.i64_or_zero() > 0));
        let normal_run = normal_ending
            || outer["record"]["modeCnt"]["NORMAL"].i64_or_zero()
                > 0
            || outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64()
                == Some(1);
        let has_saved_access = outer["collect"]["mode"][CHALLENGE]["state"].as_i64() == Some(1);
        let challenge_open = (normal_ending || has_saved_access)
            && common::mode_grades(&detail, CHALLENGE)
                .any(|(_, row)| common::enrollment_open(&detail, row.str("EnrollId"), now));
        for (mode, open) in [(MONTH_TEAM, normal_run), (CHALLENGE, challenge_open)] {
            let entry = &mut outer["collect"]["mode"][mode];
            if open || entry.is_null() {
                *entry = json!({"state":i64::from(open),"progress":[0,1]});
            }
        }
        if normal_run {
            sync_months(outer, &detail, |row| monthly::month_available(pkg, THEME, row, now));
        }
        if challenge_open {
            if !outer["challenge"].is_object() {
                outer["challenge"] = json!({"reward":{},"grade":{},"collect":{},"highScore":{}});
            }
            let mut rows: Vec<_> = challenges(&detail).collect();
            rows.sort_by_key(|row| (row.i64("ChallengeGroup"), row.i64("SortId")));
            let mut previous_group = None;
            let mut previous_complete = false;
            for row in rows {
                let id = some_or!(row.str("ChallengeId"), continue);
                let group = row.i64("ChallengeGroup");
                let done = common::challenge_completed(outer, id);
                let open = group != previous_group || previous_complete;
                let existing = outer["challenge"]["grade"][id].i64_or_zero();
                outer["challenge"]["grade"][id] = json!(if done {
                    2
                } else {
                    existing.max(i64::from(open))
                });
                previous_group = group;
                previous_complete = done;
            }
        }
    }

    pub(in crate::rlv2) fn check_entry(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        mode: &str,
        id: Option<&str>,
        grade: i64,
        now: i64,
    ) -> RuleResult<Option<Value>> {
        RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
        RuleError::reject_if(authored_reopen_cooldown_active(state, pkg, THEME, mode, now), "水月与深蓝之树仍在重返陆地冷却中")?;
        let mut outer = state
            .get(&["rlv2", "outer", THEME])
            .unwrap_or_else(|| json!({}));
        sync_outer(pkg, &mut outer, now);
        let id = id.unwrap_or_default();
        let character = match mode {
            MONTH_TEAM if grade == 0 => {
                let allowed = outer["monthTeam"]["valid"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)));
                let row = detail.dict_record("MonthSquad", id)
                    .filter(|_| {
                        allowed && outer["collect"]["mode"][MONTH_TEAM]["state"].as_i64() == Some(1)
                    }).or_bad_request("该追忆映射尚未开放")?;
                let member = row.list("TeamChars").and_then(|chars| chars.table(0))
                    .and_then(crate::rlv2::starting_character::Member::from_month)
                    .or_internal("追忆映射干员内容缺失")?;
                Some(monthly::build_character(pkg, THEME, member)?)
            }
            CHALLENGE if grade == 0 => {
                if outer["collect"]["mode"][CHALLENGE]["state"].as_i64() != Some(1)
                    || outer["challenge"]["grade"][id].i64_or_zero() < 1
                {
                    return Err(RuleError::bad_request("该深入探索条目尚未开放"));
                }
                None
            }
            MONTH_TEAM | CHALLENGE => return Err(RuleError::bad_request("集成战略模式不支持该难度")),
            _ => None,
        };
        state.set_value(&["rlv2", "outer", THEME], outer)?;
        Ok(character)
    }

    pub(in crate::rlv2) fn investigation(current: &Value) -> Option<i64> {
        let game = current.get("game")?;
        if game["theme"].as_str() != Some(THEME) || game["mode"].as_str() != Some(CHALLENGE) {
            return None;
        }
        game["predefined"]
            .as_str()?
            .strip_prefix("rogue_2_challenge_")?
            .parse()
            .ok()
    }

    // 月队的固定开局藏品没有列在 MonthSquad（Items 是完成奖励）。
    pub(in crate::rlv2) fn opening_relics(
        pkg: &Package, detail: &Record<'_>, mode: &str, id: &str,
    ) -> RuleResult<Vec<String>> {
        if mode == "CHALLENGE" {
            let items = crate::rlv2::opening::challenge_holdings(pkg, detail, THEME, id)?.items;
            return Ok(items);
        }
        let monthly: &[&str] = if mode == "MONTH_TEAM" {
            match id {
                "month_team_1" => &["rogue_2_relic_fight_127"],
                "month_team_2" => &["rogue_2_relic_fight_107"],
                "month_team_3" => &["rogue_2_relic_fight_130"],
                "month_team_4" => &["rogue_2_relic_fight_30"],
                "month_team_5" => &["rogue_2_relic_fight_85"],
                "month_team_6" => &["rogue_2_relic_fight_80"],
                "month_team_7" => &["rogue_2_relic_fight_54"],
                "month_team_8" => &["rogue_2_relic_fight_132"],
                _ => &[],
            }
        } else {
            &[]
        };
        Ok(monthly.iter().map(|id| (*id).to_owned()).collect())
    }

    pub(in crate::rlv2) fn opening_virtues(
        state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>,
        current: &mut Value, now: i64, pool: Option<&RunPoolConfig>,
    ) -> RuleResult<Vec<Value>> {
        let (fixed, random) = match investigation(current) {
            Some(6) => (Some("rogue_2_virtue_12"), 0),
            Some(7) => (Some("rogue_2_virtue_13"), 1),
            Some(8) => (None, 4),
            _ => return Ok(Vec::new()),
        };
        let before = current["buff"]["squadBuff"].array_items().filter_map(Value::as_str)
            .map(str::to_owned).collect::<std::collections::BTreeSet<_>>();
        if let Some(virtue) = fixed.filter(|id| !before.contains(*id)) {
            if !current["buff"]["squadBuff"].is_array() { current["buff"]["squadBuff"] = json!([]); }
            if let Some(rows) = current["buff"]["squadBuff"].as_array_mut() { rows.push(json!(virtue)); }
        }
        if random > 0 {
            let draw = crate::rlv2::random::RunRandom::load(state)?
                .derive(crate::rlv2::random::RngDomain::Opening, &["initial-virtues"]) as i64;
            crate::rlv2::dice::grant_immediate_virtues(detail, current, draw, "investigation-start", random);
        }
        let virtues: Vec<String> = current["buff"]["squadBuff"].array_items()
            .filter_map(Value::as_str).filter(|id| !before.contains(*id)).map(str::to_owned).collect();
        let mut player = current["player"].take();
        let pushes = apply_virtue_effects(state,pkg,detail,current,&mut player,now,"initial",&virtues,pool)?;
        current["player"] = player;
        Ok(pushes)
    }

    pub(in crate::rlv2) fn apply_virtue_effects(
        state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>,
        current: &mut Value, player: &mut Value, now: i64, event: &str,
        virtues: &[String], pool: Option<&RunPoolConfig>,
    ) -> RuleResult<Vec<Value>> {
    crate::rlv2::economy::register_squad_uses(state,pkg,current,event,virtues)?;
        let mut pushes = Vec::new();
        let grant = RunRewards::new(pkg, THEME, detail, now).from_source(crate::rlv2::economy::RewardSource::Effect);
        for virtue in virtues {
            for reward in virtue_relics(state, pkg, detail, virtue, event, pool)? {
                let Some(relic) = reward.field_str("id") else { continue };
                let count = |v:&Value| v["inventory"]["relic"].object_values().filter(|r| r["id"].as_str()==Some(relic)).count();
                let before = count(current);
                let effects = grant.item(state, player, current, &reward)?;
                for _ in 0..count(current).saturating_sub(before) {
                    pushes.push(crate::rlv2::push::random_relic(relic));
                }
                pushes.extend(effects);
            }
            // Rewards of this virtue are presented before the virtue itself.
            pushes.push(crate::rlv2::push::message("rlv2GotSquadBuff", json!({"idList":[virtue]})));
        }
        Ok(pushes)
    }

    fn virtue_relics(
        state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, virtue: &str,
        event: &str, pool: Option<&RunPoolConfig>,
    ) -> RuleResult<Vec<Value>> {
        let Some(buffs) = detail.dict_record("SquadBuffData", virtue).and_then(|row| row.list("Buffs"))
        else { return Ok(Vec::new()); };
        let mut rewards = Vec::new();
        for (ordinal, buff) in buffs.records().enumerate() {
            if buff.str("Key") != Some("immediate_reward") { continue; }
            let field = |key: &str| buff.records("Blackboard").find(|row| row.str("Key") == Some(key));
            let Some(id) = field("id").and_then(|row| row.nonempty_str("ValueStr")) else { continue };
            let Some(count) = field("count").and_then(|row| row.f32("Value")).filter(|n| {
                n.is_finite() && n.fract() == 0.0 && *n > 0.0 && f64::from(*n) <= f64::from(i32::MAX)
            }) else { continue };
            let count = count as i64;
            if crate::rlv2::content::roguelike_item_type(pkg, detail, id).as_deref() == Some("RELIC") {
                rewards.push(json!({"id":id,"count":count}));
                continue;
            }
            let ordinal = ordinal.to_string();
            let saved = ["rlv2","run","virtueRewards",event,virtue,ordinal.as_str()];
            if let Some(rows) = crate::ext::ext_get(state, &saved).and_then(|v| v.as_array().cloned()) {
                rewards.extend(rows);
                continue;
            }
            // Only the pool key/count are authored. Never infer membership or
            // weights from the single observed payout or all known relics.
            let kind = match id {
                "pool_meide_challenge" => Some(PoolKind::VirtueChallengeRelic),
                "pool_meide" => Some(PoolKind::VirtueRelic),
                _ => None,
            };
            let mut actual = Vec::new();
            if let Some((pool,kind)) = kind.and_then(|k| pool.filter(|p| p.has_pool(k)).map(|p| (p,k))) {
                let candidates = pool.members(kind).map(str::to_owned).collect::<Vec<_>>();
                RuleError::internal_if(candidates.iter().any(|candidate|
                    detail.dict_record("Relics", candidate).is_none()
                        || crate::rlv2::content::roguelike_item_type(pkg, detail, candidate).as_deref() != Some("RELIC")),
                    "本地启示藏品池含有未在当前主题定义的藏品")?;
                let root = crate::rlv2::random::RunRandom::load(state)?;
                for i in 0..count {
                    let copy = i.to_string();
                    let draw = root.derive(crate::rlv2::random::RngDomain::Reward,
                        &["virtue",event,virtue,&ordinal,&copy,id]);
                    if let Some(relic) = pick_pool_n(draw,&candidates,1,Some(pool),kind).into_iter().next() {
                        actual.push(json!({"id":relic,"count":1}));
                    }
                }
            }
            if !actual.is_empty() {
                crate::ext::ext_set(state, &saved, json!(actual))?;
                rewards.extend(actual);
            } else {
                crate::ext::ext_set(state, &["rlv2","run","deferredVirtueRewards",event,virtue,&ordinal],
                    json!({"id":id,"count":count}))?;
            }
        }
        Ok(rewards)
    }

    pub(in crate::rlv2) fn monthly_tickets(
        theme: &str,
        group: &str,
        now: i64,
        pool: Option<&RunPoolConfig>,
    ) -> Vec<String> {
        let ranged = ["sniper", "caster", "support", "medic"];
        let melee = ["pioneer", "warrior", "tank", "special"];
        let professions = match group {
            "recruit_group_m3" => melee.to_vec(),
            "recruit_group_m8" => ranged.into_iter().chain(melee).collect(),
            _ => ranged.to_vec(),
        };
        let ids: Vec<_> = professions
            .into_iter()
            .map(|profession| format!("{theme}_recruit_ticket_{profession}"))
            .collect();
        (0..2)
            .flat_map(|slot| {
                pick_pool_n(
                    seed(now, theme, &format!("{group}|{slot}")),
                    &ids,
                    1,
                    pool,
                    PoolKind::RecruitTicket,
                )
            })
            .collect()
    }

    fn default_task<'a>(detail: &Record<'a>, id: &str) -> Option<Record<'a>> {
        let challenge = detail.dict_record("Challenges", id)?;
        challenge.dict_record("ChallengeTasks", challenge.str("DefaultTaskId")?)
    }

    pub(in crate::rlv2) fn opening_mission(detail: &Record<'_>, mode: &str, id: &str) -> Option<Value> {
        if mode != CHALLENGE {
            return None;
        }
        let task = default_task(detail, id)?;
        let params = task.list("CompletionParams")?;
        let count: i64 = params.str(0)?.parse().ok()?;
        Some(json!([{"tmpl":task.str("CompletionClass")?,"progress":[0,count]}]))
    }

    pub(in crate::rlv2) fn progress(
        pkg: &Package,
        current: &Value,
        player: &mut Value,
        event: &str,
        argument: &str,
        amount: i64,
    ) {
        if investigation(current).is_none()
            || amount <= 0
            || player["innerMission"][0]["tmpl"].as_str() != Some(event)
        {
            return;
        }
        let detail = some_or!(pkg.rogue_detail(THEME), return);
        let id = current["game"]["predefined"].str_or_empty();
        let params = some_or!(default_task(&detail, id).and_then(|task| task.list("CompletionParams")), return);
        if params
            .str(1)
            .is_some_and(|allowed| !allowed.split(',').any(|item| item == argument))
        {
            return;
        }
        let before = player["innerMission"][0]["progress"][0].i64_or_zero();
        let after = if event == "ZONE_ENTER" {
            before.max(amount)
        } else {
            before.saturating_add(amount)
        };
        player["innerMission"][0]["progress"][0] = json!(after);
    }

    pub(in crate::rlv2) fn recruit(pkg: &Package, current: &Value, player: &mut Value, member: &Value) {
        if investigation(current) == Some(2) {
            if let Some(profession) = common::member_profession(pkg, member) {
                progress(pkg, current, player, "CHAR_RECRUIT", &profession, 1);
            }
        }
    }

    pub(in crate::rlv2) fn record_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
        let current = state.get(&["rlv2", "current"]).unwrap_or_default();
        if matches!(investigation(&current), Some(11 | 12)) {
            let ids = crate::rlv2::rogue_5_mechanics::squad_members(squad);
            crate::ext::ext_set(state, &["rlv2", "battle", "investigationSquad"], json!(ids))?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn finish_investigation(
        pkg: &Package,
        current: &Value,
        player: &mut Value,
        battle: &Value,
        ending: &str,
    ) {
        let id = some_or!(investigation(current), return);
        if id == 8 {
            progress(pkg, current, player, "ENDING_PASS", ending, 1);
            return;
        }
        if !matches!(id, 11 | 12) {
            return;
        }
        let detail = some_or!(pkg.rogue_detail(THEME), return);
        let id = current["game"]["predefined"].str_or_empty();
        let params = some_or!(default_task(&detail, id).and_then(|task| task.list("CompletionParams")), return);
        let required = some_or!(params.str(3).and_then(|num| num.parse::<usize>().ok()), return);
        let actual = battle["investigationSquad"].array_items()
            .filter_map(Value::as_str)
            .filter_map(|id| common::member_profession(pkg, &current["troop"]["chars"][id]))
            .filter(|role| Some(role.as_str()) == params.str(2))
            .count();
        if actual >= required {
            progress(pkg, current, player, "ENDING_PROFESSION_PASS", ending, 1);
        }
    }

    pub(in crate::rlv2) fn awards_samples(pkg: &Package, row: &Record<'_>, now: i64) -> bool {
        monthly::month_available(pkg, THEME, row, now) && !topic_stored(pkg, now)
    }
}

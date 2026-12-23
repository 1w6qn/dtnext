use crate::rlv2::{battle::{policy::finish::{FinishInput, Resolution, RewardExtras}}, battle_reward, common::pending_event, content};
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) struct RewardRequest<'a, 'b, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub battle: &'a FinishInput<'b>,
    pub result: &'a Resolution,
    pub player: &'a Value,
    pub before_level: i64,
    pub detail: &'a Record<'a>,
    pub extras: RewardExtras,
}

pub(in crate::rlv2) trait RewardRules: Sync {
    fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { ordinary(p) }
    fn drawn(&self, _p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { Ok(Vec::new()) }
    fn show(&self) -> &'static str { "1" }
}

fn ordinary(p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
    let mut groups = Vec::new();
    battle_reward::append_recruit_ticket_rewards(
        p.state, p.pkg, p.detail, p.battle.theme, p.battle.now, p.battle.snapshot["battleId"].str_or_empty(), &mut groups,
    )?;
    Ok(groups)
}

/// Add options only to a collectible reward that has already been rolled.
/// The caller supplies that group's actual pool and an independent RNG.
pub(in crate::rlv2) fn extend_collectible_choices<'a>(
    pkg: &Package, current: &Value, items: &mut Vec<Value>,
    pool: impl IntoIterator<Item = &'a str>, config: Option<&crate::rlv2::RunPoolConfig>,
    rng: &mut crate::rlv2::SeededRng,
) {
    use crate::rlv2::{PoolKind, pool_index};
    let Some(theme) = current["game"]["theme"].as_str() else { return; };
    if items.is_empty() { return; }
    let count = content::inventory_buffs(pkg, current, theme, false)
        .filter(|buff| buff.key == "battle_extra_relic")
        .filter_map(|buff| buff.num("count"))
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n > 0.0)
        .fold(0usize, |sum, n| sum.saturating_add(n as usize));
    if count == 0 { return; }

    let mut shown = items.iter().filter_map(|item| item.field_str("id"))
        .map(|id| content::effective_relic_id(pkg, current, id).to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut remaining: Vec<String> = pool.into_iter()
        .filter(|id| !shown.contains(content::effective_relic_id(pkg, current, id)))
        .map(str::to_owned).collect();
    let mut sub = items.iter().filter_map(|item| item.field_i64("sub")).max().unwrap_or(-1);
    for _ in 0..count.min(remaining.len()) {
        let Some(index) = pool_index(rng, &remaining, config, PoolKind::ItemRelic) else { break; };
        let id = remaining.remove(index);
        let public = content::effective_relic_id(pkg, current, &id).to_owned();
        remaining.retain(|id| content::effective_relic_id(pkg, current, id) != public);
        if shown.insert(public) {
            sub = sub.saturating_add(1);
            items.push(json!({"id":id,"count":1,"sub":sub}));
        }
    }
}

impl RewardRequest<'_, '_, '_> {
    /// Build the one public pending event, after resource and level effects have been projected.
    pub(super) fn event(self, rules: &dyn RewardRules, seq: i64, earn: Value) -> RuleResult<Value> {
        let pkg = self.pkg;
        // The loot choice, weights and RNG remain canonical. Project only
        // the already materialized reward's public native ID for this run.
        let run = matches!(self.battle.theme, "rogue_3" | "rogue_4" | "rogue_5")
            .then(|| self.state.get(&["rlv2", "current", "game"]))
            .flatten()
            .map(|game| json!({"game":game}));
        let mut groups = if self.result.verdict.special.is_draw(self.battle.outcome) {
            rules.drawn(self)?
        } else if self.result.victory {
            rules.won(self)?
        } else {
            Vec::new()
        };
        if let Some(run) = run.as_ref() {
            for item in groups.iter_mut()
                .flat_map(|group| group["items"].as_array_mut().into_iter().flatten())
            {
                let Some(id) = item.field_str("id") else { continue; };
                let variant = content::effective_relic_id(pkg, run, id);
                if variant != id {
                    item["id"] = json!(variant);
                }
            }
        }
        Ok(pending_event("BATTLE_REWARD", seq, json!({"battleReward":{
            "earn":earn, "rewards":groups, "show":rules.show(), "state":0,
        }})))
    }
}

pub(in crate::rlv2) mod claim {
    use crate::rlv2::{
        battle::policy::finish::{Rogue6, Rogue2, Rogue5, Legacy, Rogue1, Rogue3, Rogue4},
        common::{next_event_index, pending_event, run_counter_add, set_event_seq},
    };
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::{
        dice_event_content, economy::{ResourceQuote, SpendKind, locked_chest_quote}, pools::RunPoolConfig,
        rogue_1::endings, rogue_2::{combat, commission, modes}, rogue_3::{chaos, progress},
        rogue_4::{challenge, mechanics}, rogue_5::copper, rogue_6::{mechanics as grid, scrap},
        runtime::pending::PendingQueue,
    };

    pub(in crate::rlv2) struct ClaimPhase<'a, 'p> {
        pub state: &'a mut PlayerState,
        pub pkg: &'a crate::Context<'p>,
        pub player: &'a mut Value,
        pub current: &'a mut Value,
        pub theme: &'a str,
        pub detail: &'a Record<'a>,
        pub pool: Option<&'a RunPoolConfig>,
        pub index: i64,
        pub sub: i64,
    }

    #[derive(Clone, Copy, Default, PartialEq, Eq)]
    pub(in crate::rlv2) enum ClaimAction {
        #[default]
        Grant,
        Decline,
        Roll,
    }

    #[derive(Default)]
    pub(in crate::rlv2) struct ClaimPlan {
        pub action: ClaimAction,
        tracked_before: Option<i64>,
    }

    pub(in crate::rlv2) trait ClaimRules: Sync {
        fn awards_recruit_tickets(&self) -> bool { true }
        fn filter_tickets(&self, _state: &mut PlayerState, _pool: &mut Vec<String>) -> RuleResult { Ok(()) }
        fn special_ticket(&self, _current: &Value) -> Option<&'static str> { None }
        fn ticket_override(&self, _pkg: &Package, _current: &Value, _ticket: &str, _source: &str) -> Option<String> { None }
        fn preflight(&self, _p: &mut ClaimPhase<'_, '_>, _item: &mut Value) -> RuleResult<ClaimPlan> { Ok(ClaimPlan::default()) }
        fn granted(&self, _p: &mut ClaimPhase<'_, '_>, _item: &Value, _plan: ClaimPlan) -> RuleResult { Ok(()) }
        fn close_markers(&self, _state: &mut PlayerState) -> RuleResult { Ok(()) }
        fn post_transition(&self, _state: &mut PlayerState, _pkg: &Package, _now: i64, _current: &mut Value, _player: &mut Value, _pushes: &mut Vec<Value>) -> RuleResult<bool> { Ok(false) }
        fn before_map_update(&self, _state: &mut PlayerState, _current: &Value) -> RuleResult { Ok(()) }
        fn persist_changed_parts(&self) -> &'static [&'static str] { &[] }
        fn persists_module_with_map(&self) -> bool { false }
    }

    impl ClaimRules for Legacy {}
    impl ClaimRules for Rogue3 {}
    impl ClaimRules for Rogue1 {
        fn preflight(&self, p: &mut ClaimPhase<'_, '_>, item: &mut Value) -> RuleResult<ClaimPlan> {
            if item["_actual_id"].as_str() == Some("1234") {
                let group = p.index.to_string();
                let path = ["rlv2", "run", "dramaRewards", &group];
                let actual = crate::ext::ext_get(p.state, &path).filter(Value::is_string).or_bad_request("当前剧目奖励已失效")?;
                item["_actual_id"] = actual;
                crate::ext::ext_remove(p.state, &path)?;
            }
            Ok(ClaimPlan::default())
        }
        fn granted(&self, p: &mut ClaimPhase<'_, '_>, _item: &Value, _plan: ClaimPlan) -> RuleResult {
            endings::update_route(p.current, p.player);
            Ok(())
        }
        fn close_markers(&self, state: &mut PlayerState) -> RuleResult {
            crate::ext::ext_remove(state, &["rlv2", "run", "dramaRewards"])?;
            Ok(())
        }
    }

    impl ClaimRules for Rogue2 {
        fn special_ticket(&self, current: &Value) -> Option<&'static str> {
            match modes::investigation(current) {
                Some(11) => Some("rogue_2_recruit_ticket_special"),
                Some(12) => Some("rogue_2_recruit_ticket_support"),
                _ => None,
            }
        }
        fn preflight(&self, p: &mut ClaimPhase<'_, '_>, item: &mut Value) -> RuleResult<ClaimPlan> {
            let tracked_before = commission::resource(p.player, p.current);
            let action = if item["id"].as_str() != Some("rogue_2_treasure") { ClaimAction::Grant }
                else {
                    let (action, quote) = match combat::treasure_action(p.detail, p.sub)? {
                        combat::TreasureAction::Key =>
                            (ClaimAction::Grant, Some(locked_chest_quote(p.detail, p.theme)?)),
                        combat::TreasureAction::Dice { cost, .. } =>
                            (ClaimAction::Roll, Some(ResourceQuote::single(SpendKind::Reroll, cost)?)),
                        combat::TreasureAction::Break => (ClaimAction::Decline, None),
                    };
                    if let Some(quote) = quote {
                        item["_actual_id"].as_str().filter(|id| !id.is_empty()).or_bad_request("当前漂流秘匣没有已生成的奖励")?;
                        RuleError::reject_if(!quote.can_pay_parts(p.player, p.current), "开启漂流秘匣所需资源不足")?;
                        // The item grant charges the authored key once. The alternate
                        // route consumes its dice now and grants only through its continuation.
                        if action == ClaimAction::Roll { quote.pay_parts(p.player, p.current)?; }
                    }
                    action
                };
            Ok(ClaimPlan { action, tracked_before })
        }
        fn granted(&self, p: &mut ClaimPhase<'_, '_>, item: &Value, plan: ClaimPlan) -> RuleResult {
            if plan.action == ClaimAction::Roll {
                let combat::TreasureAction::Dice { cost, .. } = combat::treasure_action(p.detail, p.sub)? else {
                    return Err(RuleError::bad_request("漂流秘匣未选择掷骰"));
                };
                crate::rlv2::monthly::note_item_use(p.state, p.pkg, &p.current["game"], "DICE_POINT", cost)?;
                modes::progress(p.pkg, p.current, p.player, "ITEM_COST", "DICE_POINT", cost);
                combat::on_spend_dice(p.pkg, p.current, cost);
                let seq = next_event_index(p.state)?;
                let content = dice_event_content(p.pkg, p.theme, crate::rlv2::random::RunRandom::next(p.state, crate::rlv2::random::RngDomain::Dice, &["treasure"])?, p.current, p.detail,
                    "rogue_2_dicegroup_9", false, 0, Vec::new(), p.pool);
                crate::ext::ext_set(p.state, &["rlv2", "run", "treasure", &format!("e_{seq}")], item["_actual_id"].clone())?;
                let mut pending = PendingQueue::from_player(p.player);
                let anchor = pending.find_kind("BATTLE_REWARD")
                    .and_then(|(_,event)| crate::rlv2::runtime::pending::EventId::read(event).ok());
                let dice = pending_event("DICE", seq, content);
                if let Some(anchor) = anchor {
                    pending.insert_before(&anchor, [dice]);
                } else {
                    pending.prepend(dice);
                }
                pending.install(p.player);
                p.player["state"] = json!("PENDING");
                set_event_seq(p.state, seq + 1)?;
            }
            commission::resources(p.player, p.current, plan.tracked_before);
            Ok(())
        }
    }

    impl ClaimRules for Rogue4 {
        fn filter_tickets(&self, state: &mut PlayerState, pool: &mut Vec<String>) -> RuleResult {
            let current = mechanics::current(state)?;
            challenge::filter_tickets(&current, pool);
            Ok(())
        }
        fn persist_changed_parts(&self) -> &'static [&'static str] { &["module", "inventory", "troop"] }
    }

    impl ClaimRules for Rogue5 {
        fn ticket_override(&self, pkg: &Package, current: &Value, ticket: &str, source: &str) -> Option<String> {
            copper::active_buffs(pkg, current).into_iter().find_map(|buff| {
                (buff.key == "change_reward" && buff.text("from").as_deref() == Some(ticket)
                    && buff.text("mask").is_none_or(|mask| mask.split(',').any(|part| part.trim() == source)))
                    .then(|| buff.text("to")).flatten()
            })
        }
        fn persist_changed_parts(&self) -> &'static [&'static str] { &["module", "inventory"] }
    }

    impl ClaimRules for Rogue6 {
        fn awards_recruit_tickets(&self) -> bool { false }
        fn post_transition(&self, state: &mut PlayerState, pkg: &Package, now: i64, current: &mut Value, player: &mut Value, pushes: &mut Vec<Value>) -> RuleResult<bool> {
            grid::after_action(state, pkg, now, current, player, pushes)
        }
        fn before_map_update(&self, state: &mut PlayerState, current: &Value) -> RuleResult { scrap::removal_delta(state, current) }
        fn persists_module_with_map(&self) -> bool { true }
    }

    pub(in crate::rlv2) fn gain_rogue_3_totem(
        state: &mut PlayerState,
        pkg: &Package,
        current: &mut Value,
        id: &str,
        now: i64,
    ) -> RuleResult {
        let totem = some_or!(current.pointer("/module/totem").filter(|totem| totem.is_object()), return Ok(()));
        let mut pieces = totem["totemPiece"].as_array().cloned().unwrap_or_default();
        let index = pieces.iter()
            .filter_map(|piece| piece["index"].as_str()?.strip_prefix("t_")?.parse::<usize>().ok())
            .max().unwrap_or(pieces.len()).saturating_add(1);
        let index = format!("t_{index}");
        let mut piece = json!({"id": id, "index": index, "used": false, "ts": now});
        progress::mark_collected(state, pkg, "totem", id, now)?;
        if let Some(affix) = chaos::totem_affix(current, pkg, &index) {
            progress::mark_collected(state, pkg, "affix", &affix, now)?;
            piece["affix"] = json!(affix);
        }
        pieces.push(piece);
        current["module"]["totem"]["totemPiece"] = Value::Array(pieces);
        run_counter_add(state, &["samiTotem"], 1);
        Ok(())
    }
}

pub(in crate::rlv2) mod award {
    use crate::rlv2::runtime::{Decision, RunTxn, pending::PendingQueue};
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::exploration::refresh_cursor_fog;
    use crate::rlv2::*;

    pub(in crate::rlv2) use crate::rlv2::battle::policy::claim::gain_rogue_3_totem;
    use crate::rlv2::battle::policy::{BattleRules, claim::{ClaimAction, ClaimPhase}};

    pub(in crate::rlv2) fn recruit_ticket_variant(
        pkg: &Package,
        current: &Value,
        theme: &str,
        ticket_id: &str,
        source: &str,
    ) -> String {
        if let Some(id) = BattleRules::for_theme(theme).claim.ticket_override(pkg, current, ticket_id, source) {
            return id;
        }
        for (_, buffs) in active_relic_buffs(pkg, current, theme) {
            if let Some(variant) = buffs.into_iter().find_map(|buff| {
                if buff.key != "change_reward" || buff.text("from").as_deref() != Some(ticket_id) {
                    return None;
                }
                let mask = buff.text("mask").unwrap_or_default();
                if !mask.is_empty() && !mask.split(',').map(str::trim).any(|entry| entry == source) {
                    return None;
                }
                buff.text("to")
            }) {
                return variant;
            }
        }
        ticket_id.to_owned()
    }

    pub(in crate::rlv2) fn append_recruit_ticket_rewards(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        theme: &str,
        now: i64,
        battle_id: &str,
        rewards: &mut Vec<Value>,
    ) -> RuleResult {
        let hooks = BattleRules::for_theme(theme).claim;
        if !hooks.awards_recruit_tickets() { return Ok(()); }
        let current = some_or!(state.get(&["rlv2", "current"]), return Ok(()));
        let mut pool = crate::rlv2::recruit::battle_recruit_ticket_pool(detail, theme);
        hooks.filter_tickets(state, &mut pool)?;
        if pool.is_empty() {
            return Ok(());
        }
        let pool_config = crate::rlv2::active_pool_config(state, theme)?;
        let ticket_group = rewards.iter().position(|group| {
            group["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with(&format!("{theme}_recruit_ticket_")))
                })
            })
        });
        let ticket_group = match ticket_group {
            Some(index) => index,
            None => {
                let Some(ticket) = pick_pool_n(
                    seed(now, theme, &format!("battle-recruit|{battle_id}|base")),
                    &pool,
                    1,
                    pool_config.as_ref(),
                    PoolKind::RecruitTicket,
                )
                .pop() else {
                    return Ok(());
                };
                let index = rewards.len();
                rewards.push(json!({
                    "index": index,
                    "items": [{"sub":0,"id":ticket,"count":1}],
                    "done": 0,
                }));
                index
            }
        };
        if let Some(items) = rewards
            .get_mut(ticket_group)
            .and_then(|group| group.get_mut("items"))
            .and_then(Value::as_array_mut)
        {
            let preferred = hooks.special_ticket(&current);
            if let Some(ticket) = preferred.filter(|id| {
                pool.iter().any(|item| item.as_str() == *id)
                    && pool_config.as_ref().and_then(|config| config.weight(PoolKind::RecruitTicket, id)) != Some(0)
                    && !items.iter().any(|item| item["id"].as_str() == Some(*id))
            }) {
                // 未知实际提高倍率，用战斗种子在一半胜场追加指定职业候选。
                let mut rng = SeededRng::new(seed(now, theme, &format!("investigation-ticket|{battle_id}")));
                if rng_chance(&mut rng, 0.5) {
                    let sub = items.len();
                    items.push(json!({"sub":sub,"id":ticket,"count":1}));
                }
            }
            let mut displayed = std::collections::BTreeSet::new();
            items.retain_mut(|item| {
                let Some(ticket_id) = item.field_str("id") else { return true; };
                let id = recruit_ticket_variant(pkg, &current, theme, ticket_id, "battle");
                if !displayed.insert(id.clone()) { return false; }
                item["id"] = json!(id);
                true
            });
            for (sub, item) in items.iter_mut().enumerate() {
                item["sub"] = json!(sub);
            }
        }
        let mut extra_options = 0usize;
        let mut extra_tickets = 0usize;
        for (slot, buffs) in active_relic_buffs(pkg, &current, theme) {
            for (index, buff) in buffs.iter().enumerate() {
                match buff.key.as_str() {
                    "battle_extra_recruit_ticket" => {
                        extra_options = extra_options.saturating_add(
                            buff.num("count")
                                .filter(|count| count.is_finite() && *count > 0.0)
                                .map(|count| count as usize)
                                .unwrap_or(0)
                                .min(8),
                        );
                    }
                    "battle_extra_recruit" => {
                        let probability = buff.num("up").unwrap_or(0.0).clamp(0.0, 1.0);
                        let mut buff_rng = SeededRng::new(seed(
                            now,
                            theme,
                            &format!("battle-extra-recruit|{battle_id}|{slot}|{index}"),
                        ));
                        if rng_chance(&mut buff_rng, probability) {
                            extra_tickets = extra_tickets.saturating_add(1);
                        }
                    }
                    _ => {}
                }
            }
        }
        if extra_options > 0 {
            let Some(items) = rewards
                .get_mut(ticket_group)
                .and_then(|group| group.get_mut("items"))
                .and_then(Value::as_array_mut)
            else {
                return Ok(());
            };
            let rng_seed = seed(now, theme, &format!("battle-recruit|{battle_id}|extra-options"));
            let existed: std::collections::BTreeSet<_> = items.iter().filter_map(|item| item.field_str("id")).collect();
            let mut by_id = std::collections::BTreeMap::<String, usize>::new();
            let mut candidates = Vec::<(String, usize)>::new();
            let mut weighted = false;
            for raw in &pool {
                let id = recruit_ticket_variant(pkg, &current, theme, raw, "battle");
                if existed.contains(id.as_str()) { continue; }
                let hint = pool_config.as_ref().and_then(|config| config.weight(PoolKind::RecruitTicket, raw));
                weighted |= hint.is_some();
                let weight = usize::from(hint.unwrap_or(1));
                if weight == 0 { continue; }
                if let Some(&index) = by_id.get(&id) {
                    weighted = true;
                    candidates[index].1 = candidates[index].1.saturating_add(weight);
                } else {
                    by_id.insert(id.clone(), candidates.len());
                    candidates.push((id, weight));
                }
            }
            let additions = if !weighted {
                let ids: Vec<_> = candidates.into_iter().map(|(id, _)| id).collect();
                pick_pool_n(rng_seed, &ids, extra_options, None, PoolKind::RecruitTicket)
            } else {
                let mut rng = SeededRng::new(rng_seed);
                let mut remaining: Vec<_> = (0..candidates.len()).collect();
                let mut picked = Vec::new();
                for _ in 0..extra_options.min(remaining.len()) {
                    let total = remaining.iter().map(|&index| candidates[index].1).sum();
                    let mut draw = rng_below(&mut rng, total);
                    let position = remaining.iter().position(|&index| {
                        let weight = candidates[index].1;
                        if draw < weight { true } else { draw -= weight; false }
                    }).expect("positive recruit option weights");
                    picked.push(remaining.remove(position));
                }
                picked.sort_unstable();
                picked.into_iter().map(|index| candidates[index].0.clone()).collect()
            };
            for id in additions {
                let sub = items.len();
                items.push(json!({"sub":sub,"id":id,"count":1}));
            }
        }
        for extra in 0..extra_tickets {
            let Some(ticket) = pick_pool_n(
                seed(
                    now,
                    theme,
                    &format!("battle-extra-ticket|{battle_id}|{extra}"),
                ),
                &pool,
                1,
                pool_config.as_ref(),
                PoolKind::RecruitTicket,
            )
            .pop() else {
                break;
            };
            let ticket = recruit_ticket_variant(pkg, &current, theme, &ticket, "battle");
            let index = rewards.len();
            rewards.push(json!({
                "index": index,
                "items": [{"sub":0,"id":ticket,"count":1}],
                "done": 0,
            }));
        }
        Ok(())
    }

    /// An authored independent ticket drop (not an extra option on the normal
    /// ticket group). Its own source is part of the seed and cannot reapply radio.
    pub(in crate::rlv2) fn append_independent_recruit_ticket_drop(
        state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
        theme: &str, now: i64, battle_id: &str, source: &str, rewards: &mut Vec<Value>,
    ) -> RuleResult {
        let hooks = BattleRules::for_theme(theme).claim;
        if !hooks.awards_recruit_tickets() { return Ok(()); }
        let mut pool = crate::rlv2::recruit::battle_recruit_ticket_pool(detail, theme);
        hooks.filter_tickets(state, &mut pool)?;
        let config = active_pool_config(state, theme)?;
        if let Some(ticket) = pick_pool_n(seed(now, theme, &format!("battle-recruit|{battle_id}|{source}")),
            &pool, 1, config.as_ref(), PoolKind::RecruitTicket).pop()
        {
            let id = recruit_ticket_variant(pkg, current, theme, &ticket, "battle");
            rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"sub":0,"count":1}]}));
        }
        Ok(())
    }

    pub(in crate::rlv2) use crate::rlv2::economy::RunRewards;

    pub fn choose_battle_reward(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        index: i64,
        sub: i64,
    ) -> RuleResult<(bool, Vec<Value>)> {
        RunTxn::decide(state, |candidate| {
            let (changed, pushes) = choose_battle_reward_inner(candidate, pkg, now, index, sub)?;
            Ok(if changed { Decision::Commit((true, pushes)) } else { Decision::Unchanged((false, pushes)) })
        })
    }

    fn choose_battle_reward_inner(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
        index: i64,
        sub: i64,
    ) -> RuleResult<(bool, Vec<Value>)> {
        let theme = common::require_theme(state)?;
        let pool_config = active_pool_config(state, &theme)?;
        let detail = common::theme_detail(pkg, &theme)?;
        let mut current = common::require_current(state)?;
        let mut player = common::player_from_current(&current)?;
        common::ensure_active(&player)?;
        let mut pending = PendingQueue::from_player(&player);
        let Some((pos, reward)) = pending.find_kind("BATTLE_REWARD") else {
            return Ok((false, Vec::new()));
        };
        RuleError::reject_if(pos != 0, "请先处理前序事件")?;
        let Some(rewards) = reward
            .get("content")
            .and_then(|c| c.get("battleReward"))
            .and_then(|b| b.get("rewards"))
            .and_then(Value::as_array)
        else {
            return Ok((false, Vec::new()));
        };
        let Some(group_pos) = rewards
            .iter()
            .position(|group| group.field_i64("index") == Some(index))
        else {
            return Ok((false, Vec::new()));
        };
        let group = &rewards[group_pos];
        if group.field_i64("done").unwrap_or(0) != 0 {
            return Ok((false, Vec::new()));
        }
        let items = some_or!(group.field_array("items"), return Ok((false, Vec::new())));
        let Some(mut item) = items
            .iter()
            .find(|item| item.field_i64("sub") == Some(sub))
            .cloned()
        else {
            return Ok((false, Vec::new()));
        };
        let hooks = BattleRules::for_theme(&theme).claim;
        let pushes = {
            let mut phase = ClaimPhase {
                state, pkg, player: &mut player, current: &mut current, theme: &theme, detail: &detail,
                pool: pool_config.as_ref(), index, sub,
            };
            let plan = hooks.preflight(&mut phase, &mut item)?;
            if let Some(group) = pending.events_mut()[pos]
                .get_mut("content")
                .and_then(|c| c.get_mut("battleReward"))
                .and_then(|b| b.get_mut("rewards"))
                .and_then(Value::as_array_mut)
                .and_then(|rewards| rewards.get_mut(group_pos))
            {
                group["done"] = json!(1);
            }
            pending.install(phase.player);
            let pushes = if plan.action == ClaimAction::Grant {
                use crate::rlv2::economy::{ResourceQuote, TradePlan};
                let rewards = RunRewards::new(pkg, &theme, &detail, now).from_posted_battle();
                TradePlan::new(ResourceQuote::default(), vec![item.clone()])
                    .commit(&rewards, phase.state, phase.player, phase.current)?
            } else {
                Vec::new()
            };
            hooks.granted(&mut phase, &item, plan)?;
            pushes
        };
        current["player"] = player;
        // 选到抗干扰指数等奖励后按当前 cursor 重算可见列（官方 1681 vision2→3 扩列）。
        refresh_cursor_fog(state, pkg, &mut current)?;
        hooks.before_map_update(state, &current)?;
        state.set_value(&["rlv2", "current"], current)?;
        common::refresh_missions(state, pkg)?;
        Ok((true, pushes))
    }

    /// 官服抓包中，层末领奖后可能直接进入 DICE 或 PREDICT。
    pub fn finish_battle_reward(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        common::resolve_event(state, pkg, now, |state| finish_battle_reward_inner(state, pkg, now))
    }

    fn finish_battle_reward_inner(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let mut current = common::require_current(state)?;
        let theme = common::require_theme(state)?;
        let detail = common::theme_detail(pkg, &theme)?;
        let mut player = common::player_from_current(&current)?;
        common::ensure_active(&player)?;
        let mut pending = PendingQueue::from_player(&player);
        let (pos, reward) = pending.find_kind("BATTLE_REWARD").or_bad_request("当前没有待领取的战斗奖励")?;
        RuleError::reject_if(pos != 0, "当前还有未完成的奖励事件")?;
        let event_index = reward.field_str("index").unwrap_or_default().to_string();
        pending.events_mut().remove(pos);
        let hooks = BattleRules::for_theme(&theme).claim;
        hooks.close_markers(state)?;
        let still_pending = !pending.is_empty();
        pending.install(&mut player);
        player["state"] = json!(if still_pending {
            "PENDING"
        } else {
            "WAIT_MOVE"
        });

        let module_before = current.get("module").cloned();
        let inventory_before = current.get("inventory").cloned();
        let troop_before = current.get("troop").cloned();
        let mut map_changed = false;
        let mut pushes = Vec::new();
        if !still_pending {
            map_changed = advance_after_node_leave(
                state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
            )?.apply_transition(&mut player, &mut pushes);
        }

        map_changed |= hooks.post_transition(state, pkg, now, &mut current, &mut player, &mut pushes)?;
        current["player"] = player.clone();
        state.save_part("player", player)?;
        if map_changed {
            hooks.before_map_update(state, &current)?;
            state.save_part("map", &current["map"])?;
            if hooks.persists_module_with_map() {
                state.save_part("module", &current["module"])?;
            }
        }
        let parts = hooks.persist_changed_parts();
        for (section, before) in [("module", module_before), ("inventory", inventory_before), ("troop", troop_before)] {
            if parts.contains(&section) && current.get(section) != before.as_ref() {
                state.save_part(section, &current[section])?;
            }
        }
        // 官方 1687/1701：清事件后按 visited ∪ [cursor_x, cursor_x+vision-1] 重算迷雾，
        // 可见的战斗节点补齐预分配关卡（第二场战斗可直接开）。
        if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
            refresh_cursor_fog(state, pkg, &mut refreshed)?;
            if map_changed || refreshed.get("map") != current.get("map") {
                state.save_part("map", &refreshed["map"])?;
            }
        }
        Ok(pushes)
    }
}

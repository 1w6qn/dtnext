use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::economy::{ResourceQuote, SpendKind, TradePlan};
use super::runtime::{pending::PendingQueue};
use super::*;
use super::runtime::profile::{choice as selection, Topic};

pub fn dice_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<Vec<Value>> {
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| apply_dice_choice(candidate, pkg, now, choice))
}

fn merchant_refresh_target(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    pending: &PendingQueue,
    dice_index: &str,
    dice: &Value,
) -> Option<(String, i64, i64)> {
    if theme != Topic::Rogue2.id()
        || dice["_isSancheck"].as_bool() != Some(false)
        || dice["rerollCount"].as_i64() != Some(0)
        || dice_index.strip_prefix("e_").and_then(|seq| seq.parse::<i64>().ok()).is_none()
    {
        return None;
    }
    let marker = crate::ext::ext_get(state, &["rlv2", "shopRefresh"])?;
    let target = marker.field_str("event")?;
    let shop_seq = target.strip_prefix("e_")?.parse::<i64>().ok()?;
    let is_shop = |event: &Value| {
        event.field_str("index") == Some(target)
            && matches!(event.field_str("type"), Some("SHOP" | "BATTLE_SHOP"))
            && shop_content(event).is_some_and(|shop| shop.is_object())
    };
    // New marks name the exact paid dice. Legacy marks stored only the
    // shop: its paid dice was prepended directly before that very event.
    let paired = match marker.field_str("diceEvent") {
        Some(id) => id == dice_index && pending.as_slice().iter().skip(1).any(is_shop),
        None => pending.as_slice().get(1).is_some_and(is_shop),
    };
    (paired && super::shop::saved_merchant_result(pkg, &dice["result"]))
        .then(|| (target.to_owned(), shop_seq, marker["generation"].as_i64().unwrap_or(1)))
}

fn apply_dice_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<Vec<Value>> {
    let theme = common::require_theme(state)?;
    let hooks = selection::for_theme(&theme).dice;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let mut pending = PendingQueue::from_player(&player);
    // 客户端只会在 pending[0] 是 DICE 时发请求（RoguelikeDicePage._EventOnComplete）。
    let mut event = pending.find_kind(EventKind::Dice).filter(|(position, _)| *position == 0)
        .map(|(_, event)| event.clone()).or_bad_request("当前没有待处理的骰子事件")?;
    let event_index = event.field_str("index")
        .unwrap_or_default()
        .to_string();
    let mut dice = event
        .get("content")
        .and_then(|content| content.get("dice"))
        .cloned().or_bad_request("骰子事件内容缺失")?;
    let old_result = dice.get("result").cloned().or_bad_request("骰子结果缺失")?;
    match choice {
        "LEAVE" => {
            let refresh_target = merchant_refresh_target(state, pkg, &theme, &pending, &event_index, &dice);
            let module_before = current.get("module").cloned();
            let troop_before = hooks.track_archive().then(|| current["troop"].clone());
            let mission_before = hooks.before_leave(state, pkg, &current, &mut player, &dice, &old_result)?;
            let inventory_before = current.get("inventory").cloned();
            let buff_before = current.get("buff").cloned();
            let mut troop_changed = false;
            let mut new_virtues = Vec::new();
            if let Some(mutation) = old_result.get("mutation") {
                troop_changed = apply_dice_mutation(state, &mut current, mutation)?;
            }
            if let Some(virtues) = old_result.field_array("virtue") {
                let mut buff = current
                    .get("buff")
                    .cloned()
                    .unwrap_or_else(|| json!({ "tmpHP": 0, "capsule": null, "squadBuff": [] }));
                let mut squad = buff.field_array("squadBuff")
                    .cloned()
                    .unwrap_or_default();
                for virtue in virtues.iter().filter_map(Value::as_str) {
                    if !squad.iter().any(|entry| entry.as_str() == Some(virtue)) {
                        squad.push(json!(virtue));
                        new_virtues.push(virtue.to_owned());
                    }
                }
                buff["squadBuff"] = Value::Array(squad);
                current["buff"] = buff;
            }
            let rewards = old_result.field_array("reward").cloned().unwrap_or_default();
            let mut pushes = TradePlan::new(ResourceQuote::default(), rewards).commit(
                &RunRewards::new(pkg, &theme, &detail, now), state, &mut player, &mut current,
            )?;
            if hooks.track_archive() && !new_virtues.is_empty() {
                pushes.extend(super::rogue_2_modes::apply_virtue_effects(
                    state, pkg, &detail, &mut current, &mut player, now, &event_index, &new_virtues, pool_config.as_ref(),
                )?);
            }
            hooks.after_grants(state, &mut player, &current, mission_before)?;
            // 发奖可能前插 RECRUIT pending，必须在发奖后重新读 pending，再按事件 index 移除 DICE。
            let mut pending = PendingQueue::from_player(&player);
            let _ = pending.consume_kind(&event_index, EventKind::Dice);
            hooks.continue_leave(state, &detail, pending.events_mut(), &event_index, &old_result)?;
            if let Some((refresh_target, shop_event_index, generation)) = refresh_target {
                // A paid roll from an old save can be dismissed even when the
                // selected package has no authorized replacement stock.
                if pkg.allows_custom_rlv2_rules() {
                    let result = super::shop::merchant_roll(pkg, old_result["diceRoll"].i64_or_zero())?;
                    if let Some(mut rebuilt) = rebuild_shop_for_event(
                        state,
                        pkg,
                        now,
                        &theme,
                        &detail,
                        &current,
                        shop_event_index,
                        super::shop::ShopRound::Dice(result, generation),
                        pool_config.as_ref(),
                    )? {
                        let extra=super::shop::visit_draw(state,&current,&theme,shop_event_index,generation,"dice-extra-offer")?;
                        let changed=super::shop::visit_draw(state,&current,&theme,shop_event_index,generation,"dice-slots")?;
                        super::shop::offer_rogue_2_refresh_relic(
                            pkg, &detail, &current, &mut rebuilt, result, extra, pool_config.as_ref(),
                        );
                        if let Some((parent, shop)) = pending.as_slice().iter()
                            .find(|e| e.field_str("index") == Some(refresh_target.as_str()))
                            .and_then(|e| Some((super::runtime::pending::EventId::read(e).ok()?,shop_content(e)?))) {
                            super::shop::apply_rogue_2_roll(
                                state, pkg, &current, &shop, &mut rebuilt, result, changed,
                            );
                            rebuilt["bank"] = shop["bank"].clone();
                            super::shop::save_visit_shelf(&mut pending, &parent, rebuilt)?;
                        }
                    }
                }
                crate::ext::ext_remove(state, &["rlv2", "shopRefresh"])?;
            }
            if pending.is_empty() {
                troop_changed |= hooks.on_empty_queue(state, pkg, &mut current, &player, &dice);
            }
            pending.project_ready(&mut player);
            current["player"] = player;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            state.save_part(RunSection::Player, player)?;
            if troop_changed || troop_before.as_ref().is_some_and(|before| current["troop"] != *before) {
                state.save_present(&current, &[RunSection::Troop])?;
            }
            state.save_changed(&current, RunSection::Inventory, &inventory_before)?;
            state.save_changed(&current, RunSection::Module, &module_before)?;
            state.save_changed(&current, RunSection::Buff, &buff_before)?;
            super::endbook::note_current_scene(state, pkg, now)?;
            Ok(pushes)
        }
        "REROLL" => {
            let reroll_count = dice.field_i64("rerollCount").unwrap_or(0);
            RuleError::reject_if(
                projected_reroll_count(pkg, &theme, &old_result, reroll_count, false) <= 0,
                "当前骰子没有可重投次数",
            )?;
            let quote = ResourceQuote::single(SpendKind::Reroll, 1)?;
            let wish = hooks.read_wish(state, &event_index);
            RuleError::reject_if(!quote.can_pay_parts(&player, &current), "骰子数量不足，无法重投")?;
            let mut history = dice.field_array("_history")
                .cloned()
                .unwrap_or_default();
            history.push(old_result.clone());
            let history_len = history.len() as i64;
            let draw = crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Dice, &["reroll", old_result["diceRuleGroupId"].str_or_empty()])?;
            let mut new_result = dice_reroll_result(
                pkg,
                &theme,
                draw,
                history_len,
                &current,
                &detail,
                &old_result,
                pool_config.as_ref(),
            );
            if let Some(chosen) = wish.as_ref().and_then(Value::as_array) {
                let roll = new_result["diceRoll"].i64_or_zero();
                new_result["reward"] = json!(rolls::wish_rewards(state, pkg, &detail, &current, chosen, roll, now, &event_index));
            }
            let left = projected_reroll_count(pkg, &theme, &new_result, reroll_count - 1, false);
            dice["result"] = new_result;
            dice["_history"] = Value::Array(history);
            dice["rerollCount"] = json!(left);
            let replaced = if let Ok(id) = super::runtime::pending::EventId::read(&event) {
                pending.update(&id, |content| content["dice"] = dice)
            } else {
                event["content"]["dice"] = dice;
                pending.replace_at(0, event)
            };
            debug_assert!(replaced);
            if wish.is_none() {
                player["diceRerollUsed"] = json!(true);
            }
            let mission_before = hooks.before_reroll(pkg, &current, &mut player);
            let before = current["module"]["dice"]["count"].i64_or_zero();
            quote.pay_parts(&mut player, &mut current)?;
            if hooks.track_archive() {
                let paid = before.saturating_sub(current["module"]["dice"]["count"].i64_or_zero());
                super::monthly::note_item_use(state, pkg, &current["game"], "DICE_POINT", paid)?;
            }
            player["state"] = json!("PENDING");
            pending.install(&mut player);
            hooks.after_reroll(pkg, &mut current, &mut player, mission_before);
            current["player"] = player;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            let module = current.get("module").cloned().unwrap_or_else(|| json!({}));
            state.save_part(RunSection::Player, player)?;
            state.save_part(RunSection::Module, module)?;
            Ok(Vec::new())
        }
        other => Err(RuleError::bad_request(format!(
            "未知的骰子选项：{other}（仅 LEAVE/REROLL）"
        ))),
    }
}

fn apply_dice_mutation(
    state: &mut PlayerState,
    current: &mut Value,
    mutation: &Value,
) -> RuleResult<bool> {
    let mutation_id = mutation.field_str("id")
        .unwrap_or_default();
    let chars = mutation.field_array("chars")
        .cloned()
        .unwrap_or_default();
    if mutation_id.is_empty() || chars.is_empty() {
        return Ok(false);
    }
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = some_or!(troop.field_object("chars").cloned(), return Ok(false));
    let mut gained = Vec::new();
    for char_key in chars.iter().filter_map(Value::as_str) {
        let character = some_or!(troop_chars.get_mut(char_key).and_then(Value::as_object_mut), continue);
        let buff = character.entry("charBuff").or_insert_with(|| json!([]));
        if !buff.is_array() {
            *buff = json!([]);
        }
        let buff_list = some_or!(buff.as_array_mut(), continue);
        if !buff_list.is_empty() {
            continue;
        }
        buff_list.push(json!(mutation_id));
        gained.push(json!(char_key));
    }
    let changed = !gained.is_empty();
    if changed {
        rolls::persist_mutation(state, mutation_id, gained)?;
        troop["chars"] = Value::Object(troop_chars);
        current["troop"] = troop;
    }
    Ok(changed)
}

pub(super) fn dice_face_count(pkg: &Package, theme: &str, dice_id: &str) -> i64 {
    if dice_id.is_empty() {
        return 6;
    }
    if let Some(module) = pkg.rogue_module(theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("Dice") {
                for row in rows.records() {
                    if row.str("Key") != Some(dice_id) {
                        continue;
                    }
                    if let Some(face) = row
                        .table("Value")
                        .and_then(|value| value.i64("DiceFaceCount"))
                    {
                        if face > 0 {
                            return face;
                        }
                    }
                    break;
                }
            }
        }
    }
    6
}

const DICE_SHOW_MUTATION: i64 = 1;
const DICE_SHOW_VIRTUE: i64 = 2;
const DICE_CLASS_VERYBAD: i64 = 0;
/// 灯火档：SanRanges 里最小 SanMax >= 当前 san（抓包 san=100→g1、65→g2、0→g4）。
pub(super) fn sancheck_group(pkg: &Package, theme: &str, san: i64) -> Option<String> {
    let module = pkg.rogue_module(theme)?;
    let ranges = module.table("SanCheck")?.list("SanRanges")?;
    let mut best: Option<(i64, String)> = None;
    for row in ranges.records() {
        let group = some_or!(row.str("DiceGroupId"), continue);
        // 内容包把 SanMax=0 这一档编码成 null（enum 默认值不落盘），按 0 处理。
        let max_san = row.i64_or_zero("SanMax");
        if max_san < san {
            continue;
        }
        if best.as_ref().map(|(max, _)| max_san < *max).unwrap_or(true) {
            best = Some((max_san, group.to_string()));
        }
    }
    best.map(|(_, group)| group)
}

/// 倾听呼唤使用可在所有灯火档掷出启示的专属骰组。
pub(super) fn challenge_group(current: &Value, group: &str) -> Option<String> {
    if !rolls::enhanced_dice(current) {
        return None;
    }
    let num = group
        .strip_prefix("rogue_2_dicegroup_")?
        .parse::<i64>()
        .ok()?;
    if (1..=4).contains(&num) {
        Some(format!("rogue_2_dicegroup_{}", num + 18))
    } else {
        None
    }
}

pub(super) fn group_for_choice(pkg: &Package, theme: &str, choice: &str) -> Option<String> {
    let module = pkg.rogue_module(theme)?;
    let choices = module.table("Dice")?.list("DiceChoices")?;
    for row in choices.records() {
        if row.str("Key") == Some(choice) {
            return row.str("Value").map(str::to_string);
        }
    }
    None
}

pub(super) fn free_reroll_available(pkg: &Package, unlocked: Option<&Value>, player: &Value) -> bool {
    if native_growth::amount(pkg, "rogue_2", unlocked, Growth::SanReroll, None) == 0 {
        return false;
    }
    !player.field_bool("diceRerollUsed")
        .unwrap_or(false)
}

fn current_dice_id(current: &Value) -> String {
    current
        .get("module")
        .and_then(|module| module.get("dice"))
        .and_then(|dice| dice.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 排异候选干员：troop.chars 中 charBuff 为空的 instId（每人最多一种、永久）。
fn mutation_candidates(current: &Value) -> Vec<String> {
    let Some(chars) = current
        .get("troop")
        .and_then(|troop| troop.get("chars"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (inst_id, character) in chars {
        let busy = character.field_array("charBuff").is_some_and(|buffs| !buffs.is_empty());
        if !busy {
            out.push(inst_id.clone());
        }
    }
    out
}

fn virtue_pool(detail: &Record<'_>, theme: &str, current: &Value) -> Vec<String> {
    let rows = some_or!(detail.list("SquadBuffData"), return Vec::new());
    let prefix = format!("{theme}_virtue_");
    let enhanced = rolls::enhanced_dice(current);
    let mut out = Vec::new();
    for row in rows.records() {
        if let Some(key) = row.str("Key") {
            if key.strip_prefix(&prefix).and_then(|n| n.parse::<u8>().ok())
                .is_some_and(|n| if enhanced { (8..=14).contains(&n) } else { (1..=7).contains(&n) }) {
                out.push(key.to_string());
            }
        }
    }
    out
}

pub(super) fn grant_immediate_mutation(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    _now: i64,
    source: &str,
) -> RuleResult {
    let chars = pick_n(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Mechanism, &["immediate-mutation/member", source])?, &mutation_candidates(current), 1);
    let ids = pick_n(crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Mechanism, &["immediate-mutation/kind", source])?, &super::difficulty_effects::mutations(pkg,current,detail), 1);
    if let Some(id) = ids.first() {
        apply_dice_mutation(state, current, &json!({"id": id, "chars": chars}))?;
    }
    Ok(())
}

pub(super) fn grant_immediate_virtues(
    detail: &Record<'_>, current: &mut Value, draw: i64, source: &str, count: usize,
) {
    let theme = Topic::Rogue2.id();
    let mut pool = virtue_pool(detail, theme, current);
    let squad = &mut current["buff"]["squadBuff"];
    if !squad.is_array() {
        *squad = json!([]);
    }
    if let Some(owned) = squad.as_array_mut() {
        pool.retain(|id| !owned.iter().any(|entry| entry.as_str() == Some(id.as_str())));
        owned.extend(pick_n(seed(draw, theme, source), &pool, count).into_iter().map(Value::String));
    }
}
fn dice_event_rule<'p>(dice: &Record<'p>, id: &str) -> Option<Record<'p>> {
    dice.list("DiceEvents")?.records()
        .filter_map(|row| row.table("Value"))
        .find(|rule| rule.str("DiceEventId") == Some(id))
}

fn dice_point_rule<'p>(dice: &Record<'p>, group: &str, roll: i64) -> Option<Record<'p>> {
    // Keep package order on equal bounds, including the high-point fallback.
    let mut best: Option<(i64, Record<'p>)> = None;
    let mut fallback: Option<(i64, Record<'p>)> = None;
    for rule in dice.list("DiceEvents")?.records().filter_map(|row| row.table("Value")) {
        if rule.str("DiceGroupId") != Some(group) || rule.str("DiceEventId").is_none() {
            continue;
        }
        let max = rule.i64_or_zero("DicePointMax");
        if max >= roll && best.as_ref().is_none_or(|(previous, _)| max < *previous) {
            best = Some((max, rule.clone()));
        }
        if fallback.as_ref().is_none_or(|(previous, _)| max > *previous) {
            fallback = Some((max, rule));
        }
    }
    best.or(fallback).map(|(_, rule)| rule)
}

fn native_reroll_permission(dice: &Record<'_>, result: &Value) -> Option<bool> {
    let rule = if let Some(id) = result.field_str("diceEventId").filter(|id| !id.is_empty()) {
        dice_event_rule(dice, id)
    } else {
        // Older saves may only carry the group and the already rolled point.
        // This is the same lookup used by projection, not another roll.
        let group = result.field_str("diceRuleGroupId").filter(|id| !id.is_empty())?;
        let roll = result.field_i64("diceRoll").filter(|&point| point > 0)?;
        dice_point_rule(dice, group, roll)
    }?;
    // CanReroll is a native bool; a known row that omits it has the default false.
    Some(rule.bool("CanReroll").unwrap_or(false))
}

/// An outcome may veto offered attempts, but cannot grant them. Wish and
/// growth decide the budget. A legacy outcome with no native row keeps its
/// persisted budget, and new legacy sanity projections retain their old gate.
pub(super) fn projected_reroll_count(
    pkg: &Package, theme: &str, result: &Value, offered: i64, new_sancheck: bool,
) -> i64 {
    if offered <= 0 {
        return 0;
    }
    if theme != Topic::Rogue2.id() {
        return offered;
    }
    let dice = pkg.rogue_module(theme).and_then(|module| module.table("Dice"));
    match dice.as_ref().and_then(|table| native_reroll_permission(table, result)) {
        Some(true) => offered,
        Some(false) => 0,
        None if new_sancheck => {
            let good = result.field_str("diceRuleGroupId")
                .and_then(|group| dice.as_ref()?.dict_record("DiceRuleGroups", group))
                .and_then(|row| row.i64("MinGoodNum"))
                .unwrap_or(6);
            if result["diceRoll"].i64_or_zero() < good { offered } else { 0 }
        }
        None => offered,
    }
}

/// 19 份抓包均命中首个覆盖骰点的 DicePointMax 档位。同一事件的排异共用一个 ID。
pub(super) fn roll_dice_result(
    pkg: &Package,
    theme: &str,
    now: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    seed_key: &str,
    pool_config: Option<&RunPoolConfig>,
) -> (i64, Map<String, Value>) {
    let face = dice_face_count(pkg, theme, &current_dice_id(current));
    let mut rng = SeededRng::new(seed(now, theme, seed_key));
    let roll = 1 + rng_below(&mut rng, face.max(1) as usize) as i64;
    let selected = pkg.rogue_module(theme).and_then(|module| module.table("Dice"))
        .and_then(|dice| dice_point_rule(&dice, group, roll));
    let mut result = Map::new();
    result.insert("diceRoll".into(), json!(roll));
    if let Some(rule) = selected {
        // A native enum at 0 (VERYBAD) is omitted by the pack serializer.
        let class = rule.i64_or_zero("DiceResultClass");
        let show = rule.i64_or_zero("ShowType");
        result.insert("diceEventId".into(), json!(rule.str("DiceEventId").unwrap_or_default()));
        result.insert("diceRuleGroupId".into(), json!(group));
        if show == DICE_SHOW_MUTATION {
            let count = if class == DICE_CLASS_VERYBAD { 2 } else { 1 };
            let candidates = mutation_candidates(current);
            let chars = pick_n(
                seed(now, theme, &format!("dice-mutation|{seed_key}")),
                &candidates,
                count,
            );
            let pool = super::difficulty_effects::mutations(pkg,current,detail);
            let started = current["game"]["start"].as_i64().unwrap_or(now);
            let mutation = pick_pool_n(
                seed(started, theme, "run-mutation"),
                &pool,
                1,
                pool_config,
                PoolKind::DiceMutation,
            );
            if let (Some(mutation_id), false) = (mutation.first(), chars.is_empty()) {
                result.insert(
                    "mutation".into(),
                    json!({ "id": mutation_id, "chars": chars }),
                );
            }
        } else if show == DICE_SHOW_VIRTUE {
            let pool = virtue_pool(detail, theme, current);
            let virtue = pick_pool_n(
                seed(now, theme, &format!("dice-virtue|{seed_key}")),
                &pool,
                1,
                pool_config,
                PoolKind::DiceVirtue,
            );
            if let Some(virtue_id) = virtue.first() {
                result.insert("virtue".into(), json!([virtue_id]));
            }
        }
    } else {
        result.insert("diceEventId".into(), json!(""));
        result.insert("diceRuleGroupId".into(), json!(group));
    }
    (roll, result)
}

/// REROLL 的新 result：同规则组重投；旧 result 的 reward 原样保留（WISH 透传奖励）。
fn dice_reroll_result(
    pkg: &Package,
    theme: &str,
    draw: u64,
    history_len: i64,
    current: &Value,
    detail: &Record<'_>,
    old_result: &Value,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let old_event = old_result.field_str("diceEventId")
        .unwrap_or_default()
        .to_string();
    let mut group = old_result.field_str("diceRuleGroupId")
        .unwrap_or_default()
        .to_string();
    if group.is_empty() {
        group = pkg.rogue_module(theme).and_then(|module| module.table("Dice"))
            .and_then(|dice| dice_event_rule(&dice, &old_event))
            .and_then(|rule| rule.str("DiceGroupId")).unwrap_or_default().to_owned();
    }
    if group.is_empty() {
        return old_result.clone();
    }
    let seed_key = format!("dice-reroll|{history_len}|{group}");
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        draw as i64,
        current,
        detail,
        &group,
        &seed_key,
        pool_config,
    );
    if let Some(reward) = old_result.get("reward") {
        result.insert("reward".into(), reward.clone());
    }
    Value::Object(result)
}

pub(in crate::rlv2) mod rolls {
    use crate::rlv2 as engine;
    use dtnext_rules_core::prelude::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in crate::rlv2) enum DiceHooks {
        Plain,
        Archive,
    }

    impl DiceHooks {
        pub(in crate::rlv2) fn track_archive(self) -> bool { self == Self::Archive }

        pub(in crate::rlv2) fn before_leave(
            self, state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, dice: &Value, result: &Value,
        ) -> RuleResult<Option<i64>> {
            if !self.track_archive() {
                return Ok(None);
            }
            engine::rogue_2_progress::note_roll(state, result)?;
            if dice["_isSancheck"].as_bool() != Some(true) {
                let highest = dice["_history"].array_items().chain(std::iter::once(result))
                    .filter_map(|entry| entry["diceRoll"].as_i64()).max().unwrap_or(0);
                engine::rogue_2_commission::rolled(pkg, player, highest);
            }
            Ok(engine::rogue_2_commission::resource(player, current))
        }

        pub(in crate::rlv2) fn after_grants(
            self, state: &mut PlayerState, player: &mut Value, current: &Value, before: Option<i64>,
        ) -> RuleResult {
            if self.track_archive() {
                engine::rogue_2_commission::resources(player, current, before);
                engine::rogue_2_progress::note_symbols(state, current)?;
            }
            Ok(())
        }

        pub(in crate::rlv2) fn continue_leave(
            self, state: &mut PlayerState, detail: &Record<'_>, pending: &mut [Value], index: &str, result: &Value,
        ) -> RuleResult {
            if self.track_archive() {
                engine::rogue_2_combat::finish_treasure_roll(state, detail, index, result, pending)?;
                engine::rogue_2_events::confirm_royal_roll(state, index)?;
                engine::rogue_2_events::confirm_story_dice(state, index, result)?;
                crate::ext::ext_remove(state, &["rlv2", "run", "wish", index])?;
            }
            Ok(())
        }

        pub(in crate::rlv2) fn on_empty_queue(
            self, state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, dice: &Value,
        ) -> bool {
            self.track_archive() && dice["_isSancheck"] == true
                && engine::rogue_2_events::prepare_return(state, pkg, current, player)
        }

        pub(in crate::rlv2) fn read_wish(self, state: &mut PlayerState, event: &str) -> Option<Value> {
            self.track_archive().then(|| crate::ext::ext_get(state, &["rlv2", "run", "wish", event])).flatten()
        }

        pub(in crate::rlv2) fn before_reroll(self, pkg: &Package, current: &Value, player: &mut Value) -> Option<i64> {
            // Preserve progress-before-debit. The older topic-specific recorder
            // itself validates that the participant is on a compatible mission.
            let before = engine::rogue_2_commission::resource(player, current);
            engine::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", 1);
            before
        }

        pub(in crate::rlv2) fn after_reroll(
            self, pkg: &Package, current: &mut Value, player: &mut Value, before: Option<i64>,
        ) {
            if self.track_archive() {
                engine::rogue_2_combat::on_spend_dice(pkg, current, 1);
                engine::rogue_2_commission::resources(player, current, before);
            }
        }

        pub(in crate::rlv2) fn spend_from_choice(self, pkg: &Package, current: &mut Value, player: &mut Value, amount: i64) {
            if self.track_archive() {
                engine::rogue_2_combat::on_spend_dice(pkg, current, amount);
            }
            engine::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", amount);
        }
    }

    pub(in crate::rlv2) fn persist_mutation(
        state: &mut PlayerState, id: &str, gained: Vec<Value>,
    ) -> RuleResult {
        if id.starts_with("rogue_2_mutation_") {
            engine::rogue_2_progress::note_mutation(state, id, gained)?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn enhanced_dice(current: &Value) -> bool {
        matches!(engine::rogue_2_modes::investigation(current), Some(5..=8))
    }

    pub(in crate::rlv2) use engine::rogue_2_combat::wish_rewards;
    pub(in crate::rlv2) use engine::rogue_2_events::{is_story_dice_choice, royal_choice, royal_roll, story_dice_route};
}

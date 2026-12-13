use super::*;

/// 对待处理的 DICE 事件选择离开或重掷。
///
/// 官方抓包（docs/research/rlv2-dice-choice.md §3-§4）：
/// - LEAVE：把 result.mutation 写进 troop.chars[instId].charBuff、result.reward 逐件发放，
///   按事件 index 移除 DICE；剩余 pending 非空 → PENDING，否则 WAIT_MOVE。
/// - REROLL：仅 rerollCount>0 且 module.dice.count>0；count-1、旧 result 进 _history、
///   同 index 同规则组重投、rerollCount-1、保持 PENDING。
///
/// REROLL 与生成器共用 roll_dice_result（同组重投、按 DicePointMax 档位重选、
/// 重新生成 mutation/virtue，旧 reward 原样保留）；成功重投后写 run 级 diceRerollUsed。
/// LEAVE 同时把 result.virtue 登记进 current.buff.squadBuff（M 子项：启示生效）。
pub fn dice_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: &str,
) -> Result<Vec<Value>, RuleError> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let pending = common::pending_slice(&player);
    // 客户端只会在 pending[0] 是 DICE 时发请求（RoguelikeDicePage._EventOnComplete）。
    let Some(mut event) = pending.first().cloned() else {
        return Err(RuleError::bad_request("当前没有待处理的骰子事件"));
    };
    if event.get("type").and_then(Value::as_str) != Some("DICE") {
        return Err(RuleError::bad_request("当前没有待处理的骰子事件"));
    }
    let event_index = event
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(mut dice) = event
        .get("content")
        .and_then(|content| content.get("dice"))
        .cloned()
    else {
        return Err(RuleError::bad_request("骰子事件内容缺失"));
    };
    let Some(old_result) = dice.get("result").cloned() else {
        return Err(RuleError::bad_request("骰子结果缺失"));
    };
    match choice {
        "LEAVE" => {
            if theme == "rogue_2" {
                super::caerula_progress::note_roll(state, &old_result)?;
            }
            let module_before = current.get("module").cloned();
            let troop_before = (theme == "rogue_2").then(|| current["troop"].clone());
            if theme == "rogue_2" && dice["_isSancheck"].as_bool() != Some(true) {
                let highest = dice["_history"].as_array().into_iter().flatten()
                    .chain(std::iter::once(&old_result)).filter_map(|result| result["diceRoll"].as_i64()).max().unwrap_or(0);
                super::caerula_commission::rolled(&mut player, highest);
            }
            let mission_before = (theme == "rogue_2").then(|| super::caerula_commission::resource(&player, &current)).flatten();
            let inventory_before = current.get("inventory").cloned();
            let buff_before = current.get("buff").cloned();
            let mut troop_changed = false;
            let mut virtue_rewards = Vec::new();
            if let Some(mutation) = old_result.get("mutation") {
                troop_changed = apply_dice_mutation(state, &mut current, mutation)?;
            }
            // 启示（result.virtue 是 string[]）：登记到 current.buff.squadBuff，
            // 客户端战斗内读取；同 id 只登记一次（叠层规则无抓包，WEAK）。
            if let Some(virtues) = old_result.get("virtue").and_then(Value::as_array) {
                let mut buff = current
                    .get("buff")
                    .cloned()
                    .unwrap_or_else(|| json!({ "tmpHP": 0, "capsule": null, "squadBuff": [] }));
                let mut squad = buff
                    .get("squadBuff")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for virtue in virtues.iter().filter_map(Value::as_str) {
                    if !squad.iter().any(|entry| entry.as_str() == Some(virtue)) {
                        squad.push(json!(virtue));
                        if theme == "rogue_2" {
                            virtue_rewards.extend(super::caerula_modes::virtue_relics(
                                state,
                                &detail, &current, virtue, now, &event_index, pool_config.as_ref(),
                            ));
                        }
                    }
                }
                buff["squadBuff"] = Value::Array(squad);
                current["buff"] = buff;
            }
            let rewards = old_result
                .get("reward")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut pushes = Vec::new();
            for reward in rewards.into_iter().chain(virtue_rewards) {
                pushes.extend(grant_reward_item(
                    state,
                    pkg,
                    &theme,
                    &detail,
                    &mut player,
                    &mut current,
                    &reward,
                    now,
                )?);
            }
            if theme == "rogue_2" {
                super::caerula_commission::resources(&mut player, &current, mission_before);
                super::caerula_progress::note_symbols(state, &current)?;
            }
            // 发奖可能前插 RECRUIT pending，必须在发奖后重新读 pending，再按事件 index 移除 DICE。
            let mut pending = common::pending_events(&player);
            if let Some(pos) = pending.iter().position(|event| {
                event.get("index").and_then(Value::as_str) == Some(event_index.as_str())
                    && event.get("type").and_then(Value::as_str) == Some("DICE")
            }) {
                pending.remove(pos);
            }
            if theme == "rogue_2" {
                super::caerula_combat::finish_treasure_roll(state, &event_index, &old_result, &mut pending)?;
                crate::ext::ext_remove(state, &["rlv2", "run", "wish", &event_index])?;
            }
            // r2 灯火检定来源的商店刷新：DICE LEAVE 时才真正换货。
            // dnExt 只保存目标商店事件的 index。
            let refresh_marker = crate::ext::ext_get(state, &["rlv2", "shopRefresh"]);
            let refresh_target = refresh_marker
                .as_ref()
                .and_then(|marker| marker.get("event"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if !refresh_target.is_empty() {
                let shop_event_index = refresh_target
                    .strip_prefix("e_")
                    .and_then(|value| value.parse::<i64>().ok());
                if let Some(shop_event_index) = shop_event_index {
                    if let Some(mut rebuilt) = rebuild_shop_for_event(
                        state,
                        pkg,
                        now,
                        &theme,
                        &detail,
                        &current,
                        shop_event_index,
                        1,
                    ) {
                        if theme == "rogue_2" {
                            super::shop::offer_caerula_refresh_relic(pkg, &detail, &current, &mut rebuilt,
                                old_result["diceRoll"].as_i64().unwrap_or_default(), now, &refresh_target, pool_config.as_ref());
                        }
                        if let Some(shop_event) = pending.iter_mut().find(|event| {
                            event.get("index").and_then(Value::as_str)
                                == Some(refresh_target.as_str())
                        }) {
                            if let Some(shop) = shop_content(shop_event) {
                                if theme == "rogue_2" {
                                    super::shop::apply_caerula_roll(
                                        state, pkg, &current, &shop, &mut rebuilt,
                                        old_result["diceRoll"].as_i64().unwrap_or_default(), now, &refresh_target,
                                    );
                                }
                                rebuilt["bank"] = shop["bank"].clone();
                                replace_shop_content(shop_event, rebuilt);
                            }
                        }
                    }
                    crate::ext::ext_remove(state, &["rlv2", "shopRefresh"])?;
                }
            }
            let next_state = if pending.is_empty() {
                if theme == "rogue_2" && dice["_isSancheck"] == true {
                    troop_changed |= super::caerula_events::prepare_return(state, pkg, &mut current, &player);
                }
                "WAIT_MOVE"
            } else {
                "PENDING"
            };
            player["state"] = json!(next_state);
            player["pending"] = Value::Array(pending);
            current["player"] = player;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            state.set_value(&["rlv2", "current", "player"], player)?;
            if troop_changed || troop_before.as_ref().is_some_and(|before| current["troop"] != *before) {
                if let Some(troop) = current.get("troop").cloned() {
                    state.set_value(&["rlv2", "current", "troop"], troop)?;
                }
            }
            if current.get("inventory") != inventory_before.as_ref() {
                if let Some(inventory) = current.get("inventory").cloned() {
                    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
                }
            }
            // DICE_POINT 奖励改 module.dice.count、CAPSULE 改 buff，均属 current 兄弟节点。
            if current.get("module") != module_before.as_ref() {
                if let Some(module) = current.get("module").cloned() {
                    state.set_value(&["rlv2", "current", "module"], module)?;
                }
            }
            if current.get("buff") != buff_before.as_ref() {
                if let Some(buff) = current.get("buff").cloned() {
                    state.set_value(&["rlv2", "current", "buff"], buff)?;
                }
            }
            Ok(pushes)
        }
        "REROLL" => {
            let reroll_count = dice.get("rerollCount").and_then(Value::as_i64).unwrap_or(0);
            if reroll_count <= 0 {
                return Err(RuleError::bad_request("当前骰子没有可重投次数"));
            }
            let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
            let dice_count = module
                .get("dice")
                .and_then(|dice| dice.get("count"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let wish = (theme == "rogue_2").then(|| {
                crate::ext::ext_get(state, &["rlv2", "run", "wish", &event_index])
            }).flatten();
            if dice_count <= 0 {
                return Err(RuleError::bad_request("骰子数量不足，无法重投"));
            }
            let mut history = dice
                .get("_history")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            history.push(old_result.clone());
            let history_len = history.len() as i64;
            let mut new_result = dice_reroll_result(
                pkg,
                &theme,
                now,
                &event_index,
                history_len,
                &current,
                &detail,
                &old_result,
                pool_config.as_ref(),
            );
            if let Some(chosen) = wish.as_ref().and_then(Value::as_array) {
                let roll = new_result["diceRoll"].as_i64().unwrap_or(0);
                new_result["reward"] = json!(super::caerula_combat::wish_rewards(state, &detail, &current, chosen, roll, now, &event_index));
            }
            dice["result"] = new_result;
            dice["_history"] = Value::Array(history);
            dice["rerollCount"] = json!((reroll_count - 1).max(0));
            // 「自我审视」是本局限一次的能力：用过即写 run 级标记（随 player 持久化）。
            event["content"]["dice"] = dice;
            let mut pending = pending.to_vec();
            pending[0] = event;
            if wish.is_none() {
                player["diceRerollUsed"] = json!(true);
            }
            let mission_before = super::caerula_commission::resource(&player, &current);
            module["dice"]["count"] = json!(dice_count - 1);
            super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
            player["state"] = json!("PENDING");
            player["pending"] = Value::Array(pending);
            current["module"] = module;
            if theme == "rogue_2" {
                super::caerula_combat::on_spend_dice(pkg, &mut current, 1);
                super::caerula_commission::resources(&mut player, &current, mission_before);
            }
            current["player"] = player;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            let module = current.get("module").cloned().unwrap_or_else(|| json!({}));
            state.set_value(&["rlv2", "current", "player"], player)?;
            state.set_value(&["rlv2", "current", "module"], module)?;
            Ok(Vec::new())
        }
        other => Err(RuleError::bad_request(format!(
            "未知的骰子选项：{other}（仅 LEAVE/REROLL）"
        ))),
    }
}

/// 把 DICE result.mutation 写进对局 troop：chars 是 troop.chars 的 instId 字符串键。
///
/// 每名干员最多一种排异（参考实现 buff.ts gainMutation）；charBuff 非空时跳过（WEAK）。
fn apply_dice_mutation(
    state: &mut PlayerState,
    current: &mut Value,
    mutation: &Value,
) -> Result<bool, RuleError> {
    let mutation_id = mutation
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let chars = mutation
        .get("chars")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if mutation_id.is_empty() || chars.is_empty() {
        return Ok(false);
    }
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let Some(mut troop_chars) = troop.get("chars").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let mut gained = Vec::new();
    for char_key in chars.iter().filter_map(Value::as_str) {
        let Some(character) = troop_chars.get_mut(char_key).and_then(Value::as_object_mut) else {
            continue;
        };
        let buff = character.entry("charBuff").or_insert_with(|| json!([]));
        if !buff.is_array() {
            *buff = json!([]);
        }
        let Some(buff_list) = buff.as_array_mut() else {
            continue;
        };
        if !buff_list.is_empty() {
            continue;
        }
        buff_list.push(json!(mutation_id));
        gained.push(json!(char_key));
    }
    let changed = !gained.is_empty();
    if changed {
        if mutation_id.starts_with("rogue_2_mutation_") {
            super::caerula_progress::note_mutation(state, mutation_id, gained)?;
        }
        troop["chars"] = Value::Object(troop_chars);
        current["troop"] = troop;
    }
    Ok(changed)
}

/// module.dice.id → Dice.DiceFaceCount；读不到时按官方抓包常见值 6 面回退（WEAK）。
pub(super) fn dice_face_count(pkg: &Package, theme: &str, dice_id: &str) -> i64 {
    if dice_id.is_empty() {
        return 6;
    }
    if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("Dice") {
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else {
                        continue;
                    };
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

/// DiceResultShowType：1=排异、2=启示（schema enum__Torappu_DiceResultShowType）。
const DICE_SHOW_MUTATION: i64 = 1;
const DICE_SHOW_VIRTUE: i64 = 2;
/// DiceResultClass.VERYBAD：排异人数 2（其余 1）。
const DICE_CLASS_VERYBAD: i64 = 0;
/// 「自我审视」outbuff：进入新区域灯火检定每场一次的重掷能力。
const DICE_REROLL_BUFF: &str = "rogue_2_outbuff_36";

/// 灯火档：SanRanges 里最小 SanMax >= 当前 san（抓包 san=100→g1、65→g2、0→g4）。
pub(super) fn sancheck_group(pkg: &Package, theme: &str, san: i64) -> Option<String> {
    let module = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)?;
    let ranges = module.table("SanCheck")?.list("SanRanges")?;
    let mut best: Option<(i64, String)> = None;
    for i in 0..ranges.len() {
        let Some(row) = ranges.table(i) else {
            continue;
        };
        let Some(group) = row.str("DiceGroupId") else {
            continue;
        };
        // 内容包把 SanMax=0 这一档编码成 null（enum 默认值不落盘），按 0 处理。
        let max_san = row.i64("SanMax").unwrap_or(0);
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
    if !matches!(super::caerula_modes::investigation(current), Some(5..=8)) {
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

/// 场景选项 → DiceChoices 组（WISH：choice_ro2_wish_1..7 → g8）。
pub(super) fn group_for_choice(pkg: &Package, theme: &str, choice: &str) -> Option<String> {
    let module = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)?;
    let choices = module.table("Dice")?.list("DiceChoices")?;
    for i in 0..choices.len() {
        let Some(row) = choices.table(i) else {
            continue;
        };
        if row.str("Key") == Some(choice) {
            return row.str("Value").map(str::to_string);
        }
    }
    None
}

/// 本局是否仍可「自我审视」重掷：outbuff_36 已解锁且 run 级标记未用。
pub(super) fn free_reroll_available(unlocked: Option<&Value>, player: &Value) -> bool {
    if !buff_unlocked(unlocked, DICE_REROLL_BUFF) {
        return false;
    }
    !player
        .get("diceRerollUsed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// module.dice.id（空串 = 尚未拿到骰子，按 6 面回退）。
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
        let busy = character
            .get("charBuff")
            .and_then(Value::as_array)
            .map(|buffs| !buffs.is_empty())
            .unwrap_or(false);
        if !busy {
            out.push(inst_id.clone());
        }
    }
    out
}

/// 排异池：CharBuffData 中 BuffType==MUTATION(1) 的 id（19 号 EVOLUTION 不抽）。
fn mutation_pool(detail: &Record<'_>) -> Vec<String> {
    let Some(rows) = detail.list("CharBuffData") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else {
            continue;
        };
        let (Some(key), Some(value)) = (row.str("Key"), row.table("Value")) else {
            continue;
        };
        if value.i64("BuffType") == Some(1) {
            out.push(key.to_string());
        }
    }
    out
}

/// 启示池：SquadBuffData 全部 id（rogue_2_virtue_1..14）。
fn virtue_pool(detail: &Record<'_>, theme: &str, current: &Value) -> Vec<String> {
    let Some(rows) = detail.list("SquadBuffData") else {
        return Vec::new();
    };
    let prefix = format!("{theme}_virtue_");
    let enhanced = matches!(super::caerula_modes::investigation(current), Some(5..=8));
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else {
            continue;
        };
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
    detail: &Record<'_>,
    current: &mut Value,
    now: i64,
    source: &str,
) -> Result<(), RuleError> {
    let theme = super::caerula_story::THEME;
    let chars = pick_n(seed(now, theme, source), &mutation_candidates(current), 1);
    let ids = pick_n(seed(now, theme, &format!("{source}|mutation")), &mutation_pool(detail), 1);
    if let Some(id) = ids.first() {
        apply_dice_mutation(state, current, &json!({"id": id, "chars": chars}))?;
    }
    Ok(())
}

pub(super) fn grant_immediate_virtues(
    detail: &Record<'_>, current: &mut Value, now: i64, source: &str, count: usize,
) {
    let theme = super::caerula_story::THEME;
    let mut pool = virtue_pool(detail, theme, current);
    let squad = &mut current["buff"]["squadBuff"];
    if !squad.is_array() {
        *squad = json!([]);
    }
    if let Some(owned) = squad.as_array_mut() {
        pool.retain(|id| !owned.iter().any(|entry| entry.as_str() == Some(id.as_str())));
        owned.extend(pick_n(seed(now, theme, source), &pool, count).into_iter().map(Value::String));
    }
}
/// 统一投点 + 档位选择 + 效果生成。
///
/// - 面数：module.dice.id → DiceFaceCount（空 id 回退 6）；
/// - 档位：组内 DicePointMax 升序取第一个 roll<=max（19/19 抓包），无候选回退最大档；
/// - 效果：MUTATION 按 DiceResultClass 取 1/2 名未排异干员 + 同事件共用一个排异 id；
///   VIRTUE 从启示池抽 1 个（result.virtue 为 string[]）。
///
/// 首掷用 dice|<seq>，重掷用 dice-reroll|<index>|<hist>|<group> 区分种子。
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
    let mut best: Option<(i64, String, i64, i64)> = None;
    let mut fallback: Option<(i64, String, i64, i64)> = None;
    if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("DiceEvents") {
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else {
                        continue;
                    };
                    let Some(value) = row.table("Value") else {
                        continue;
                    };
                    if value.str("DiceGroupId") != Some(group) {
                        continue;
                    }
                    let Some(event_id) = value.str("DiceEventId") else {
                        continue;
                    };
                    let point_max = value.i64("DicePointMax").unwrap_or(0);
                    let class = value.i64("DiceResultClass").unwrap_or(2);
                    let show = value.i64("ShowType").unwrap_or(0);
                    if point_max >= roll
                        && best
                            .as_ref()
                            .map(|(max, ..)| point_max < *max)
                            .unwrap_or(true)
                    {
                        best = Some((point_max, event_id.to_string(), class, show));
                    }
                    if fallback
                        .as_ref()
                        .map(|(max, ..)| point_max > *max)
                        .unwrap_or(true)
                    {
                        fallback = Some((point_max, event_id.to_string(), class, show));
                    }
                }
            }
        }
    }
    let mut result = Map::new();
    result.insert("diceRoll".into(), json!(roll));
    if let Some((_, event_id, class, show)) = best.or(fallback) {
        result.insert("diceEventId".into(), json!(event_id));
        result.insert("diceRuleGroupId".into(), json!(group));
        if show == DICE_SHOW_MUTATION {
            let count = if class == DICE_CLASS_VERYBAD { 2 } else { 1 };
            let candidates = mutation_candidates(current);
            let chars = pick_n(
                seed(now, theme, &format!("dice-mutation|{seed_key}")),
                &candidates,
                count,
            );
            let mut pool = mutation_pool(detail);
            let mutation_range = match super::caerula_modes::investigation(current) {
                Some(number @ 1..=4) => (number + 4)..=(number + 4),
                _ if current["game"]["equivalentGrade"].as_i64().unwrap_or(0) >= 17 => 13..=18,
                _ => 1..=4,
            };
            pool.retain(|id| id.rsplit('_').next().and_then(|n| n.parse::<i64>().ok()).is_some_and(|n| mutation_range.contains(&n)));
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
    now: i64,
    event_index: &str,
    history_len: i64,
    current: &Value,
    detail: &Record<'_>,
    old_result: &Value,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let old_event = old_result
        .get("diceEventId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut group = old_result
        .get("diceRuleGroupId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if group.is_empty() {
        if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
            if let Some(rows) = module
                .table("Dice")
                .and_then(|dice| dice.list("DiceEvents"))
            {
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else {
                        continue;
                    };
                    let Some(value) = row.table("Value") else {
                        continue;
                    };
                    if value.str("DiceEventId") != Some(old_event.as_str()) {
                        continue;
                    }
                    group = value.str("DiceGroupId").unwrap_or_default().to_string();
                    break;
                }
            }
        }
    }
    if group.is_empty() {
        return old_result.clone();
    }
    let seed_key = format!("dice-reroll|{event_index}|{history_len}|{group}");
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        now,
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

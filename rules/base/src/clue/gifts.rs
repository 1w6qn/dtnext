use super::*;

const WAITING_CLUES: &[&str] = &["clue", "waiting"];

fn waiting_clues(state: &mut PlayerState, now: i64) -> RuleResult<ClueBoxOutcome> {
    let mut boxed: Vec<Value> = ext_read(state, WAITING_CLUES)?.unwrap_or_default();
    let before = boxed.len();
    boxed.retain(|clue| clue.field_i64("ts").is_some_and(|ts| ts > now));
    Ok(ClueBoxOutcome { purged: before - boxed.len(), boxed })
}

fn store_waiting_clues(state: &mut PlayerState, waiting: &[Value]) -> RuleResult {
    if waiting.is_empty() {
        ext_remove(state, WAITING_CLUES)?;
    } else {
        ext_write(state, WAITING_CLUES, &waiting)?;
    }
    refresh_clue_flag(state, !waiting.is_empty())
}

fn refresh_clue_flag(state: &mut PlayerState, has_waiting: bool) -> RuleResult {
    let target = i64::from(has_waiting);
    if state.get_i64(&["pushFlags", "hasClues"]) != Some(target) {
        if state.get(&["pushFlags"]).is_none() {
            state.set_value(&["pushFlags"], json!({ "hasClues": target }))?;
        } else {
            state.set_i64(&["pushFlags", "hasClues"], target)?;
        }
    }
    Ok(())
}

fn queue_clue(state: &mut PlayerState, gift: Value, now: i64) -> RuleResult {
    let mut waiting = waiting_clues(state, now)?.boxed;
    waiting.push(gift);
    store_waiting_clues(state, &waiting)
}

fn giftable_clue(clue: &Value, now: i64) -> bool {
    clue.field_str("id").is_some_and(|id| !id.is_empty())
        && clue.field_i64("inUse") == Some(0)
        && clue.field_i64("ts").is_none_or(|ts| ts > now)
}

/// 官方线索 uid 为整数，兼容既有存档中的字符串表示；不改写原字段。
fn clue_uid(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|uid| !uid.is_empty())
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|uid| uid.to_string()))
}

/// 校验跨玩家投递对象；不以库存数量或裸 clue id 推测接收上限／全局唯一性。
fn validate_clue_gift(constants: &ClueConstants, gift: &Value, now: i64) -> RuleResult {
    RuleError::reject_if(!gift.is_object() || !giftable_clue(gift, now), "线索不存在、已过期或正在使用")?;
    let variants = gift.field_str("type").and_then(|faction| constants.numbers.get(faction))
        .or_bad_request("线索阵营无效")?;
    let valid_number = gift.field_i64("number").is_some_and(|number| variants.contains(&number));
    if !valid_number
        || gift.get("uid").and_then(clue_uid).is_none()
        || gift.field_str("name").is_none()
        || gift.field_str("nickNum").is_none()
    {
        return Err(RuleError::bad_request("线索来源字段无效"));
    }
    let chars = gift.field_array("chars").or_bad_request("线索干员字段无效")?;
    for character in chars {
        let char_id = character.field_str("charId");
        let valid_numbers = ["level", "evolvePhase"].iter().all(|key| {
            character
                .get(key)
                .and_then(Value::as_i64)
                .is_some_and(|number| (0..=i64::from(i32::MAX)).contains(&number))
        });
        RuleError::reject_if(!char_id.is_some_and(|id| !id.is_empty()) || !valid_numbers, "线索干员字段无效")?;
    }
    Ok(())
}

/// 旧服务端会把领取的外来线索移到 ownStock。只用本地投递回执、
/// 稳定事件 ID 与发送/接收归属共同证明它确实是他人投递的线索。
fn proven_received_clue(state: &mut PlayerState, clue: &Value, recipient: &str) -> bool {
    let id = some_or!(clue.field_str("id"), return false);
    let mut parts = id.splitn(4, ':');
    let (Some("clue"), Some(sender), Some(target), Some(source_id)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    target == recipient
        && sender != recipient
        && !source_id.is_empty()
        && sender.parse::<i32>().is_ok_and(|uid| uid > 0)
        && clue.get("uid").and_then(clue_uid).as_deref() == Some(sender)
        && ext_get_i64(state, &["socialReceipts", id]).is_some_and(|sent| sent > 0)
}

/// 按自有库顺序返回可快捷赠送的 (线索 ID, 阵营)，每个阵营保留首张未置入线索。
pub fn duplicate_giftable_clues(state: &mut PlayerState, now: i64) -> Vec<(String, String)> {
    let uid = some_or!(state.get(&["status", "uid"]).as_ref().and_then(clue_uid), return Vec::new());
    let (_, room) = some_or!(load_meeting(state), return Vec::new());
    let own = some_or!(room.field_array("ownStock"), return Vec::new());
    let mut kept = BTreeSet::new();
    let mut gifts = Vec::new();
    for clue in own {
        let id = some_or!(clue.field_str("id"), continue);
        let faction = some_or!(clue.field_str("type").filter(|ty| !ty.is_empty()), continue);
        if !giftable_clue(clue, now)
            || room["board"][faction].as_str() == Some(id)
            || proven_received_clue(state, clue, &uid)
        {
            continue;
        }
        if !kept.insert(faction) {
            gifts.push((id.to_string(), faction.to_string()));
        }
    }
    gifts
}

/// 持有的阵营包括已上板和待领取的有效线索。无会客室的好友不能接收投递。
pub fn held_clue_types(state: &mut PlayerState, now: i64) -> RuleResult<Option<BTreeSet<String>>> {
    let Some((slot, room)) = load_meeting(state) else { return Ok(None) };
    if crate::construction::completed_room_level(state, &slot, "MEETING").unwrap_or_default() == 0 {
        return Ok(None);
    }
    let waiting = waiting_clues(state, now)?;
    let held = stocks(&room).chain(&waiting.boxed)
        .filter(|clue| clue.field_i64("ts").is_none_or(|expiry| expiry > now))
        .filter_map(|clue| clue.field_str("type").map(str::to_owned))
        .collect();
    Ok(Some(held))
}

/// 调用方负责校验好友关系，跨玩家提交失败时须丢弃源玩家候选态。
pub fn prepare_clue_gift(
    state: &mut PlayerState,
    constants: &ClueConstants,
    package: &Package,
    clue_id: &str,
    friend_id: &str,
    now: i64,
) -> RuleResult<Value> {
    let source_uid = state
        .get(&["status", "uid"]).and_then(|value| clue_uid(&value)).or_bad_request("线索赠送来源账号无效")?;
    RuleError::reject_if(clue_id.is_empty() || friend_id.is_empty() || friend_id == source_uid, "线索赠送目标无效")?;
    let (slot_id, old) =
        load_meeting(state).or_bad_request("会客室不存在")?;
    RuleError::reject_if(old["board"].as_object().is_some_and(|board|
        board.values().any(|placed| placed.as_str() == Some(clue_id))), "置入中的线索不能赠送")?;
    let mut room = old.clone();
    let own = room.get_mut("ownStock").and_then(Value::as_array_mut).or_bad_request("自有线索库存不存在")?;
    let index = find_clue(own, clue_id).or_bad_request("自有线索不存在")?;
    validate_clue_gift(constants, &own[index], now)?;
    RuleError::reject_if(proven_received_clue(state, &own[index], &source_uid), "好友赠送的线索不能再次赠送")?;
    let mut gift = own.remove(index);
    gift["ts"] = json!(constants.gift_expiry(now));
    commit_room(state, &slot_id, &old, &room)?;
    add_social_point(state, constants.transfer_bonus)?;
    crate::mission::on_send_clue(state, package, now)?;
    Ok(gift)
}

/// 由外层按投递事件 ID 去重。InventoryLimit 只适用于自有库存，待领箱上限未确认。
pub fn accept_clue_gift(
    state: &mut PlayerState,
    constants: &ClueConstants,
    gift: &Value,
    now: i64,
) -> RuleResult {
    validate_clue_gift(constants, gift, now)?;
    let receiver_uid = state
        .get(&["status", "uid"]).and_then(|value| clue_uid(&value)).or_bad_request("线索接收账号无效")?;
    if gift.get("uid").and_then(clue_uid).as_deref() == Some(receiver_uid.as_str()) {
        return Err(RuleError::bad_request("不能接收自己的赠送线索"));
    }
    load_meeting(state).or_bad_request("会客室不存在")?;
    queue_clue(state, gift.clone(), now)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReceiveClueOutcome {
    pub received: i64,
    pub social_point: i64,
}

/// 旧档计数没有日期，首次同步取较大值以免重复奖励，之后按国服 04:00 重置。
pub fn refresh_received_clue_day(state: &mut PlayerState, now: i64) -> RuleResult {
    let Some(slot) = state
        .object_keys(&["building", "rooms", "MEETING"])
        .and_then(|slots| slots.into_iter().next())
    else {
        return Ok(());
    };
    let waiting = waiting_clues(state, now)?;
    if waiting.purged > 0 {
        store_waiting_clues(state, &waiting.boxed)?;
    } else {
        refresh_clue_flag(state, !waiting.boxed.is_empty())?;
    }
    let today = crate::reset::game_day_key(now);
    let day_path = ["clue", "receivedDay", slot.as_str()];
    let previous = ext_get_i64(state, &day_path).or_else(|| crate::reset::imported_day(state));
    if previous.is_some_and(|day| day >= today) {
        return Ok(());
    }
    let path = ["building", "rooms", "MEETING", slot.as_str(), "received"];
    let visible = state.get_i64(&path);
    let next = match previous {
        Some(_) => 0,
        None => {
            let legacy = ext_get_i64(state, &["clue", "receiveCount", slot.as_str()]).unwrap_or(0);
            visible.unwrap_or(0).max(legacy).clamp(0, i64::from(i32::MAX))
        }
    };
    if visible.unwrap_or(0) != next {
        state.set_i64(&path, next)?;
    }
    ext_set_i64(state, &day_path, today)?;
    Ok(())
}

pub fn receive_clue_to_stock_at(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_ids: &[String],
    now: i64,
) -> RuleResult<ReceiveClueOutcome> {
    refresh_received_clue_day(state, now)?;
    let mut outcome = ReceiveClueOutcome::default();
    if clue_ids.is_empty() {
        return Ok(outcome);
    }
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    let mut waiting = waiting_clues(state, now)?.boxed;
    let mut receive = take_stock(&mut room, "receiveStock");
    let mut receive_count = room.field_i64("received").unwrap_or(0);
    let mut credits = 0i64;
    for id in clue_ids {
        let index = some_or!(find_clue(&waiting, id), continue);
        receive.push(waiting.remove(index));
        let nth = receive_count.saturating_add(1);
        credits = credits.saturating_add(constants.receive_bonus(nth));
        receive_count = nth.min(i64::from(i32::MAX));
        outcome.received += 1;
    }
    store_waiting_clues(state, &waiting)?;
    if outcome.received == 0 {
        return Ok(outcome);
    }
    room["receiveStock"] = Value::Array(receive);
    room["received"] = json!(receive_count);
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, credits)?;
    outcome.social_point = social_point;
    Ok(outcome)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClueBoxOutcome {
    pub boxed: Vec<Value>,
    pub purged: usize,
}

pub fn get_clue_box(
    state: &mut PlayerState,
    now: i64,
) -> RuleResult<ClueBoxOutcome> {
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(ClueBoxOutcome::default()));
    let mut room = old.clone();
    let mut outcome = waiting_clues(state, now)?;
    outcome.purged += purge_expired(&mut room, now);
    commit_room(state, &slot_id, &old, &room)?;
    store_waiting_clues(state, &outcome.boxed)?;
    Ok(outcome)
}

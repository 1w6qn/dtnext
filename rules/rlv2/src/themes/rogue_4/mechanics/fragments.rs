use super::*;

fn definition<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    dict_entry(table(pkg)?.list("FragmentData")?, id)
}

pub(crate) fn dict_entry<'a>(rows: dtnext_data::List<'a>, id: &str) -> Option<Record<'a>> {
    rows.find_by_str("Key", id)?
        .table("Value")
}

pub(super) fn fragment_kind(pkg: &Package, id: &str) -> RuleResult<i64> {
    definition(pkg, id).and_then(|row| row.enum_value("Type")).or_internal("思绪类型配置无效")
}

pub(crate) fn random_fragment(
    pkg: &Package,
    kind: Option<i64>,
    rng: &mut SeededRng,
) -> Option<String> {
    let list = table(pkg)?.list("FragmentData")?;
    let pool: Vec<_> = list.records()
        .filter_map(|row| row.table("Value"))
        .filter(|row| kind.is_none_or(|kind| row.i64("Type") == Some(kind)))
        .filter_map(|row| row.str("Id"))
        // 结局、特殊事件、失败副产物及固定解读产物有独立来源。
        .filter(|id| {
            !matches!(
                *id,
                "rogue_4_fragment_D_01"
                    | "rogue_4_fragment_D_02"
                    | "rogue_4_fragment_D_15"
                    | "rogue_4_fragment_D_20"
                    | "rogue_4_fragment_D_21"
                    | "rogue_4_fragment_D_22"
                    | "rogue_4_fragment_F_03"
                    | "rogue_4_fragment_F_06"
                    | "rogue_4_fragment_F_08"
                    | "rogue_4_fragment_F_11"
                    | "rogue_4_fragment_F_14"
                    | "rogue_4_fragment_F_17"
                    | "rogue_4_fragment_F_19"
                    | "rogue_4_fragment_F_22"
                    | "rogue_4_fragment_F_24"
                    | "rogue_4_fragment_F_27"
                    | "rogue_4_fragment_F_28"
            )
        })
        .collect();
    (!pool.is_empty()).then(|| pool[rng_below(rng, pool.len())].to_owned())
}

pub(crate) fn limit_bonus(current: &mut Value, amount: i64) {
    let fragment = &mut current["module"]["fragment"];
    let limit = fragment["limitWeight"].as_i64().unwrap_or(5);
    let limit = limit.saturating_add(amount).max(0);
    fragment["limitWeight"] = json!(limit);
    fragment["overWeight"] = json!(limit.saturating_mul(3) / 2);
}

pub(crate) fn total_weight(current: &Value) -> i64 {
    current
        .pointer(SLOT)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|fragments| fragments.values())
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .filter_map(|fragment| fragment["weight"].as_i64())
        .sum()
}

pub(crate) fn update_weight(current: &mut Value) {
    current["module"]["fragment"]["totalWeight"] = json!(total_weight(current));
}

fn weight_changes(pkg: &Package, current: &Value) -> RuleResult<[i64; 4]> {
    let mut changes = [0, 0, 0, crate::rogue_4_era::idea_weight_add(pkg, current)];
    for buff in buffs(pkg, current).filter(|buff| buff.key == "change_fragment_type_weight") {
        let kind = match buff.text("type").as_deref() {
            Some("INSPIRATION") => INSPIRATION,
            Some("WISH") => WISH,
            Some("IDEA") => IDEA_TYPE,
            _ => continue,
        };
        changes[kind as usize] += buff.num("change").or_internal("思绪重量变化量缺失")? as i64;
    }
    Ok(changes)
}

fn effective_weight(row: &Record<'_>, changes: &[i64; 4]) -> RuleResult<i64> {
    let kind = row.enum_value("Type").or_internal("思绪类型配置无效")? as usize;
    let change = changes.get(kind).or_internal("未知思绪类型")?;
    Ok((row.require_i64("Weight")? + change).max(0))
}

pub(crate) fn refresh_fragment_weights(pkg: &Package, current: &mut Value) -> RuleResult {
    let changes = weight_changes(pkg, current)?;
    if let Some(slots) = current.pointer_mut(SLOT).and_then(Value::as_object_mut) {
        for slot in slots.values_mut().filter(|slot| slot["used"].as_bool() != Some(true)) {
            let row = slot["id"].as_str().and_then(|id| definition(pkg, id)).or_internal("缺少思绪定义")?;
            slot["weight"] = json!(effective_weight(&row, &changes)?);
        }
    }
    update_weight(current);
    Ok(())
}

pub(crate) fn add_fragment(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<String> {
    let row = definition(pkg, id).or_bad_request("未知思绪")?;
    let weight = effective_weight(&row, &weight_changes(pkg, current)?)?;
    let slots = current
        .pointer_mut(SLOT).and_then(Value::as_object_mut).or_bad_request("当前对局没有思绪背包")?;
    let index = next_slot_index(slots.keys(), "f_", 1);
    slots.insert(index.clone(), json!({
        "index": index, "id": id, "used": false, "ts": now,
        "weight": weight, "value": row.require_i64("Value")?, "ei": -1,
    }));
    update_weight(current);
    crate::settle::note_discovery(state, "fragment", id)?;
    Ok(index)
}

pub(super) fn active<'a>(current: &'a Value, index: &str) -> RuleResult<&'a Value> {
    current
        .pointer(SLOT)
        .and_then(|slots| slots.get(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true)).or_bad_request("没有这缕可用思绪")
}

pub(super) fn consume<'a>(current: &mut Value, indices: impl IntoIterator<Item = &'a str>) {
    let fragments = &mut current["module"]["fragment"]["fragments"];
    for index in indices {
        fragments[index]["used"] = json!(true);
    }
    update_weight(current);
}

pub(in super::super) fn available_fragments<'a>(current: &'a Value, id: &'a str) -> impl Iterator<Item = &'a String> {
    current["module"]["fragment"]["fragments"].object_entries()
        .filter(move |(_, fragment)| fragment["id"].as_str() == Some(id) && fragment["used"] != true)
        .map(|(index, _)| index)
}

pub(crate) fn consume_item(current: &mut Value, id: &str, amount: i64) -> RuleResult {
    if amount <= 0 {
        return Ok(());
    }
    let mut choices: Vec<_> = available_fragments(current, id).cloned().collect();
    let amount = amount as usize;
    RuleError::reject_if(choices.len() < amount, "构想不足")?;
    choices.sort_by_key(|index| index.strip_prefix("f_").and_then(|n| n.parse::<i64>().ok()));
    consume(current, choices.iter().take(amount).map(String::as_str));
    Ok(())
}

pub(crate) fn current(state: &mut PlayerState) -> RuleResult<Value> {
    state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
        .or_bad_request("当前没有萨卡兹的无终奇语对局")
}

pub(super) fn check_pack_access(current: &Value) -> RuleResult {
    if current["player"]["state"].as_str() == Some("WAIT_MOVE") {
        Ok(())
    } else {
        Err(RuleError::bad_request("当前无法调整思绪背包"))
    }
}

pub fn lose_fragment(
    state: &mut PlayerState,
    _pkg: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    active(&current, index)?;
    consume(&mut current, [index]);
    state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    Ok(Vec::new())
}

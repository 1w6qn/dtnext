use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::super::*;

const THEME: &str = "rogue_3";
const TOTEM_PREFIX: &str = "rogue_3_totem_";
const INCIDENT: i64 = 32;
const ELITE: i64 = 2;

fn board<'a>(boards: &dtnext_data::List<'a>, id: &str) -> Option<Record<'a>> {
    boards.find_by_str("Key", id)?
        .table("Value")
}

fn position(value: &Value) -> Option<(i64, i64)> {
    Some((value.get("x")?.as_i64()?, value.get("y")?.as_i64()?))
}

fn edges(node: &Value) -> impl Iterator<Item = (i64, i64)> + '_ {
    node.get("next")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(position)
}

fn reachable_nodes<'a>(
    nodes: &'a Map<String, Value>,
    start: Option<(i64, i64)>,
    vertical: bool,
) -> Vec<(&'a String, &'a Value, i64)> {
    let by_position: BTreeMap<_, _> = nodes
        .iter()
        .filter_map(|(id, node)| Some((position(node.get("pos")?)?, (id, node))))
        .collect();
    let Some(&(entry_x, _)) = by_position.keys().next() else {
        return Vec::new();
    };
    let origin_x = start.map_or(entry_x.saturating_sub(1), |(x, _)| x);
    let mut queue: VecDeque<_> = if let Some(start) = start {
        VecDeque::from([start])
    } else {
        by_position
            .keys()
            .take_while(|(x, _)| *x == entry_x)
            .copied()
            .collect()
    };
    let mut seen = BTreeSet::new();
    let mut output = Vec::new();
    while let Some(pos) = queue.pop_front() {
        if !seen.insert(pos) {
            continue;
        }
        let Some(&(id, node)) = by_position.get(&pos) else {
            continue;
        };
        for next in edges(node) {
            if next.0 > pos.0 || (vertical && next.0 == pos.0) {
                queue.push_back(next);
            }
        }
        if Some(pos) != start && node.get("fts").and_then(Value::as_i64).unwrap_or(0) == 0 {
            output.push((id, node, pos.0 - origin_x));
        }
    }
    output
}

fn real_type(node: &Value, shadow: &Value) -> i64 {
    shadow
        .get("type")
        .or_else(|| node.get("type"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn select_nodes(
    layout: &Record<'_>,
    layout_id: &str,
    zone: &Value,
    shadow: &Value,
    origin: Option<(i64, i64)>,
    requested: &[String],
    wide: bool,
    rng_seed: u64,
) -> Result<Vec<String>, RuleError> {
    let nodes = zone
        .get("nodes")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前区域没有可宣告的节点"))?;
    let portal = zone["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("zone_s_"));
    let linked = if portal {
        "PortalLinkedNodeTypeData"
    } else {
        "LinkedNodeTypeData"
    };
    let types = layout
        .table(linked)
        .and_then(|row| row.list("EffectiveNodeTypes"));
    let accepted: Vec<_> = types
        .iter()
        .flat_map(|list| (0..list.len()).filter_map(|i| list.i64(i)))
        .collect();
    let min = layout.i64("DistanceMin").unwrap_or(0);
    let max = layout.i64("DistanceMax").unwrap_or(0);
    let vertical = layout.bool("VertPassable").unwrap_or(false);
    let only_vertical = layout.bool("OnlyForVert").unwrap_or(false);
    let candidates: Vec<String> = reachable_nodes(nodes, origin, vertical)
        .into_iter()
        .filter_map(|(id, node, distance)| {
            let ty = real_type(node, &shadow["nodes"][id]);
            let pos = position(&node["pos"])?;
            (distance >= min
                && distance <= max
                && (accepted.is_empty() || accepted.contains(&ty))
                && (!only_vertical || edges(node).any(|(x, _)| x == pos.0)))
            .then(|| id.clone())
        })
        .collect();

    let manual = layout.bool("IsManual").unwrap_or(false);
    let mut targets = if manual {
        let [selected] = requested else {
            return Err(RuleError::bad_request("这块布局需要选择一个目标节点"));
        };
        if !candidates.contains(selected) {
            return Err(RuleError::bad_request("所选节点不符合密文布局"));
        }
        vec![selected.clone()]
    } else {
        if !requested.is_empty() {
            return Err(RuleError::bad_request("这块布局由萨米指定目标节点"));
        }
        Vec::new()
    };

    if let Some(id) = targets.first().filter(|_| layout_id == "B_L6") {
        let selected = &nodes[id];
        let selected_pos = position(&selected["pos"]);
        for id in &candidates {
            let node = &nodes[id];
            let node_pos = position(&node["pos"]);
            if node_pos != selected_pos
                && (edges(node).any(|p| Some(p) == selected_pos)
                    || edges(selected).any(|p| Some(p) == node_pos))
            {
                targets.push(id.clone());
            }
        }
    }
    let extra = match layout_id {
        "R_L3" => 1,
        "R_L4" | "G_L4" | "B_L3" | "B_L5" | "A_L2" => 2,
        "R_L5" | "G_L5" => 3,
        _ if !manual => candidates.len(),
        _ => 0,
    } + usize::from(wide);
    let remaining = candidates
        .into_iter()
        .filter(|id| !targets.contains(id))
        .collect::<Vec<_>>();
    if extra >= remaining.len() {
        targets.extend(remaining);
    } else if extra > 0 {
        targets.extend(pick_n(rng_seed, &remaining, extra));
    }
    if targets.is_empty() {
        return Err(RuleError::bad_request("当前区域没有符合布局的节点"));
    }
    Ok(targets)
}

fn transformed_type(cause: &str, synergy: bool, portal: bool) -> Option<i64> {
    match cause {
        "G_E2" => Some(EV_BATTLE_SHOP),
        "G_E4" => Some(EV_SACRIFICE),
        "G_E6" => Some(if synergy { EV_WISH } else { INCIDENT }),
        "B_E3" => Some(ELITE),
        "B_E5" => Some(EV_EXPEDITION),
        "B_E6" if synergy && !portal => Some(EV_PORTAL),
        "B_E7" => Some(EV_REST),
        "boss2_b" => Some(EV_STORY),
        _ => None,
    }
}

fn effect_ids(cause: &str, synergy: bool) -> Vec<String> {
    let suffixes: &[&str] = match cause {
        "boss2_b" => return vec!["node_effect_boss".into()],
        "G_E6" | "B_E7" => &[],
        "G_E2" | "B_E3" | "B_E5" | "R_E7" | "G_E7" if !synergy => &[],
        "R_E5" | "G_E3" | "G_E5" | "B_E4" | "B_E6" if synergy => &["b"],
        "R_E1" | "R_E2" | "R_E4" | "R_E6" | "G_E1" | "B_E1" if synergy => &["a", "b"],
        "B_E2" if synergy => &["a", "c"],
        _ => &["a"],
    };
    suffixes
        .iter()
        .map(|suffix| format!("node_effect_{cause}_{suffix}"))
        .collect()
}

fn stage_floor(zone_id: &str, grade_zone: i64) -> i64 {
    zone_id
        .strip_prefix("zone_s_")
        .or_else(|| zone_id.strip_prefix("zone_"))
        .and_then(|id| id.split('_').next()?.parse::<i64>().ok())
        .unwrap_or(grade_zone.clamp(1, 7))
}

fn elite_stage(detail: &Record<'_>, zone_number: i64, rng_seed: u64) -> Option<String> {
    let prefix = format!("ro3_e_{zone_number}_");
    let stages = detail.list("Stages")?;
    let candidates = (0..stages.len())
        .filter_map(|i| stages.table(i)?.str("Key"))
        .filter(|id| id.starts_with(&prefix))
        .map(str::to_string)
        .collect::<Vec<_>>();
    pick_n(rng_seed, &candidates, 1).into_iter().next()
}

pub struct UseTotemOutcome {
    pub targets: Vec<String>,
    pub pushes: Vec<Value>,
}

pub fn use_totem(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    pieces: &[String],
    requested: &[String],
) -> Result<UseTotemOutcome, RuleError> {
    if current_theme(state).as_deref() != Some(THEME) {
        return Err(RuleError::bad_request("当前对局不支持密文宣告"));
    }
    let [first, second] = pieces else {
        return Err(RuleError::bad_request("密文宣告需要一块布局和一块本因"));
    };
    if first == second {
        return Err(RuleError::bad_request("同一块密文板不能重复宣告"));
    }
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    if current["player"]["state"].as_str() != Some("WAIT_MOVE") {
        return Err(RuleError::bad_request("当前无法在地图宣告密文板"));
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("萨米内容包缺少主题数据"))?;
    let data = pkg
        .record(RLV2_TABLE, RLV2_MODULES, THEME)
        .and_then(|m| m.table("TotemBuff"))
        .ok_or_else(|| RuleError::internal("萨米内容包缺少密文板数据"))?;
    let boards = data
        .list("TotemBuffDatas")
        .ok_or_else(|| RuleError::internal("萨米内容包缺少密文板配置"))?;
    let inventory = current
        .pointer("/module/totem/totemPiece")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::bad_request("当前没有可宣告的密文板"))?;
    let piece = |index: &str| {
        let (slot, entry) = inventory.iter().enumerate().find(|(_, entry)| {
            entry["index"].as_str() == Some(index) && !entry["used"].as_bool().unwrap_or(false)
        })?;
        let id = entry["id"].as_str()?;
        let affix = entry["affix"].as_str().unwrap_or("");
        Some((
            slot,
            id.strip_prefix(TOTEM_PREFIX)?,
            affix,
            board(&boards, id)?,
        ))
    };
    let mut layout = piece(first).ok_or_else(|| RuleError::bad_request("密文板不存在或已使用"))?;
    let mut cause = piece(second).ok_or_else(|| RuleError::bad_request("密文板不存在或已使用"))?;
    if layout.3.i64("Pos").unwrap_or(0) == 1 {
        std::mem::swap(&mut layout, &mut cause);
    }
    if layout.3.i64("Pos").unwrap_or(0) != 0 || cause.3.i64("Pos") != Some(1) {
        return Err(RuleError::bad_request("密文宣告需要一块布局和一块本因"));
    }
    let boss = layout.1 == "boss2_a" && cause.1 == "boss2_b";
    if !boss && (layout.1 == "boss2_a" || cause.1 == "boss2_b") {
        return Err(RuleError::bad_request("伤痕只能与空无组合"));
    }
    let layout_color = layout.3.i64("Color").unwrap_or(0);
    let cause_color = cause.3.i64("Color").unwrap_or(0);
    let synergy = boss || layout_color == 4 || (layout_color > 0 && layout_color == cause_color);
    let affixes = [layout.2, cause.2];
    let has_affix = |id| affixes.contains(&id);
    let (layout_slot, cause_slot, cause_id) = (layout.0, cause.0, cause.1.to_owned());
    let zone = current["player"]["cursor"]["zone"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的探索区域"))?;
    let zone_key = zone.to_string();
    let zone_data = current["map"]["zones"]
        .get(&zone_key)
        .ok_or_else(|| RuleError::bad_request("当前探索区域不存在"))?;
    let zone_id = zone_data["id"].as_str().unwrap_or_default().to_owned();
    let portal = zone_id.starts_with("zone_s_");
    let origin =
        position(&current["player"]["cursor"]["position"]).or_else(|| portal.then_some((0, 0)));
    let mut shadow = super::super::exploration::truth_zone(state, &zone_key);
    let rng_seed = seed(now, THEME, &format!("totem|{zone}|{first}|{second}"));
    let wide = has_affix("rogue_3_totem_enchant_4");
    let continuity = has_affix("rogue_3_totem_enchant_1");
    let heal_affix = synergy && has_affix("rogue_3_totem_enchant_2");
    let cycle = synergy && has_affix("rogue_3_totem_enchant_3");
    let targets = select_nodes(
        &layout.3,
        layout.1,
        zone_data,
        shadow.as_ref().unwrap_or(&Value::Null),
        origin,
        requested,
        wide,
        rng_seed,
    )?;
    let marks = effect_ids(&cause_id, synergy)
        .into_iter()
        .filter(|id| find_relic(pkg, THEME, id).is_some())
        .map(Value::String)
        .collect::<Vec<_>>();
    let transformation = transformed_type(&cause_id, synergy, portal);
    let mut removed_fields = Vec::new();
    for id in &targets {
        let node = &mut current["map"]["zones"][&zone_key]["nodes"][id];
        let truth = shadow
            .as_ref()
            .map(|value| &value["nodes"][id])
            .unwrap_or(&Value::Null);
        let previous_type = real_type(node, truth);
        let stage = match transformation {
            Some(ELITE) => elite_stage(&detail, stage_floor(&zone_id, zone), seed(now, THEME, id)),
            Some(EV_BATTLE_SHOP) => map::shop_stage(&detail, THEME, stage_floor(&zone_id, zone)),
            _ => None,
        };
        if let Some(ty) = transformation.filter(|&ty| {
            ty != previous_type && !matches!(previous_type, 4 | EV_STORY | EV_STORY_HIDDEN)
        }) {
            node["type"] = json!(ty);
            node["visibility"] = json!(0);
            if let Some(object) = node.as_object_mut() {
                for key in ["stage", "style", "realContent", "scenes", "shop"] {
                    if (key != "stage" || stage.is_none()) && object.remove(key).is_some() {
                        removed_fields.push((id.as_str(), key));
                    }
                }
            }
            if let Some(stage) = &stage {
                node["stage"] = json!(stage);
            }
            if let Some(shadow) = shadow.as_mut() {
                shadow["nodes"][id] = json!({"type":ty,"totemVisible":true});
                if let Some(stage) = stage {
                    shadow["nodes"][id]["stage"] = json!(stage);
                }
            }
        }
        if !marks.is_empty() {
            let mut attach = node["attach"].as_array().cloned().unwrap_or_default();
            attach.extend(marks.iter().cloned());
            node["attach"] = Value::Array(attach);
        }
    }
    let inventory = current["module"]["totem"]["totemPiece"]
        .as_array_mut()
        .expect("密文板库存已校验");
    for slot in [layout_slot, cause_slot] {
        if !continuity {
            inventory[slot]["used"] = json!(true);
        }
        if inventory[slot].get("affix").is_some() {
            inventory[slot]["affix"] = json!("");
        }
    }
    let reduction = match cause_id.as_str() {
        "B_E1" => {
            if synergy {
                3
            } else {
                2
            }
        }
        "G_E4" if synergy => 2,
        _ => 1,
    } + i64::from(cycle);
    super::super::sami_chaos::change(&mut current, pkg, -reduction);
    let changes = &current["module"]["chaos"]["deltaChaos"]["dChaos"];
    let pushes = changes
        .as_array()
        .filter(|changes| !changes.is_empty())
        .map_or_else(Vec::new, |changes| {
            vec![push::message("rlv2ChaosChange", json!({"upgrade":false,"changeList":changes}))]
        });
    let player = &mut current["player"];
    if synergy && matches!(cause_id.as_str(), "R_E3" | "B_E2" | "B_E7") {
        add_hp(player, "max", 2);
        add_hp(player, "current", 2);
    }
    if heal_affix {
        let maximum = player["property"]["hp"]["max"].as_i64().unwrap_or(0);
        add_hp(player, "current", maximum.saturating_add(3) / 4);
    }
    let node_count = targets.len() as i64;
    if cause_id == "R_E7" {
        add_hp(player, "current", node_count.saturating_mul(2));
    }
    if cause_id == "G_E7" {
        add_property_i64(player, "gold", node_count.saturating_mul(4));
    }
    clamp_hp_current(player);

    if let Some(shadow) = shadow {
        crate::ext::ext_set(state, &["rlv2", "truth", &zone_key], shadow)?;
    }
    super::super::sami_chaos::record_changes(state, pkg, &current, now)?;
    for (id, key) in removed_fields {
        state.remove_value_with_delta(&[
            "rlv2", "current", "map", "zones", &zone_key, "nodes", id, key,
        ])?;
    }
    for part in ["map", "module", "player"] {
        state.set_value(&["rlv2", "current", part], current[part].take())?;
    }
    run_counter_add(state, &["totemsUsed"], 1);
    if synergy {
        run_counter_add(state, &["totemResonance"], 1);
    }
    super::modes::refresh_investigation_tasks(state, pkg)?;
    Ok(UseTotemOutcome { targets, pushes })
}

fn effect_buffs<'a>(pkg: &'a Package, node: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    node["attach"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
}

pub(in crate::rlv2) fn temporary_recruit_rarities(pkg: &Package, current: &Value) -> BTreeSet<i64> {
    let Some((_, node)) = cursor_node(current) else {
        return BTreeSet::new();
    };
    effect_buffs(pkg, &node)
        .filter(|buff| buff.key == "recruit_extra_temp_prob")
        .filter_map(|buff| buff.num("rarity").map(|rarity| rarity as i64))
        .collect()
}

pub(in crate::rlv2) fn battle_temp_chars(
    pkg: &Package,
    current: &Value,
    node: &Value,
    now: i64,
) -> Vec<Value> {
    if !effect_buffs(pkg, node).any(|buff| buff.key == "battle_temp_char") {
        return Vec::new();
    }
    let next_id = current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.keys())
        .filter_map(|id| id.parse::<i64>().ok())
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let candidates = [
        "char_508_aguard",
        "char_509_acast",
        "char_510_amedic",
        "char_511_asnipe",
        "char_512_aprot",
        "char_513_apionr",
    ]
    .into_iter()
    .filter(|id| !super::super::mercenary::in_troop(current, id, false))
    .filter_map(|id| super::super::mercenary::character(pkg, id, next_id))
    .collect::<Vec<_>>();
    let mut rng = SeededRng::new(seed(now, THEME, node["index"].as_str().unwrap_or_default()));
    let index = rng_below(&mut rng, candidates.len());
    candidates
        .into_iter()
        .nth(index)
        .map(|mut character| {
            character["type"] = json!("FREE");
            character["upgradeLimited"] = json!(true);
            character
        })
        .into_iter()
        .collect()
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, node: &Value) -> Vec<Value> {
    let mut unique_fixtures = BTreeSet::new();
    let shield = current["player"]["property"]["shield"]
        .as_i64()
        .unwrap_or(0)
        .max(0);
    effect_buffs(pkg, node).filter_map(|buff| {
        let scale = match buff.key.as_str() {
            "char_attribute_add" | "char_attribute_mul" => match buff.text("stack_by_res").as_deref() {
                Some("rogue_3_shield") => (shield as f64 / buff.num("stack_by_res_cnt").unwrap_or(1.0).max(1.0)).floor(),
                _ => 1.0,
            },
            "level_hidden_group_enable" if unique_fixtures.insert(buff.text("key")?) => 1.0,
            _ => return None,
        };
        let blackboard = buff.entries.iter()
            .filter(|(key, _, _)| !key.starts_with("stack_by_res"))
            .map(|(key, value, text)| json!({"key":key,"value":value.unwrap_or(0.0)*scale,"valueStr":text}))
            .collect::<Vec<_>>();
        Some(json!({"key":buff.key,"blackboard":blackboard}))
    }).collect()
}

pub(in crate::rlv2) fn scale_node_reward(pkg: &Package, node: &Value, item: &str, count: i64) -> i64 {
    if count <= 0 {
        return count;
    }
    effect_buffs(pkg, node)
        .filter(|buff| buff.key == "produce_scale" && buff.text("id").as_deref() == Some(item))
        .fold(count, |total, buff| {
            total.saturating_mul(buff.num("scale").unwrap_or(1.0) as i64)
        })
}

pub(in crate::rlv2) fn node_effect_rewards(pkg: &Package, node: &Value, now: i64) -> Vec<Value> {
    let mut rng = SeededRng::new(seed(now, THEME, node["index"].as_str().unwrap_or_default()));
    effect_buffs(pkg, node)
        .filter(|buff| buff.key == "totem_effect_reward")
        .filter_map(|buff| {
            let id = match buff.text("id")?.as_str() {
                "pool_battle_only" => {
                    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
                    let candidates = item_pool(&detail, THEME, "relic")
                        .into_iter()
                        .filter(|id| {
                            relic_buffs(pkg, THEME, id).is_some_and(|buffs| {
                                buffs.iter().any(|buff| {
                                    buff.key.starts_with("char_attribute_")
                                        || buff.key.starts_with("level_")
                                })
                            })
                        })
                        .collect::<Vec<_>>();
                    candidates
                        .get(rng_below(&mut rng, candidates.len()))
                        .cloned()?
                }
                id => id.to_owned(),
            };
            let count = scale_node_reward(pkg, node, &id, buff.num("count").unwrap_or(1.0) as i64);
            Some(json!({"id":id,"sub":0,"count":count}))
        })
        .collect()
}

pub(in crate::rlv2) fn grant_node_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    node: &Value,
    now: i64,
) -> Result<bool, RuleError> {
    let rewards = node_effect_rewards(pkg, node, now);
    if rewards.is_empty() {
        return Ok(false);
    }
    let mut player = current["player"].clone();
    for item in rewards {
        grant_reward_item(state, pkg, THEME, detail, &mut player, current, &item, now)?;
    }
    current["player"] = player;
    Ok(true)
}

pub(in crate::rlv2) fn has_effect(node: &Value, id: &str) -> bool {
    node["attach"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|mark| mark.as_str() == Some(id))
}

pub(in crate::rlv2) fn discount_shop(shop: &mut Value, node: &Value) {
    let discounts = node["attach"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|mark| mark.as_str() == Some("node_effect_G_E2_a"))
        .count();
    if discounts == 0 {
        return;
    }
    let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) else {
        return;
    };
    for good in goods {
        if good["priceId"].as_str() != Some("rogue_3_gold") {
            continue;
        }
        if let Some(mut price) = good["priceCount"].as_i64().filter(|price| *price > 0) {
            for _ in 0..discounts {
                price = (price / 2).max(1);
            }
            good["priceCount"] = json!(price);
            good["displayPriceChg"] = json!(true);
        }
    }
}

//! /rlv2/useTotem：萨米「密文板」宣告（切片 196）。
//!
//! 证据优先级：
//! 1. 官服抓包 D:/develop/DoctorateTs/reference/tmp/rlv2_useTotem_req_{1816,1890,1954,1992,2012,2020,2392}.json
//!    与 res_{1815,1889,1953,1991,2011,2019,2391}.json（7 对；见 docs/research/rlv2-meta-flow.md §1.2）；
//! 2. 参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike/modules/totem.ts（use 的校验/选点/挂效果/
//!    消耗顺序）与 chaos.ts（reduceChaos 的等级回退）；
//! 3. 内容包 roguelike_topic_table：modules.<theme>.totemBuff.totemBuffDatas / subBuffs / moduleConsts、
//!    modules.<theme>.chaos.levelInfoDict / moduleConsts、details.<theme>.items（node_effect_*）。
//!
//! 抓包已确证（【A】）：
//! - 请求恰 2 块：1 块布局（Pos=LOCATION=0）+ 1 块本因（Pos=EFFECT=1），元素是实例 index（t_N）；
//! - 手动布局（IsManual=true）回显并只对请求节点生效；自动布局（IsManual=false）nodeIndex=null，
//!   由服务端在**当前 zone** 按布局的 distanceMin/Max + effectiveNodeTypes 选点（2/3/7 个样本）；
//! - 两块都写 used=true；本因效果写 node.attach = node_effect_<本因后缀>_a；协语时额外挂 _b
//!   （res_2391 同时挂 _a+_b）；世相板对挂 node_effect_boss；
//! - player.state 保持 WAIT_MOVE，不新建 pending。
//!
//! 已知 WEAK（抓包无法归因/冲突，实现按此口径并在探针里标注）：
//! - 世相板对把节点 type 改成 32768（STORY，抓包 res_2011）；参考实现写 STORY_HIDDEN=65536，冲突；
//! - chaos.reduceChaos(1)：仅参考实现依据；抓包 value 两次宣告之间被其他事件推高，无法单端点归因；
//! - 修辞：延续（enchant_1）不消耗、自足（enchant_2）回复 25% 生命、循环（enchant_3）协语再 -1 坍缩、
//!   广阔（enchant_4）额外一处节点，均无抓包样本，按参考实现落地；
//! - 「广阔」额外节点用 (now, 两块 index) 的确定性 seed 选取，保证 WAL 重放一致。

use std::collections::{HashMap, HashSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";

/// 图腾板 id 前缀；本因效果名 = node_effect_<去掉该前缀的后缀>_a/_b。
const TOTEM_PREFIX: &str = "rogue_3_totem_";
const BOSS_EFFECT: &str = "node_effect_boss";
const BOSS_PAIR: [&str; 2] = ["rogue_3_totem_boss2_a", "rogue_3_totem_boss2_b"];
const AFFIX_CONTINUE: &str = "rogue_3_totem_enchant_1";
const AFFIX_SELF: &str = "rogue_3_totem_enchant_2";
const AFFIX_CYCLE: &str = "rogue_3_totem_enchant_3";
const AFFIX_EXPAND: &str = "rogue_3_totem_enchant_4";

/// 抓包 res_2011：世相板对把节点改成 STORY(32768)。WEAK：参考实现用 STORY_HIDDEN(65536)。
const BOSS_NODE_TYPE_STORY: i64 = 32_768;

/// /rlv2/useTotem 的请求（totemIndex 为实例 index，nodeIndex 手动布局才有值）。
#[derive(Debug, Clone, Default)]
pub struct UseTotemRequest {
    pub totem_index: Vec<String>,
    pub node_index: Option<Vec<String>>,
}

/// 成功后回给客户端的实际命中节点（顶层 nodeIndex 字段）。
#[derive(Debug, Clone, Default)]
pub struct UseTotemOutcome {
    pub node_index: Vec<String>,
}

struct BoardRow {
    totem_id: String,
    color: i64,
    is_layout: bool,
    is_manual: bool,
    combine_group: String,
    effective: Vec<i64>,
    distance_min: i64,
    distance_max: i64,
}

struct TotemPiece {
    index: String,
    used: bool,
    affix: Option<String>,
    totem_id: String,
}

/// 宣告密文板。校验全部通过后才写状态：400 时零副作用（探针 D/E 依赖）。
pub fn use_totem(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    req: &UseTotemRequest,
) -> Result<UseTotemOutcome, RuleError> {
    if req.totem_index.len() != 2 {
        return Err(bad("图腾组合必须为 2 块"));
    }
    if req.totem_index[0] == req.totem_index[1] {
        return Err(bad("不能重复宣告同一块图腾"));
    }
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(no_run());
    };
    if current.is_null() {
        return Err(no_run());
    }
    let Some(theme) = current
        .get("game")
        .and_then(|game| game.get("theme"))
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Err(no_run());
    };
    let Some(module_rec) = pkg.record(RLV2_TABLE, RLV2_MODULES, &theme) else {
        return Err(bad(format!("未知集成战略主题：{theme}")));
    };
    let Some(totem_rec) = module_rec.table("TotemBuff") else {
        return Err(bad("当前主题不支持图腾结社"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(bad(format!("未知集成战略主题：{theme}")));
    };
    let (mut totem, mut map, mut player) = split_current(&current)?;
    let mut pieces = read_pieces(&totem)?;
    let boards = read_boards(&totem_rec);
    if boards.is_empty() {
        return Err(RuleError::internal("内容包缺少图腾板数据"));
    }
    let items = detail_item_keys(&detail);
    let mut picked: Vec<usize> = Vec::with_capacity(2);
    for index in &req.totem_index {
        let Some(pos) = pieces.iter().position(|piece| &piece.index == index) else {
            return Err(bad(format!("图腾实例不存在：{index}")));
        };
        if picked.contains(&pos) {
            return Err(bad("不能重复宣告同一块图腾"));
        }
        if pieces[pos].used {
            return Err(bad(format!("图腾已使用：{index}")));
        }
        picked.push(pos);
    }
    let first = board_of(&boards, &pieces[picked[0]].totem_id)
        .ok_or_else(|| bad(format!("图腾板不存在：{}", pieces[picked[0]].totem_id)))?;
    let second = board_of(&boards, &pieces[picked[1]].totem_id)
        .ok_or_else(|| bad(format!("图腾板不存在：{}", pieces[picked[1]].totem_id)))?;
    let (layout_pos, effect_pos, layout) = match (first.is_layout, second.is_layout) {
        (true, false) => (picked[0], picked[1], first),
        (false, true) => (picked[1], picked[0], second),
        _ => return Err(bad("图腾组合必须为 1 块布局 + 1 块本因")),
    };
    let effect = board_of(&boards, &pieces[effect_pos].totem_id)
        .ok_or_else(|| bad(format!("图腾板不存在：{}", pieces[effect_pos].totem_id)))?;
    let is_boss = layout.combine_group == "boss" || effect.combine_group == "boss";
    if is_boss {
        let a = pieces[layout_pos].totem_id.as_str();
        let b = pieces[effect_pos].totem_id.as_str();
        let pair = if a <= b { [a, b] } else { [b, a] };
        if pair != BOSS_PAIR {
            return Err(bad("世相板必须由 boss2_a 与 boss2_b 组合"));
        }
    }
    let zone = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if zone <= 0 {
        return Err(bad("当前不在地图层"));
    }
    let zone_key = zone.to_string();
    let nodes = map
        .get("zones")
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| bad("当前层地图不存在"))?;
    let cursor_pos = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("position"))
        .and_then(|position| Some((position.get("x")?.as_i64()?, position.get("y")?.as_i64()?)));
    let distance = node_distances(&nodes, cursor_pos);
    let candidates: Vec<String> = nodes
        .iter()
        .filter(|(index, node)| layout_matches(index, node, layout, &distance))
        .map(|(index, _)| index.clone())
        .collect();
    let selected: Vec<String> = if layout.is_manual {
        let requested = req.node_index.clone().unwrap_or_default();
        if requested.is_empty() {
            return Err(bad("手动布局必须选择节点"));
        }
        let mut out: Vec<String> = Vec::new();
        for index in requested {
            if out.contains(&index) {
                continue;
            }
            let Some(node) = nodes.get(&index) else {
                return Err(bad(format!("节点不存在：{index}")));
            };
            if !layout_matches(&index, node, layout, &distance) {
                return Err(bad(format!("节点不满足布局条件：{index}")));
            }
            out.push(index);
        }
        if out.is_empty() {
            return Err(bad("没有可作用的节点"));
        }
        out
    } else {
        let mut out = candidates.clone();
        out.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
        if out.is_empty() {
            return Err(bad("没有可作用的节点"));
        }
        out
    };
    // 修辞必须在清空 affix 之前读取（WEAK：无抓包样本）。
    let affix_continue = has_affix(&pieces, picked[0], picked[1], AFFIX_CONTINUE);
    let affix_self = has_affix(&pieces, picked[0], picked[1], AFFIX_SELF);
    let affix_cycle = has_affix(&pieces, picked[0], picked[1], AFFIX_CYCLE);
    let affix_expand = has_affix(&pieces, picked[0], picked[1], AFFIX_EXPAND);
    let sync = layout.color == 4
        || effect.color == 4
        || layout.color == effect.color;
    let effect_ids = resolve_effect_ids(&items, &pieces[effect_pos].totem_id, is_boss, sync);
    let mut applied: Vec<String> = selected;
    if affix_expand {
        if let Some(extra) = pick_expand_node(
            &candidates,
            &applied,
            now,
            &pieces[picked[0]].index,
            &pieces[picked[1]].index,
        ) {
            applied.push(extra);
        }
    }
    for index in &applied {
        let Some(node) = map
            .get_mut("zones")
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|zone| zone.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(index.as_str()))
        else {
            continue;
        };
        if is_boss {
            node["type"] = json!(BOSS_NODE_TYPE_STORY);
        }
        if !effect_ids.is_empty() {
            attach_effects(node, &effect_ids);
        }
    }
    if !affix_continue {
        for pos in [layout_pos, effect_pos] {
            pieces[pos].used = true;
        }
    }
    for pos in [layout_pos, effect_pos] {
        pieces[pos].affix = None;
    }
    write_pieces(&mut totem, &mut pieces)?;
    let mut player_changed = false;
    if sync && affix_self {
        player_changed = heal_player(&mut player);
    }
    reduce_chaos(&module_rec, &mut totem, mode_of(&current), mode_grade_of(&current), 1);
    if sync && affix_cycle {
        reduce_chaos(&module_rec, &mut totem, mode_of(&current), mode_grade_of(&current), 1);
    }
    let module = totem;
    state.set_value(&["rlv2", "current", "module"], module)?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    if player_changed {
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    Ok(UseTotemOutcome { node_index: applied })
}

fn bad(msg: impl Into<String>) -> RuleError {
    RuleError::bad_request(msg)
}

fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

fn mode_of(current: &Value) -> &str {
    current
        .get("game")
        .and_then(|game| game.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn mode_grade_of(current: &Value) -> i64 {
    current
        .get("game")
        .and_then(|game| game.get("modeGrade"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// 读出三块可变 section（module/map/player），缺失按 400 处理。
fn split_current(current: &Value) -> Result<(Value, Value, Value), RuleError> {
    let module = current.get("module").cloned().ok_or_else(no_run)?;
    let map = current.get("map").cloned().ok_or_else(|| bad("当前没有地图"))?;
    let player = current.get("player").cloned().ok_or_else(no_run)?;
    Ok((module, map, player))
}

/// 从 module.totem.totemPiece 读实例列表（缺 totem 模块 → 主题不支持）。
fn read_pieces(totem: &Value) -> Result<Vec<TotemPiece>, RuleError> {
    let Some(list) = totem
        .get("totem")
        .and_then(|totem| totem.get("totemPiece"))
        .and_then(Value::as_array)
    else {
        return Err(bad("当前主题不支持图腾结社"));
    };
    let mut out = Vec::with_capacity(list.len());
    for piece in list {
        let Some(index) = piece.get("index").and_then(Value::as_str) else {
            continue;
        };
        let Some(totem_id) = piece.get("id").and_then(Value::as_str) else {
            continue;
        };
        out.push(TotemPiece {
            index: index.to_string(),
            used: piece.get("used").and_then(Value::as_bool).unwrap_or(false),
            affix: piece
                .get("affix")
                .and_then(Value::as_str)
                .filter(|affix| !affix.is_empty())
                .map(str::to_string),
            totem_id: totem_id.to_string(),
        });
    }
    Ok(out)
}

fn write_pieces(totem: &mut Value, pieces: &mut [TotemPiece]) -> Result<(), RuleError> {
    let Some(list) = totem
        .get_mut("totem")
        .and_then(|totem| totem.get_mut("totemPiece"))
        .and_then(Value::as_array_mut)
    else {
        return Err(bad("当前主题不支持图腾结社"));
    };
    for piece in list.iter_mut() {
        let Some(index) = piece.get("index").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let Some(state) = pieces.iter_mut().find(|state| state.index == index) else {
            continue;
        };
        piece["used"] = json!(state.used);
        if let Some(obj) = piece.as_object_mut() {
            match &state.affix {
                Some(affix) => {
                    obj.insert("affix".to_string(), json!(affix));
                }
                None => {
                    obj.remove("affix");
                }
            }
        }
    }
    Ok(())
}

fn board_of<'a>(boards: &'a [BoardRow], totem_id: &str) -> Option<&'a BoardRow> {
    boards.iter().find(|board| board.totem_id == totem_id)
}

/// TotemBuffDatas 是 vec<dict<string, TotemBuffData>>：每条 {Key, Value}。
fn read_boards(totem_rec: &Record<'_>) -> Vec<BoardRow> {
    let Some(rows) = totem_rec.list("TotemBuffDatas") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(rows.len());
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(totem_id) = value.str("TotemId").map(str::to_string) else {
            continue;
        };
        let pos = value.i64("Pos").unwrap_or(0);
        let mut effective = Vec::new();
        if let Some(list) = value
            .table("LinkedNodeTypeData")
            .and_then(|data| data.list("EffectiveNodeTypes"))
        {
            for index in 0..list.len() {
                if let Some(kind) = list.i64(index) {
                    effective.push(kind);
                }
            }
        }
        out.push(BoardRow {
            color: value.i64("Color").unwrap_or(0),
            is_layout: pos == 0,
            is_manual: value.bool("IsManual").unwrap_or(false),
            combine_group: value.str("CombineGroupName").unwrap_or("").to_string(),
            effective,
            distance_min: value.i64("DistanceMin").unwrap_or(0),
            distance_max: value.i64("DistanceMax").unwrap_or(0),
            totem_id,
        });
    }
    out
}

fn has_affix(pieces: &[TotemPiece], a: usize, b: usize, want: &str) -> bool {
    pieces
        .get(a)
        .map(|piece| piece.affix.as_deref() == Some(want))
        .unwrap_or(false)
        || pieces
            .get(b)
            .map(|piece| piece.affix.as_deref() == Some(want))
            .unwrap_or(false)
}

fn layout_matches(
    index: &str,
    node: &Value,
    layout: &BoardRow,
    distance: &HashMap<String, i64>,
) -> bool {
    let node_type = node.get("type").and_then(Value::as_i64).unwrap_or(0);
    if node_type == 0 {
        return false;
    }
    if !layout.effective.is_empty() && !layout.effective.contains(&node_type) {
        return false;
    }
    let Some(dist) = distance.get(index) else {
        return false;
    };
    if layout.distance_max <= 0 {
        *dist == 0
    } else {
        *dist >= layout.distance_min && *dist <= layout.distance_max
    }
}

/// 与光标同 zone 的距离：有光标位置时沿 next 边 BFS；新层入口（position=null）用列差。
fn node_distances(nodes: &Map<String, Value>, cursor: Option<(i64, i64)>) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    match cursor {
        Some((cx, cy)) => {
            let mut by_pos: HashMap<(i64, i64), String> = HashMap::new();
            for (index, node) in nodes {
                let Some(pos) = node.get("pos") else { continue };
                let (Some(x), Some(y)) = (
                    pos.get("x").and_then(Value::as_i64),
                    pos.get("y").and_then(Value::as_i64),
                ) else {
                    continue;
                };
                by_pos.insert((x, y), index.clone());
            }
            let Some(start) = by_pos.get(&(cx, cy)).cloned() else {
                return out;
            };
            out.insert(start.clone(), 0);
            let mut queue = vec![(start, 0i64)];
            while let Some((index, dist)) = queue.pop() {
                let Some(node) = nodes.get(&index) else { continue };
                let Some(next) = node.get("next").and_then(Value::as_array) else {
                    continue;
                };
                for edge in next {
                    let (Some(x), Some(y)) = (
                        edge.get("x").and_then(Value::as_i64),
                        edge.get("y").and_then(Value::as_i64),
                    ) else {
                        continue;
                    };
                    let Some(next_index) = by_pos.get(&(x, y)).cloned() else {
                        continue;
                    };
                    if out.contains_key(&next_index) {
                        continue;
                    }
                    out.insert(next_index.clone(), dist + 1);
                    queue.push((next_index, dist + 1));
                }
            }
        }
        None => {
            let entry_x = nodes
                .values()
                .filter_map(|node| {
                    node.get("pos")
                        .and_then(|pos| pos.get("x"))
                        .and_then(Value::as_i64)
                })
                .min()
                .unwrap_or(0);
            for (index, node) in nodes {
                let Some(x) = node
                    .get("pos")
                    .and_then(|pos| pos.get("x"))
                    .and_then(Value::as_i64)
                else {
                    continue;
                };
                out.insert(index.clone(), (x - entry_x).max(0));
            }
        }
    }
    out
}

/// 本因效果 id：世相 → node_effect_boss；普通 → _a（协语且存在 _b 时同时挂 _a+_b）。
fn resolve_effect_ids(
    items: &HashSet<String>,
    effect_totem_id: &str,
    is_boss: bool,
    sync: bool,
) -> Vec<String> {
    if is_boss {
        return if items.contains(BOSS_EFFECT) {
            vec![BOSS_EFFECT.to_string()]
        } else {
            Vec::new()
        };
    }
    let suffix = effect_totem_id
        .strip_prefix(TOTEM_PREFIX)
        .unwrap_or(effect_totem_id);
    let a = format!("node_effect_{suffix}_a");
    let b = format!("node_effect_{suffix}_b");
    let has_a = items.contains(&a);
    let has_b = items.contains(&b);
    if has_a {
        if sync && has_b {
            vec![a, b]
        } else {
            vec![a]
        }
    } else if sync && has_b {
        vec![b]
    } else {
        Vec::new()
    }
}

fn attach_effects(node: &mut Value, effects: &[String]) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    let mut list = obj
        .get("attach")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for effect in effects {
        if !list
            .iter()
            .any(|value| value.as_str() == Some(effect.as_str()))
        {
            list.push(json!(effect));
        }
    }
    obj.insert("attach".to_string(), Value::Array(list));
}

fn sort_key(index: &str) -> (u8, i64, String) {
    match index.parse::<i64>() {
        Ok(value) => (0, value, index.to_string()),
        Err(_) => (1, 0, index.to_string()),
    }
}

fn pick_expand_node(
    candidates: &[String],
    applied: &[String],
    now: i64,
    first: &str,
    second: &str,
) -> Option<String> {
    let mut pool: Vec<&String> = candidates
        .iter()
        .filter(|index| !applied.contains(index))
        .collect();
    if pool.is_empty() {
        return None;
    }
    pool.sort();
    let seed = fnv1a(now, first, second);
    Some(pool[(seed % pool.len() as u64) as usize].clone())
}

fn fnv1a(now: i64, first: &str, second: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        first.as_bytes(),
        second.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

fn heal_player(player: &mut Value) -> bool {
    let Some(hp) = player
        .get_mut("property")
        .and_then(|property| property.get_mut("hp"))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    let max = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
    let current = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
    if max <= 0 {
        return false;
    }
    let heal = (max / 4).max(1);
    let next = current.saturating_add(heal).min(max);
    if next == current {
        return false;
    }
    hp.insert("current".to_string(), json!(next));
    true
}

/// 坍缩值降低（参考实现 chaos.ts reduceChaos）：value 减 count，跌破等级下限则逐级回退。
fn reduce_chaos(
    module_rec: &Record<'_>,
    module: &mut Value,
    mode: &str,
    mode_grade: i64,
    count: i64,
) -> bool {
    if count <= 0 {
        return false;
    }
    let Some(chaos_rec) = module_rec.table("Chaos") else {
        return false;
    };
    let Some(chaos) = module.get_mut("chaos").and_then(Value::as_object_mut) else {
        return false;
    };
    let rules = chaos_rules(&chaos_rec, mode, mode_grade);
    let mut level = chaos.get("level").and_then(Value::as_i64).unwrap_or(0);
    let mut value = chaos.get("value").and_then(Value::as_i64).unwrap_or(0);
    let pre_level = level;
    value = (value - count).max(0);
    let mut changed: Vec<String> = Vec::new();
    while level > 0 && value < rules.begin(level) {
        if let Some(list) = chaos.get_mut("chaosList").and_then(Value::as_array_mut) {
            if let Some(last) = list.pop() {
                let last = last.as_str().unwrap_or_default().to_string();
                if let Some(base) = last.strip_suffix("_a") {
                    list.push(json!(base));
                    changed.push(base.to_string());
                } else {
                    changed.push(last);
                }
            }
        }
        level -= 1;
    }
    let after_level = level;
    let cur_max = rules.end(level);
    chaos.insert("value".to_string(), json!(value));
    chaos.insert("level".to_string(), json!(after_level));
    chaos.insert("curMaxValue".to_string(), json!(cur_max));
    chaos.insert(
        "deltaChaos".to_string(),
        json!({
            "preLevel": pre_level,
            "afterLevel": after_level,
            "dValue": -count,
            "dChaos": changed,
        }),
    );
    true
}

struct ChaosRules {
    max_level: i64,
    rows: HashMap<i64, (i64, i64)>,
}

impl ChaosRules {
    fn begin(&self, level: i64) -> i64 {
        if level <= 0 {
            0
        } else {
            self.rows.get(&level).map(|row| row.0).unwrap_or(0)
        }
    }

    fn end(&self, level: i64) -> i64 {
        let level = level.clamp(0, self.max_level);
        if let Some(row) = self.rows.get(&level) {
            if row.1 > row.0 {
                return row.1;
            }
        }
        let next = self.begin(level + 1);
        if next > 0 {
            next
        } else if level <= 0 {
            4
        } else {
            self.rows
                .get(&level)
                .map(|row| row.0 + 8)
                .unwrap_or(999)
        }
    }
}

fn chaos_rules(chaos_rec: &Record<'_>, mode: &str, mode_grade: i64) -> ChaosRules {
    let max_level = chaos_rec
        .table("ModuleConsts")
        .and_then(|consts| consts.i64("MaxChaosLevel"))
        .unwrap_or(8);
    let rule = if mode == "CHALLENGE" {
        "rule_3"
    } else if mode_grade >= 1 {
        "rule_2"
    } else {
        "rule_1"
    };
    let mut rows = HashMap::new();
    if let Some(dict) = chaos_rec.list("LevelInfoDict") {
        for i in 0..dict.len() {
            let Some(entry) = dict.table(i) else { continue };
            if entry.str("Key") != Some(rule) {
                continue;
            }
            let Some(values) = entry.list("Value") else { continue };
            for j in 0..values.len() {
                let Some(row) = values.table(j) else { continue };
                let Some(level) = row.i64("Key") else { continue };
                let Some(info) = row.table("Value") else { continue };
                let begin = info.i64("ChaosLevelBeginNum").unwrap_or(0);
                let end = info.i64("ChaosLevelEndNum").unwrap_or(0);
                rows.insert(level, (begin, end));
            }
        }
    }
    ChaosRules { max_level, rows }
}

/// details.<theme>.Items 的主键集合（用于判断 node_effect_* 是否存在）。
fn detail_item_keys(detail: &Record<'_>) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(items) = detail.list("Items") else {
        return out;
    };
    for i in 0..items.len() {
        let Some(entry) = items.table(i) else { continue };
        if let Some(key) = entry.str("Key") {
            out.insert(key.to_string());
        }
    }
    out
}

//! 集成战略 V2 场景选项结算与层推进。

use super::*;
use super::exploration::{generate_run_zone, node_position_is, refresh_cursor_fog};

/// 内容包 RoguelikeGameChoiceType 的枚举值（schema enum__Torappu_RoguelikeGameChoiceType）。
const CHOICE_LEAVE: i64 = 1;
const CHOICE_TELEPORT: i64 = 7;
const CHOICE_EXPEDITION: i64 = 8;
const CHOICE_WISH: i64 = 9;
const CHOICE_WISH_ALL: i64 = 12;
const CHOICE_EXPEDITION_ALL: i64 = 15;
const CHOICE_EXPEDITION_RETURN_ALL: i64 = 16;
const CHOICE_JUMP_PROB: i64 = 22;
const CHOICE_JUMP: i64 = 23;

/// /rlv2/selectChoice 的规则层结果：本次实际发放的道具（响应顶层 items 数组）。
#[derive(Debug, Clone, Default)]
pub struct SelectChoiceOutcome {
    pub items: Vec<Value>,
}

/// 内容包 Choices 一行的结算字段。
struct ChoiceData {
    ty: i64,
    next_scene: String,
    func_icon: String,
    item_id: String,
    description: String,
}

/// 按 id 从当主题内容包 Choices 里取一行。
fn find_choice(detail: &Record<'_>, id: &str) -> Option<ChoiceData> {
    let list = detail.list("Choices")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        if entry.str("Key") != Some(id) {
            continue;
        }
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let display = value.table("DisplayData");
        return Some(ChoiceData {
            ty: value.i64("Type").unwrap_or(0),
            next_scene: value.str("NextSceneId").unwrap_or_default().to_string(),
            func_icon: display
                .as_ref()
                .and_then(|display| display.str("FuncIconId"))
                .unwrap_or_default()
                .to_string(),
            item_id: display
                .as_ref()
                .and_then(|display| display.str("ItemId"))
                .unwrap_or_default()
                .to_string(),
            description: value.str("Description").unwrap_or_default().to_string(),
        });
    }
    None
}

/// 描述里 `<@roX.get>N</>` 的数量（官方发奖计数）；无数字（如「特别」）按 1。
fn description_get_count(description: &str) -> i64 {
    if let Some(idx) = description.find("get>") {
        let digits: String = description[idx + 4..]
            .trim_start_matches('+')
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(value) = digits.parse::<i64>() {
            return value.max(0);
        }
    }
    1
}

/// 内容包 Items（dict<string, RoguelikeGameItemData>）里是否存在该 id。
fn item_exists(detail: &Record<'_>, item_id: &str) -> bool {
    let Some(list) = detail.list("Items") else {
        return false;
    };
    (0..list.len()).any(|i| {
        list.table(i)
            .and_then(|entry| entry.str("Key"))
            .map(|key| key == item_id)
            .unwrap_or(false)
    })
}

/// 确定性发奖：DisplayData.ItemId 或 FuncIconId 对应的主题道具（抓包 24 个 choice 归纳）。
///
/// WEAK：内容包没有 choice→道具映射；icon 命名（key/hpmax/gold/population/...）与
/// 描述 get 计数是从 24 份 selectChoice 抓包反推的，进阶券/抗干扰指数用描述兜底。
fn choice_deterministic_item(
    theme: &str,
    detail: &Record<'_>,
    choice: &ChoiceData,
) -> Option<(String, i64)> {
    if !choice.item_id.is_empty() {
        return Some((
            choice.item_id.clone(),
            description_get_count(&choice.description),
        ));
    }
    let icon = choice.func_icon.as_str();
    let mut suffix = match icon {
        "key" => "key",
        "hpmax" => "hpmax",
        "gold" => "gold",
        "population" => "population",
        "chaos_purify" => "chaos_purify",
        "vision" => "vision",
        "member" => "squad_capacity",
        "dice" => "dice",
        "upgrade_ticket" => "upgrade_ticket_all",
        "squad_capacity" => "squad_capacity",
        _ => icon.strip_prefix("initial_reward_").unwrap_or(""),
    };
    if suffix.is_empty() {
        if choice.description.contains("进阶券") {
            suffix = "upgrade_ticket_all";
        } else if choice.description.contains("抗干扰指数") {
            suffix = "vision";
        }
    }
    if suffix.is_empty() || suffix == "unknown" {
        return None;
    }
    let candidate = format!("{theme}_{suffix}");
    if item_exists(detail, &candidate) {
        Some((candidate, description_get_count(&choice.description)))
    } else {
        None
    }
}

/// 发一件道具并记入响应 items。
fn grant_choice_item(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    item: Value,
    now: i64,
    items: &mut Vec<Value>,
) -> Result<(), RuleError> {
    grant_reward_item(state, pkg, theme, detail, player, current, &item, now)?;
    // 官方响应 items 是 RoguelikeItemBundle {id,count}（抓包 11/44 份带 items，均无 type 字段）。
    items.push(json!({
        "id": item.get("id").cloned().unwrap_or(Value::Null),
        "count": item.get("count").cloned().unwrap_or(json!(1)),
    }));
    Ok(())
}

/// DICE 事件内容（官方形状见 tmp/s183/pairs_raw.json 的 DICE 行）。
///
/// 组由调用方按来源决定（灯火/CHALLENGE/秘匣/WISH），面数、投点、档位与 mutation/virtue
/// 由 roll_dice_result 统一生成；WAL 重放按同一 (now, seed_key) 复算一致。
pub(super) fn dice_event_content(
    pkg: &Package,
    theme: &str,
    now: i64,
    event_seq: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    is_sancheck: bool,
    reroll_count: i64,
    reward: Vec<Value>,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        now,
        current,
        detail,
        group,
        &format!("dice|{event_seq}"),
        pool_config,
    );
    if !reward.is_empty() {
        result.insert("reward".into(), Value::Array(reward));
    }
    json!({
        "dice": {
            "result": Value::Object(result),
            "rerollCount": reroll_count,
            "_isSancheck": is_sancheck,
            "_done": false,
            "_history": [],
        }
    })
}

/// 链式 SCENE 的 choices 子集（拟合规则，见 tmp/s183/NOTES.md §3）。
///
/// scene_<base>_<n> / scene_<base>_enter → 家族 choice_<base>_*；只展示
/// NextSceneId 为空的终结选项；没有候选时只给 choice_leave。独立场景
/// （independent=true 的战后奖励链）不在此规则内（WEAK）。
fn chain_scene_content(detail: &Record<'_>, scene_id: &str) -> Value {
    let stem = scene_id.strip_prefix("scene_").unwrap_or(scene_id);
    let stem = stem.strip_suffix("_enter").unwrap_or(stem);
    let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = stem.trim_end_matches('_');
    let prefix = format!("choice_{stem}_");
    let mut choices = Map::new();
    let mut additional = Map::new();
    if let Some(list) = detail.list("Choices") {
        for i in 0..list.len() {
            let Some(entry) = list.table(i) else {
                continue;
            };
            let Some(id) = entry.str("Key") else {
                continue;
            };
            if !id.starts_with(&prefix) {
                continue;
            }
            let Some(value) = entry.table("Value") else {
                continue;
            };
            if value.i64("Type").unwrap_or(0) == CHOICE_LEAVE {
                continue;
            }
            if !value.str("NextSceneId").unwrap_or_default().is_empty() {
                continue;
            }
            choices.insert(id.to_string(), json!(1));
            additional.insert(id.to_string(), json!({ "rewards": [] }));
        }
    }
    if choices.is_empty() {
        choices.insert("choice_leave".into(), json!(1));
        additional.insert("choice_leave".into(), json!({ "rewards": [] }));
    }
    json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
        "independent": false,
    })
}

/// 生成一条 SCENE pending 事件（index 用新分配的 e_N）。
fn chain_scene_event(detail: &Record<'_>, scene_id: &str, event_seq: i64) -> Value {
    json!({
        "index": format!("e_{event_seq}"),
        "type": "SCENE",
        "content": { "scene": chain_scene_content(detail, scene_id) },
    })
}

/// 当前 cursor 所在节点及索引：(zone 键, 节点 index, zone, x, y, 节点对象)。
pub(super) fn cursor_node_with_index(
    current: &Value,
) -> Option<(String, String, i64, i64, i64, Value)> {
    let player = current.get("player")?;
    let cursor = player.get("cursor")?;
    let zone = cursor.get("zone").and_then(Value::as_i64)?;
    let position = cursor.get("position")?;
    let x = position.get("x").and_then(Value::as_i64)?;
    let y = position.get("y").and_then(Value::as_i64)?;
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")?
        .get("zones")?
        .get(&zone_key)?
        .get("nodes")?
        .as_object()?;
    for (index, node) in nodes {
        if node_position_is(node, x, y) {
            return Some((zone_key.clone(), index.clone(), zone, x, y, node.clone()));
        }
    }
    None
}

/// 当前 cursor 所在节点：(zone 键, 节点对象)。
pub(super) fn cursor_node(current: &Value) -> Option<(String, Value)> {
    let player = current.get("player")?;
    let cursor = player.get("cursor")?;
    let zone = cursor.get("zone").and_then(Value::as_i64)?;
    let position = cursor.get("position")?;
    let x = position.get("x").and_then(Value::as_i64)?;
    let y = position.get("y").and_then(Value::as_i64)?;
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")?
        .get("zones")?
        .get(&zone_key)?
        .get("nodes")?
        .as_object()?;
    for (_, node) in nodes {
        if node_position_is(node, x, y) {
            return Some((zone_key.clone(), node.clone()));
        }
    }
    None
}

/// 把 generate_zone 的 {"zones":{...}} 合并进 current.map。
pub(super) fn merge_generated_zones(map: &mut Value, generated: &Value) {
    if map.get("zones").and_then(Value::as_object).is_none() {
        map["zones"] = json!({});
    }
    if let (Some(dst), Some(src)) = (
        map.get_mut("zones").and_then(Value::as_object_mut),
        generated.get("zones").and_then(Value::as_object),
    ) {
        for (key, zone) in src {
            dst.insert(key.clone(), zone.clone());
        }
    }
}

/// 离开层末节点后的公共推进：生成下一层、移动 cursor，并按主题追加入口事件。
///
/// 官方 selectChoice 与 leaveShop 的层推进语义相同：当前节点位于本层最后一列时，
/// 先换到下一层、cursor.position=null，再按主题进入 rogue_2 DICE / rogue_3 PREDICT；
/// 其余主题保持 WAIT_MOVE。非层末节点不做任何事。
pub(super) struct LeaveAdvance {
    pub(super) map_changed: bool,
    pub(super) next_state: &'static str,
    pub(super) events: Vec<Value>,
}

pub(super) fn advance_after_node_leave(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> Result<LeaveAdvance, RuleError> {
    let pool_config = active_pool_config(state, theme)?;
    let unchanged = LeaveAdvance {
        map_changed: false,
        next_state: "WAIT_MOVE",
        events: Vec::new(),
    };
    let Some((zone_key, node)) = cursor_node(current) else {
        return Ok(unchanged);
    };
    let cursor_x = node
        .get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let last_column = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .map(|nodes| {
            nodes
                .values()
                .filter_map(|node| {
                    node.get("pos")
                        .and_then(|pos| pos.get("x"))
                        .and_then(Value::as_i64)
                })
                .max()
                .unwrap_or(cursor_x)
        })
        .unwrap_or(cursor_x);
    if cursor_x < last_column {
        return Ok(unchanged);
    }

    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let next_zone = zone + 1;
    let map_seed = seed(now, theme, &format!("zone|{next_zone}|{seed_event_index}"));
    let (generated, truth) = generate_run_zone(state, pkg, theme, next_zone, map_seed)?;
    let mut map = current
        .get("map")
        .cloned()
        .unwrap_or_else(|| json!({ "zones": {} }));
    merge_generated_zones(&mut map, &generated);
    current["map"] = map;
    player["cursor"] = json!({ "zone": next_zone, "position": null });

    let mut events = Vec::new();
    let mut next_state = "WAIT_MOVE";
    match theme {
        "rogue_3" => {
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "PREDICT",
                "content": { "predict": {} },
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        "rogue_2" if zone >= 1 => {
            let san = current
                .get("module")
                .and_then(|module| module.get("san"))
                .and_then(|san| san.get("sanity"))
                .and_then(Value::as_i64)
                .unwrap_or(100);
            let base = sancheck_group(pkg, theme, san)
                .unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
            let mode = current
                .get("game")
                .and_then(|game| game.get("mode"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let group = if mode == "CHALLENGE" {
                challenge_group(&base).unwrap_or(base)
            } else {
                base
            };
            let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
            let reroll_count = if free_reroll_available(unlocked.as_ref(), player) {
                1
            } else {
                0
            };
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "DICE",
                "content": dice_event_content(
                    pkg,
                    theme,
                    now,
                    seq,
                    current,
                    detail,
                    &group,
                    true,
                    reroll_count,
                    Vec::new(),
                    pool_config.as_ref(),
                ),
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        _ => {}
    }
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", &next_zone.to_string()], truth)?;
    }
    player["state"] = json!(next_state);
    Ok(LeaveAdvance {
        map_changed: true,
        next_state,
        events,
    })
}

/// 场景选项结算（/rlv2/selectChoice，切片 182）。
///
/// 官方语义（89 组抓包重建，见 tmp/s183/NOTES.md）：消费当前 SCENE 事件
/// （GAME_INIT_SUPPORT 开局支援走同一端点），按选项发奖并决定后续 pending：
/// - LEAVE：非层终点 → WAIT_MOVE；层终点 → 进下一层 + 主题入口事件（rogue_3 PREDICT、
///   rogue_2 DICE 理智检定，其余 WAIT_MOVE）；
/// - NEXT/TRADE/TRADE_PROB 等带 NextSceneId → 链式 SCENE（只出终结选项）；
/// - WISH → DICE（预 roll 奖励进 result.reward）+ 链式 SCENE；
/// - EXPEDITION → EXPEDITION + 原 SCENE（复用原事件 index）；
/// - FuncIconId=battle → BATTLE {state:0}；
/// - TELEPORT/JUMP：本切片未支持（400，特区地图未生成）。
///
/// WEAK：迷雾揭示/邻接补 stage/费用扣除（描述 lose>）/任务奖励/独立场景链不做。
pub fn select_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: &str,
) -> Result<SelectChoiceOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pool_config = active_pool_config(state, &theme)?;
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = pending.iter().position(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("SCENE") | Some("GAME_INIT_SUPPORT")
        )
    }) else {
        return Err(RuleError::bad_request("当前没有待处理的场景选项"));
    };
    let event = pending[pos].clone();
    let event_type = event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let event_index = event
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // 普通场景把 scene 放在 content.scene；开局支援事件是 content.initSupport.scene。
    let scene = match event_type.as_str() {
        "GAME_INIT_SUPPORT" => event
            .get("content")
            .and_then(|content| content.get("initSupport"))
            .and_then(|support| support.get("scene")),
        _ => event
            .get("content")
            .and_then(|content| content.get("scene")),
    };
    let Some(scene) = scene else {
        return Err(RuleError::bad_request("当前场景事件内容缺失"));
    };
    let Some(choices) = scene.get("choices").and_then(Value::as_object) else {
        return Err(RuleError::bad_request("当前场景没有可选选项"));
    };
    let Some(value) = choices.get(choice).and_then(Value::as_i64) else {
        return Err(RuleError::bad_request(format!("场景选项不存在：{choice}")));
    };
    if value == 0 {
        return Err(RuleError::bad_request("该场景选项当前不可选择"));
    }
    let Some(data) = find_choice(&detail, choice) else {
        return Err(RuleError::bad_request(format!("未知的场景选项：{choice}")));
    };
    if matches!(data.ty, CHOICE_TELEPORT | CHOICE_JUMP | CHOICE_JUMP_PROB) {
        return Err(RuleError::bad_request(
            "传送/时空类场景选项暂未支持（WEAK，见 tmp/s183/NOTES.md）",
        ));
    }
    let is_wish = matches!(data.ty, CHOICE_WISH | CHOICE_WISH_ALL);
    let mut current = current;
    let mut player = player;
    let inventory_before = current.get("inventory").cloned();
    let mut items: Vec<Value> = Vec::new();
    let mut dice_rewards: Vec<Value> = Vec::new();
    let mut additional_rewards: Vec<Value> = scene
        .get("choiceAdditional")
        .and_then(|additional| additional.get(choice))
        .and_then(|choice_rewards| choice_rewards.get("rewards"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if is_wish {
        dice_rewards = std::mem::take(&mut additional_rewards);
    } else {
        if let Some((item_id, count)) = choice_deterministic_item(&theme, &detail, &data) {
            let item = json!({ "id": item_id, "type": "ITEM", "count": count });
            grant_choice_item(
                state,
                pkg,
                &theme,
                &detail,
                &mut player,
                &mut current,
                item,
                now,
                &mut items,
            )?;
        } else if event_type == "GAME_INIT_SUPPORT" && data.func_icon.ends_with("_unknown") {
            // 开局支援的「随机收藏品」：内容包没有支援选项奖励池（WEAK）。
            let pool = item_pool(&detail, &theme, "relic");
            if !pool.is_empty() {
                let mut rng = SeededRng::new(seed(now, &theme, &format!("support|{choice}")));
                let pick = rng_below(&mut rng, pool.len());
                let item = json!({
                    "id": pool[pick.min(pool.len() - 1)],
                    "type": "ITEM",
                    "count": 1,
                });
                grant_choice_item(
                    state,
                    pkg,
                    &theme,
                    &detail,
                    &mut player,
                    &mut current,
                    item,
                    now,
                    &mut items,
                )?;
            }
        }
        for reward in additional_rewards {
            if reward.get("type").and_then(Value::as_str) != Some("ITEM") {
                continue;
            }
            grant_choice_item(
                state,
                pkg,
                &theme,
                &detail,
                &mut player,
                &mut current,
                reward,
                now,
                &mut items,
            )?;
        }
    }
    let mut map_changed = false;
    let mut next_state = "WAIT_MOVE";
    let mut events: Vec<Value> = Vec::new();
    match data.ty {
        CHOICE_LEAVE => {
            // 官方 89 份 selectChoice：层推进发生在当前节点位于本层最后一列时；
            // leaveShop 复用同一 helper，避免两套层末判断漂移。
            let advance = advance_after_node_leave(
                state,
                pkg,
                now,
                &theme,
                &detail,
                &mut current,
                &mut player,
                &event_index,
            )?;
            map_changed = advance.map_changed;
            if map_changed {
                next_state = advance.next_state;
                events = advance.events;
            }
        }
        CHOICE_EXPEDITION | CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL => {
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "EXPEDITION",
                "content": {
                    "expedition": {
                        "_originEventIndex": event_index,
                        "_choiceId": choice,
                    }
                },
            }));
            // 原场景内容原样保留、复用原事件 index（抓包 n=1800/2360）。
            events.push(event.clone());
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_WISH | CHOICE_WISH_ALL => {
            let group = group_for_choice(pkg, &theme, choice)
                .unwrap_or_else(|| "rogue_2_dicegroup_8".to_string());
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "DICE",
                "content": dice_event_content(
                    pkg,
                    &theme,
                    now,
                    seq,
                    &current,
                    &detail,
                    &group,
                    false,
                    0,
                    dice_rewards,
                    pool_config.as_ref(),
                ),
            }));
            events.push(chain_scene_event(&detail, &data.next_scene, seq + 1));
            set_event_seq(state, seq + 2)?;
            next_state = "PENDING";
        }
        _ => {
            if data.func_icon == "battle" {
                let seq = next_event_index(state)?;
                events.push(json!({
                    "index": format!("e_{seq}"),
                    "type": "BATTLE",
                    "content": { "battle": { "state": 0 } },
                }));
                set_event_seq(state, seq + 1)?;
                next_state = "PENDING";
            } else if !data.next_scene.is_empty() {
                let seq = next_event_index(state)?;
                events.push(chain_scene_event(&detail, &data.next_scene, seq));
                set_event_seq(state, seq + 1)?;
                next_state = "PENDING";
            }
        }
    }
    // 开局支援选项只是 INIT 序列中的一步：清掉 SUPPORT 事件后仍停在 INIT（官方 n=1654/2054）。
    if event_type == "GAME_INIT_SUPPORT" {
        next_state = "INIT";
    }
    // 发奖可能在 pending 头部插入 RECRUIT（gain_recruit_ticket），按事件 index 精确移除旧场景。
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(pos) = pending
        .iter()
        .position(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        pending.remove(pos);
    }
    pending.extend(events);
    player["state"] = json!(next_state);
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    if map_changed {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    // 场景结算后按 visited ∪ [cursor_x, cursor_x+vision) 刷新迷雾（官方 1723）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, &mut refreshed)?;
        if let Some(map) = refreshed.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    Ok(SelectChoiceOutcome { items })
}

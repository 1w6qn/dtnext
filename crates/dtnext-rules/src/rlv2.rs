//! 集成战略 V2（/rlv2/*）开局链：createGame / giveUpGame / chooseInitialRelic /
//! chooseInitialRecruitSet（切片 172）。
//!
//! 证据优先级（本文件所有取舍都按这个顺序）：
//! 1. 官服抓包 D:/develop/DoctorateTs/reference/tmp/rlv2_*.json：线上键名与形状以抓包为准；
//! 2. 2.7.71 真实存档 D:/develop/DoctorateTs/data/user/databases/1.json 的 rlv2 分区：
//!    NONE 空态与 outer 各节形状以存档为准（抓包比存档老一版，缺 hpShowState/expeditionDetails）；
//! 3. 参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike（game-init.ts / events.ts /
//!    status.ts / inventory.ts / modules/*.ts）与 docs/research/rlv2-slice1-behavior.md；
//! 4. 内容包 roguelike_topic_table 是主题数值的唯一权威来源：Init 行、BandRef、RecruitGrps /
//!    RecruitTickets、Modules.ModuleConsts 一律现读，禁止写死主题常量
//!    （参考实现的 band_length 常量已被内容包证明过时，见 tmp/rlv2/slice1-data.md 第 4.1 节）。
//!
//! 切片 172 只落「开局前四步」。finishEvent 需要按主题生成 zone1 地图（官方按主题 adapter
//! 排布节点，抓包与参考实现在 map.zones 键上还有 1000+ 与层号的分歧），留待切片 173；
//! 本模块产出的 current 形状即为切片 173 的起点。
//!
//! 已知偏差（都在这里一次说清，别在别处再猜）：
//! - 不叠加科技树 outbuff / 难度灯火：property 只用 Init 行原值（官服抓包 hp7/capacity7/gold21
//!   与 san70、dice count 3 都是 veteran 账号的科技树+难度结果），本实现给基础值 san100、
//!   dice 数由 DicePredefines 决定。
//! - 生成随机（SUPPORT 选项、随机招募组、band 变体）用 now+theme+select 的确定性种子，
//!   WAL 重放同一个 now 复算一致，随机结果不进 payload。
//! - monthTeam / challenge / activity 等「玩到才出现」的 outer 节不预建（官方存档里
//!   rogue_5/rogue_6 也确实没有 monthTeam）。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::char_growth::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use crate::workshop_synth::{SeededRng, WorkshopRng};
use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";
/// 傀影与猩红孤钻的结局键不带主题数字（ro_ending_1），其余主题 ro<N>_ending_1。
const ROGUE1_ENDING: &str = "ro_ending_1";

/// createGame 请求（契约 RoguelikeTopicCreateGameRequest）。
pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
}

/// 放弃对局的结果：无对局时官方回 200 result=1（不是 400）。
pub enum GiveUpOutcome {
    Cleared,
    NoRun,
}

/// 内容包 Relics 条目里的一个 buff：Key 是效果名，Blackboard 是键值对表。
struct RelicBuff {
    key: String,
    entries: Vec<(String, Option<f64>, Option<String>)>,
}

impl RelicBuff {
    fn num(&self, key: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, num, _)| *num)
    }

    fn text(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, _, text)| text.clone())
    }
}

/// 内容包里 band 升级组的一行（BandRef）。
#[derive(Clone)]
struct BandRefRow {
    band_level: i64,
    normal_band_id: String,
}

/// createGame：整体覆盖 current 八节，随后生成开局 pending 事件链；返回 pushMessage 列表。
pub fn create_game(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    args: &CreateGameArgs,
) -> Result<Vec<Value>, RuleError> {
    let theme = args.theme.as_str();
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let requested_mode = normalize_mode_name(args.mode.as_str())
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略模式：{}", args.mode)))?;
    // CHALLENGE（深入探索）只有该主题登记了专属 init 行时才保留模式；否则归一为 NORMAL
    // （参考实现 game-init.ts 同口径：rogue_6 没有 CHALLENGE 行）。
    let mut mode = requested_mode;
    if mode == "CHALLENGE"
        && find_init_row(
            &detail,
            mode,
            args.mode_grade,
            args.predefined_id.as_deref(),
        )
        .is_none()
    {
        mode = "NORMAL";
    }
    let Some(init) = find_init_row(
        &detail,
        mode,
        args.mode_grade,
        args.predefined_id.as_deref(),
    ) else {
        return Err(RuleError::bad_request(format!(
            "未知集成战略难度：{}/{}",
            args.mode, args.mode_grade
        )));
    };
    // property.level/exp 官方 create 不重置（跨局沿用），覆盖前先取旧值。
    let previous = state.get(&["rlv2", "current", "player", "property"]);
    ensure_outer_theme(state, pkg, theme, &detail, &init)?;

    // 官方 createGame 会把 outer.record.last 刷成本次开局时间（抓包 outer 的 record 就是
    // 唯一的「必带」节之一）。
    state.set_value(&["rlv2", "outer", theme, "record", "last"], json!(now))?;
    let record = state
        .get(&["rlv2", "outer", theme, "record"])
        .unwrap_or(Value::Null);
    let support = has_reached_zone3(&record);
    let legacy: Vec<String> = record
        .get("legacy")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let gift_items = init_gift_items(pkg, theme, &legacy);
    let explore_tool_items = challenge_explore_tool_items(&detail, &mode);

    let mut total_step = 3i64;
    if !gift_items.is_empty() {
        total_step += 1;
    }
    if support {
        total_step += 1;
    }
    if explore_tool_items.is_some() {
        total_step += 1;
    }
    let mut pending: Vec<Value> = Vec::new();
    let mut step = 1i64;
    pending.push(pending_event(
        "GAME_INIT_RELIC",
        step,
        json!({
            "initRelic": {
                "step": [step, total_step],
                "items": init_relic_items(state, theme, &detail, &init),
            }
        }),
    ));
    step += 1;
    if !gift_items.is_empty() {
        pending.push(pending_event(
            "GAME_INIT_GIFT",
            step,
            json!({ "initGift": { "step": [step, total_step], "items": gift_items } }),
        ));
        step += 1;
    }
    if support {
        pending.push(pending_event(
            "GAME_INIT_SUPPORT",
            step,
            json!({
                "initSupport": {
                    "step": [step, total_step],
                    "scene": {
                        "id": startbuff_scene(theme),
                        "choices": startbuff_choices(pkg, theme, &detail, now),
                    }
                }
            }),
        ));
        step += 1;
    }
    pending.push(pending_event(
        "GAME_INIT_RECRUIT_SET",
        step,
        json!({
            "initRecruitSet": {
                "step": [step, total_step],
                "option": vec_strings(&init, "InitialRecruitGroup"),
            }
        }),
    ));
    step += 1;
    pending.push(pending_event(
        "GAME_INIT_RECRUIT",
        step,
        json!({
            "initRecruit": {
                "step": [step, total_step],
                "tickets": [],
                "showChar": [],
                "team": null,
            }
        }),
    ));
    step += 1;
    if let Some(items) = explore_tool_items {
        pending.push(pending_event(
            "GAME_INIT_EXPLORE_TOOL",
            step,
            json!({
                "initExploreTool": {
                    "step": [step, total_step],
                    "items": items,
                }
            }),
        ));
    }

    let player = json!({
        "state": "INIT",
        "property": init_property(&init, previous.as_ref()),
        "cursor": { "zone": 0, "position": null },
        "trace": [],
        "pending": pending,
        "status": { "bankPut": 0 },
        "toEnding": default_ending(theme),
        "chgEnding": false,
        "hpShowState": "NORMAL",
    });

    let mut game = Map::new();
    game.insert("mode".into(), json!(mode));
    game.insert(
        "predefined".into(),
        match args.predefined_id.as_deref() {
            Some(id) if !id.is_empty() => json!(id),
            _ => Value::Null,
        },
    );
    game.insert("theme".into(), json!(theme));
    // 官方抓包 outer 只有 support（该账号 legacy 为空）；legacy 非空才写，避免伪造历史。
    let outer_game = if legacy.is_empty() {
        json!({ "support": support })
    } else {
        json!({ "support": support, "legacy": legacy })
    };
    game.insert("outer".into(), outer_game);
    game.insert("start".into(), json!(now));
    game.insert("modeGrade".into(), json!(args.mode_grade));
    game.insert(
        "equivalentGrade".into(),
        json!(equivalent_grade(&detail, mode, args.mode_grade)),
    );
    if let Some(activity) = args.activity_id.as_deref().filter(|a| !a.is_empty()) {
        game.insert("activity".into(), json!(activity));
    }

    // 外 buff 解锁表（P5：初始掷骰次数叠加 display_dice_point）。
    let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
    let current = json!({
        "player": player,
        "map": { "zones": {} },
        "troop": {
            "chars": {},
            "expedition": [],
            "expeditionDetails": {},
            "expeditionReturn": null,
            "hasExpeditionReturn": false,
        },
        "inventory": {
            "relic": {},
            "recruit": {},
            "trap": null,
            "consumable": {},
            "exploreTool": {},
        },
        "game": Value::Object(game),
        "buff": { "tmpHP": 0, "capsule": null, "squadBuff": [] },
        "record": { "brief": null },
        "module": module_state(
            pkg,
            theme,
            mode,
            args.mode_grade,
            args.predefined_id.as_deref(),
            unlocked.as_ref(),
        ),
    });
    let initial_events = pending.len() as i64;
    state.set_value(&["rlv2", "current"], current)?;
    // 新局重新生成迷雾真相，清掉上一局残留（dnExt 不随 current 覆盖）。
    clear_rlv2_truth(state)?;
    // 结算摘要用的局内运行计数（dnExt.rlv2.run.*）随新局清零。
    crate::ext::ext_remove(state, &["rlv2", "run"])?;
    // pending e_N 是全局事件计数：新局从开局事件数开始（官服 e_6 即 6 个开局事件之后的第一个）。
    set_event_seq(state, initial_events)?;

    // 官方 createGame 不写 pinned（pinned 只在客户端换主题时置位），这里不动它。
    let mut pushes = Vec::new();
    // 黑流树海（rogue_6）createGame 官方必带 rlv2ScrapLimit（参考实现 game-init.ts 同口径）。
    if theme == "rogue_6" {
        pushes.push(json!({ "path": "rlv2ScrapLimit", "payload": {} }));
    }
    Ok(pushes)
}

/// 选择开局分队（GAME_INIT_RELIC 事件）。无 pending / 非法 select 时静默 no-op
/// （官方：chooseInitialRelic 非法 select 不报错）。
pub fn choose_initial_relic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(event_index) = pending
        .iter()
        .position(|e| e.get("type").and_then(Value::as_str) == Some("GAME_INIT_RELIC"))
    else {
        return Ok(());
    };
    let Some(relic) = pending[event_index]
        .get("content")
        .and_then(|c| c.get("initRelic"))
        .and_then(|c| c.get("items"))
        .and_then(|items| items.get(select))
    else {
        return Ok(());
    };
    let relic_id = relic
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if relic_id.is_empty() {
        return Ok(());
    }
    let count = relic.get("count").and_then(Value::as_i64).unwrap_or(1);
    // 岁影回音（rogue_5_band_23）实际授予 ^bandId_\d+$ 组合变体之一；内容包里有变体才替换。
    let granted_id = pick_band_grant(pkg, &theme, &relic_id, now, select);

    let mut inventory = state
        .get(&["rlv2", "current", "inventory"])
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut relic_map = inventory
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relic_map.keys(), "r_", 0);
    relic_map.insert(
        index.clone(),
        json!({ "index": index, "id": granted_id, "count": count, "ts": now }),
    );
    if let Some(obj) = inventory.as_object_mut() {
        obj.insert("relic".into(), Value::Object(relic_map));
    }

    // 分队效果里能直接落 current 的三类：set_dice / level_limitation_up / immediate_reward。
    // recruit_cost、upgrade_cost、battle_extra_reward 等属对局内 buff 注册表（切片 173+）。
    let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
    let mut module = state
        .get(&["rlv2", "current", "module"])
        .unwrap_or_else(|| json!({}));
    if let Some(buffs) = relic_buffs(pkg, &theme, &granted_id) {
        for buff in buffs {
            match buff.key.as_str() {
                "set_dice" => {
                    if let Some(id) = buff.text("id") {
                        let mut dice = module
                            .get("dice")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        dice.insert("id".into(), json!(id));
                        if !dice.contains_key("count") {
                            dice.insert("count".into(), json!(1));
                        }
                        if let Some(obj) = module.as_object_mut() {
                            obj.insert("dice".into(), Value::Object(dice));
                        }
                    }
                }
                "level_limitation_up" => {
                    // 内容包 blackboard 键是 up（不是 delta）。
                    let up = buff.num("up").unwrap_or(0.0) as i64;
                    let cur = property
                        .get("maxLevel")
                        .and_then(Value::as_i64)
                        .unwrap_or(10);
                    if let Some(obj) = property.as_object_mut() {
                        obj.insert("maxLevel".into(), json!(cur + up));
                    }
                }
                "immediate_reward" => {
                    let (Some(id), Some(amount)) = (buff.text("id"), buff.num("count")) else {
                        continue;
                    };
                    if id.ends_with("_vision") {
                        // 抗干扰指数（分队开局 vision=3，官方 1045/1651 抓包）。
                        let max = vision_max(pkg, &theme);
                        let value = vision_value(&module) + amount as i64;
                        set_vision_value(&mut module, value, max);
                    } else {
                        apply_resource_gain(&mut property, &id, amount as i64);
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(obj) = player.as_object_mut() {
        obj.insert("property".into(), property);
        let rest: Vec<Value> = pending
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != event_index)
            .map(|(_, e)| e.clone())
            .collect();
        obj.insert("pending".into(), Value::Array(rest));
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    state.set_value(&["rlv2", "current", "module"], module)?;
    Ok(())
}

/// 选择开局招募组合（GAME_INIT_RECRUIT_SET）→ 发 3 张职业招募券。
///
/// 官方顺序：先校验有对局（无局 400 RLV2_NO_ACTIVE_GAME），再判断 RECRUIT pending 不存在
/// 或 tickets 非空时幂等返回；成功时删除 RECRUIT_SET 事件、按 select 发券，
/// 最后把券 index 写回 GAME_INIT_RECRUIT 的 tickets。
pub fn choose_initial_recruit_set(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(game_mode) = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(recruit_index) = pending
        .iter()
        .position(|e| e.get("type").and_then(Value::as_str) == Some("GAME_INIT_RECRUIT"))
    else {
        return Ok(());
    };
    let tickets_empty = pending[recruit_index]
        .get("content")
        .and_then(|c| c.get("initRecruit"))
        .and_then(|c| c.get("tickets"))
        .and_then(Value::as_array)
        .map(|t| t.is_empty())
        .unwrap_or(false);
    if !tickets_empty {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let picked = pick_recruit_tickets(pkg, &theme, &detail, select, &game_mode, now);

    let mut inventory = state
        .get(&["rlv2", "current", "inventory"])
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut recruit_map = inventory
        .get("recruit")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut tickets = Vec::new();
    for ticket in &picked {
        let index = next_slot_index(recruit_map.keys(), "t_", 1);
        recruit_map.insert(
            index.clone(),
            json!({
                "index": index,
                "id": ticket,
                "state": 0,
                "list": [],
                "result": null,
                "ts": now,
                "from": "initial",
                "mustExtra": 0,
                "needAssist": true,
            }),
        );
        tickets.push(json!(index));
    }
    if let Some(obj) = inventory.as_object_mut() {
        obj.insert("recruit".into(), Value::Object(recruit_map));
    }

    if let Some(obj) = player.as_object_mut() {
        let mut rest: Vec<Value> = Vec::new();
        for (i, e) in pending.iter().enumerate() {
            if i == recruit_index {
                let mut event = e.clone();
                if let Some(init) = event
                    .get_mut("content")
                    .and_then(|c| c.get_mut("initRecruit"))
                    .and_then(Value::as_object_mut)
                {
                    init.insert("tickets".into(), Value::Array(tickets.clone()));
                }
                rest.push(event);
            } else if e.get("type").and_then(Value::as_str) != Some("GAME_INIT_RECRUIT_SET") {
                rest.push(e.clone());
            }
        }
        obj.insert("pending".into(), Value::Array(rest));
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(())
}

/// 选择深入调查开局探索工具（GAME_INIT_EXPLORE_TOOL）。
///
/// `select` 是 pending `initExploreTool.items` 的字典键；选项快照是权威来源，
/// 选择时不重读内容包、不推进 eventSeq。无对局/无 pending/非法键均静默 no-op。
pub fn choose_initial_explore_tool(
    state: &mut PlayerState,
    now: i64,
    select: &str,
) -> Result<bool, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Ok(false);
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(position) = pending.iter().position(|event| {
        event.get("type").and_then(Value::as_str) == Some("GAME_INIT_EXPLORE_TOOL")
    }) else {
        return Ok(false);
    };
    let Some((item_id, count)) = pending[position]
        .get("content")
        .and_then(|content| content.get("initExploreTool"))
        .and_then(|event| event.get("items"))
        .and_then(Value::as_object)
        .and_then(|items| items.get(select))
        .and_then(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
            Some((id, count))
        })
    else {
        return Ok(false);
    };
    pending.remove(position);
    player["pending"] = Value::Array(pending);
    player["state"] = json!("WAIT_MOVE");
    current["player"] = player.clone();
    add_explore_tool(&mut current, &item_id, count, now);
    state.set_value(&["rlv2", "current", "player"], player)?;
    if let Some(inventory) = current.get("inventory").cloned() {
        state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    }
    Ok(true)
}

/// 放弃当前对局（切片 186 阶段 2）：写 current.record.brief + GAME_SETTLE pending。
///
/// 官方抓包（rlv2_giveUpGame_response262.json）：响应 delta 是 current.player（state=PENDING、
/// pending 只剩一条 GAME_SETTLE）+ current.record={brief}；GAME_SETTLE.content =
/// {success:0,result:{brief,record},detailStr,popReport:false}。放弃不直接清 current，
/// 由随后的 /rlv2/gameSettle 消费这个 pending（阶段 1 的 game_settle 已实现）。
/// 无对局（无 current.game）时保持旧语义 NoRun（不写档、shard 不写 WAL）。
pub fn give_up_game(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<GiveUpOutcome, RuleError> {
    if current_theme(state).is_none() {
        return Ok(GiveUpOutcome::NoRun);
    }
    let summary = crate::rlv2_settle::build_summary(state, pkg, now, 0)?;
    let detail_str = crate::rlv2_settle::build_detail_str(
        state,
        &summary.theme,
        &summary.brief,
        &summary.record,
    );
    let event_index = next_event_index(state)?;
    let event = json!({
        "index": format!("e_{event_index}"),
        "type": "GAME_SETTLE",
        "content": {
            "success": 0,
            "result": { "brief": summary.brief.clone(), "record": summary.record },
            "detailStr": detail_str,
            "popReport": false,
        }
    });
    state.set_value(&["rlv2", "current", "player", "pending"], json!([event]))?;
    state.set_value(&["rlv2", "current", "player", "state"], json!("PENDING"))?;
    state.set_value(
        &["rlv2", "current", "record"],
        json!({ "brief": summary.brief }),
    )?;
    Ok(GiveUpOutcome::Cleared)
}

/// `/rlv2/setPinned`：设置或取消全局置顶主题。
///
/// `id=null`/空串取消置顶并写 JSON null；非空 id 必须是内容包已登记主题。
/// 该字段位于 `rlv2.pinned`，不依赖当前对局，也不修改 current/outer。
pub fn set_pinned(
    state: &mut PlayerState,
    pkg: &Package,
    id: Option<&str>,
) -> Result<bool, RuleError> {
    let target = match id {
        None | Some("") => Value::Null,
        Some(theme) => {
            if pkg.record(RLV2_TABLE, RLV2_DETAILS, theme).is_none() {
                return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
            }
            json!(theme)
        }
    };
    let before = state.get(&["rlv2", "pinned"]).unwrap_or(Value::Null);
    if before == target {
        return Ok(false);
    }
    state.set_value(&["rlv2", "pinned"], target)?;
    Ok(true)
}

/// 进入第 1 层（/rlv2/finishEvent，切片 175）。
///
/// 状态机（tmp/rlv2/zone1-captures.md §5）：
/// - 无 current.game → 400「当前没有进行中的集成战略对局」；
/// - state 已不是 INIT（已进层）→ 400（官方没有重复调用抓包，本仓选择拒绝，见 tmp/s177/NOTES.md）；
/// - pending 队首为 GAME_INIT_MODE_RELIC（HARD/CHALLENGE 提前调用）→ 只弹出该条，state 保持 INIT，
///   不生成地图、不改 cursor/trace；
/// - 其余：清空 pending，cursor={zone:1,position:null}，trace=[]，写 map.zones；
///   rogue_1/2 → WAIT_MOVE；rogue_3 → PENDING + PREDICT {predict:{}}。
///
/// 地图 seed 由 (now, theme, modeGrade) 的 FNV-1a 派生：实时与 WAL 重放（record.ts 作 now）复算一致。
pub fn finish_event(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if player.get("state").and_then(Value::as_str) != Some("INIT") {
        return Err(RuleError::bad_request("集成战略对局已进入地图"));
    }
    let pending: Vec<Value> = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mode_relic = pending
        .first()
        .and_then(|event| event.get("type"))
        .and_then(Value::as_str)
        == Some("GAME_INIT_MODE_RELIC");
    if mode_relic {
        let rest = pending.into_iter().skip(1).collect::<Vec<_>>();
        player["pending"] = Value::Array(rest);
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(());
    }
    let consumed = pending.len() as i64;
    let event_seq = crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]).unwrap_or(consumed);
    let mode_grade = state
        .get(&["rlv2", "current", "game", "modeGrade"])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    let map_seed = seed(now, theme.as_str(), &mode_grade.to_string());
    let (generated, truth) =
        crate::rlv2_map::generate_zone_with_truth(pkg, theme.as_str(), 1, map_seed)?;
    let mut map = state
        .get(&["rlv2", "current", "map"])
        .unwrap_or_else(|| json!({ "zones": {} }));
    if map.get("zones").and_then(Value::as_object).is_none() {
        map["zones"] = json!({});
    }
    merge_generated_zones(&mut map, &generated);
    // 迷雾主题：难度 >=12 进层先 -1，再按新 vision 揭示入口列（官方 1671 grade15→vision2 仅 x0）。
    let mut module = state
        .get(&["rlv2", "current", "module"])
        .unwrap_or_else(|| json!({}));
    if truth.is_some() {
        apply_zone_vision_penalty(state, pkg, theme.as_str(), 1, &mut module);
        crate::ext::ext_set(
            state,
            &["rlv2", "truth", "1"],
            truth.clone().unwrap_or(Value::Null),
        )?;
        reveal_entry_layer(state, "1", &mut map, vision_value(&module))?;
    }
    let (next_state, next_pending, next_seq) = if theme == "rogue_3" {
        (
            "PENDING",
            vec![json!({
                "index": format!("e_{event_seq}"),
                "type": "PREDICT",
                "content": { "predict": {} }
            })],
            event_seq + 1,
        )
    } else {
        ("WAIT_MOVE", Vec::new(), event_seq)
    };
    player["state"] = json!(next_state);
    player["cursor"] = json!({ "zone": 1, "position": null });
    player["trace"] = json!([]);
    player["pending"] = Value::Array(next_pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    state.set_value(&["rlv2", "current", "module"], module)?;
    set_event_seq(state, next_seq)?;
    Ok(())
}

/// 确认预测（/rlv2/confirmPredict，切片 176）。
///
/// 官方 15 份抓包：请求恒空体，响应只有 `playerDataDelta`，`modified.rlv2.current` 只含
/// `player`/`record`/`map`；状态从 `PENDING` + `pending=[PREDICT]` 变为 `WAIT_MOVE` + `pending=[]`，
/// 其余 player 字段不变。本实现只写 `current.player`（record/map 与进层时相同，属上下文节）。
pub fn confirm_predict(state: &mut PlayerState) -> Result<(), RuleError> {
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    // 真实档无对局时 current.player.state == "NONE"（其余 player 字段是默认值），
    // 因此「有没有对局」只能看 state，不能只看 current.player 是否存在。
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("PREDICT"))
    else {
        return Err(RuleError::bad_request("当前没有待确认的预测"));
    };
    pending.remove(pos);
    player["pending"] = Value::Array(pending);
    player["state"] = json!("WAIT_MOVE");
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

/// `/rlv2/readEndingChange`：确认玩家已看过结局变化提示。
///
/// 官方抓包（2025-01-20T09-51-25-506Z）请求为空，响应只写 current.player：
/// `chgEnding=true → false`、`state=WAIT_MOVE`，pending/cursor/trace 均不变。
pub fn read_ending_change(state: &mut PlayerState) -> Result<bool, RuleError> {
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut changed = false;
    if player.get("chgEnding") != Some(&json!(false)) {
        player["chgEnding"] = json!(false);
        changed = true;
    }
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        player["state"] = json!("WAIT_MOVE");
        changed = true;
    }
    if changed {
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    Ok(changed)
}

/// `/rlv2/confirmZoneReward`：消费区域奖励展示通知。
///
/// 官方抓包里 `zoneReward` 是在物品已经入包后的纯展示队列；确认接口不发奖、
/// 不动 inventory/outer，只删除 `player.zoneReward[itemType]` 并把 state 回
/// `WAIT_MOVE`。响应通过 `deleted` 路径让客户端真正移除旧键。
pub fn confirm_zone_reward(state: &mut PlayerState, item_type: &str) -> Result<bool, RuleError> {
    if item_type.is_empty() {
        return Err(RuleError::bad_request("区域奖励类型不能为空"));
    }
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let Some(player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }

    let mut changed = false;
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        changed |= state.set_value(&["rlv2", "current", "player", "state"], json!("WAIT_MOVE"))?;
    }
    let reward_path = ["rlv2", "current", "player", "zoneReward", item_type];
    if state.contains(&reward_path) {
        changed |= state.remove_value_with_delta(&reward_path)?;
    }
    Ok(changed)
}

/// 内容包 `rollNodeData.groups` 的节点类型名 → 客户端位标志。
fn roll_node_type(name: &str) -> Option<i64> {
    Some(match name {
        "BATTLE_NORMAL" => 1,
        "BATTLE_ELITE" => 2,
        "BATTLE_BOSS" => 4,
        "SHOP" => 8,
        "REST" => 16,
        "INCIDENT" => 32,
        "TREASURE" => 64,
        "ENTERTAINMENT" => 128,
        "UNKNOWN" => 256,
        "WISH" => 512,
        "SACRIFICE" => 1_024,
        "EXPEDITION" => 2_048,
        "BATTLE_SHOP" => 4_096,
        "PORTAL" => 8_192,
        "MISSION" => 16_384,
        "STORY" => 32_768,
        "STORY_HIDDEN" => 65_536,
        "ALCHEMY" => 131_072,
        "DUEL" => 262_144,
        "STASHED_RECRUIT" => 524_288,
        "SPECIAL_ZONE" => 1_048_576,
        "SCRAP_SHOP" => 2_097_152,
        "DOOR" => 4_194_304,
        "FINAL" => 8_388_608,
        "EVACUATE" => 16_777_216,
        "EMPLOY" => 33_554_432,
        "LIGHT" => 67_108_864,
        "BATTLE_SAVAGE" => 134_217_728,
        "EMPTY" => 268_435_456,
        _ => return None,
    })
}

/// 从当前 zone 的内容包刷新组中选一个与旧类型不同的可生成节点。
fn pick_roll_node_type(
    detail: &Record<'_>,
    zone_id: &str,
    current_type: i64,
    rng: &mut SeededRng,
) -> Option<i64> {
    let groups = detail
        .table("rollNodeData")?
        .table(zone_id)?
        .table("groups")?;
    // rogue_4 PRTS：险路恶敌/去伪存真不可刷新生成；兴致盎然/命运所指也不会因刷新生成。
    let blocked = [4, 128, 32_768, 65_536, 131_072];
    let names = [
        "BATTLE_NORMAL",
        "BATTLE_ELITE",
        "BATTLE_BOSS",
        "SHOP",
        "REST",
        "INCIDENT",
        "TREASURE",
        "ENTERTAINMENT",
        "UNKNOWN",
        "WISH",
        "SACRIFICE",
        "EXPEDITION",
        "BATTLE_SHOP",
        "PORTAL",
        "MISSION",
        "STORY",
        "STORY_HIDDEN",
        "ALCHEMY",
        "DUEL",
        "STASHED_RECRUIT",
        "SPECIAL_ZONE",
        "SCRAP_SHOP",
        "DOOR",
        "FINAL",
        "EVACUATE",
        "EMPLOY",
        "LIGHT",
        "BATTLE_SAVAGE",
        "EMPTY",
    ];
    let mut candidates = Vec::new();
    for name in names {
        let Some(ty) = roll_node_type(name) else {
            continue;
        };
        if ty == current_type || blocked.contains(&ty) || groups.table(name).is_none() {
            continue;
        }
        candidates.push(ty);
    }
    if candidates.is_empty() && current_type != 1 {
        candidates.push(1);
    }
    if candidates.is_empty() {
        return None;
    }
    Some(candidates[rng_below(rng, candidates.len())])
}

/// 重掷后的战斗关卡：内容包 Stages 顺序是唯一池来源。
fn reroll_stage(detail: &Record<'_>, zone: i64, ty: i64, rng: &mut SeededRng) -> Option<String> {
    let prefix = match ty {
        1 => format!("ro4_n_{zone}_"),
        2 => format!("ro4_e_{zone}_"),
        _ => return None,
    };
    let mut pool = Vec::new();
    let stages = detail.list("Stages")?;
    for i in 0..stages.len() {
        let Some(stage) = stages.table(i).and_then(|row| row.str("Key")) else {
            continue;
        };
        if stage.starts_with(&prefix) {
            pool.push(stage.to_string());
        }
    }
    if pool.is_empty() {
        None
    } else {
        Some(pool[rng_below(rng, pool.len())].clone())
    }
}

/// `/rlv2/rerollNode`：rogue_4「变化」节点的保守完整语义。
///
/// 官方存档确认刷新字段为 `{usedCount,count,cost}`；内容包 `rollNodeData` 给出
/// 当前 zone 的可生成类型，`GameConst.refreshNodeItemId` 给出消耗。当前只开放
/// rogue_4 标准地图 zone：严格校验后扣构想、`usedCount+1`、换型并重选战斗 stage。
/// 没有官方 reroll 响应抓包，权重/buff 与其它主题仍标 WEAK。
pub fn reroll_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    node_index: &str,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if theme != "rogue_4" || node_index.is_empty() {
        return Ok(false);
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Ok(false);
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(player) = current.get("player") else {
        return Ok(false);
    };
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE")
        || player
            .get("pending")
            .and_then(Value::as_array)
            .is_some_and(|pending| !pending.is_empty())
    {
        return Ok(false);
    }
    let Some(zone) = player.pointer("/cursor/zone").and_then(Value::as_i64) else {
        return Ok(false);
    };
    let Some(zones) = current.pointer("/map/zones").and_then(Value::as_object) else {
        return Ok(false);
    };
    let Some((zone_key, map_zone)) = zones.iter().find(|(key, value)| {
        key.as_str() == zone.to_string() || value.get("index").and_then(Value::as_i64) == Some(zone)
    }) else {
        return Ok(false);
    };
    let Some(zone_id) = map_zone.get("id").and_then(Value::as_str) else {
        return Ok(false);
    };
    let Some(mut node) = map_zone.pointer(&format!("/nodes/{node_index}")).cloned() else {
        return Ok(false);
    };
    let Some(current_type) = node.get("type").and_then(Value::as_i64) else {
        return Ok(false);
    };
    if matches!(current_type, 4 | 131_072) {
        return Ok(false);
    }
    let Some(refresh) = node.get("refresh").and_then(Value::as_object) else {
        return Ok(false);
    };
    let used_count = refresh
        .get("usedCount")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let raw_count = refresh.get("count").and_then(Value::as_i64).unwrap_or(1);
    // 参考实现地图曾用 99 作为生成器占位；官方 rogue_4 基础次数为 1。
    let max_count = if raw_count >= 90 { 1 } else { raw_count.max(0) };
    if used_count >= max_count {
        return Ok(false);
    }
    let cost = refresh
        .get("cost")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let cost_item_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("refreshNodeItemId"))
        .unwrap_or_default()
        .to_string();
    if cost > 0 && cost_item_id.is_empty() {
        return Ok(false);
    }

    // 先规划成本；任一资源不足都在写状态前失败。
    let mut fragment_slots = Vec::new();
    let mut consumable_debit = 0i64;
    if cost > 0 {
        let fragments = current
            .pointer("/module/fragment/fragments")
            .and_then(Value::as_object);
        let mut slots: Vec<String> = fragments
            .map(|map| {
                map.iter()
                    .filter(|(_, row)| {
                        row.get("id").and_then(Value::as_str) == Some(cost_item_id.as_str())
                            && row.get("used").and_then(Value::as_bool) != Some(true)
                    })
                    .map(|(slot, _)| slot.clone())
                    .collect()
            })
            .unwrap_or_default();
        slots.sort();
        fragment_slots.extend(slots.into_iter().take(cost as usize));
        let remain = cost.saturating_sub(fragment_slots.len() as i64);
        if remain > 0 {
            let have = current
                .pointer(&format!("/inventory/consumable/{cost_item_id}"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if have < remain {
                return Ok(false);
            }
            consumable_debit = remain;
        }
    }

    let mut rng = SeededRng::new(seed(
        now,
        &theme,
        &format!("reroll-node|{zone_id}|{node_index}|{used_count}"),
    ));
    let Some(mut next_type) = pick_roll_node_type(&detail, zone_id, current_type, &mut rng) else {
        return Ok(false);
    };
    let mut next_stage = reroll_stage(&detail, zone, next_type, &mut rng);
    if matches!(next_type, 1 | 2) && next_stage.is_none() && current_type != 1 {
        next_type = 1;
        next_stage = reroll_stage(&detail, zone, next_type, &mut rng);
    }
    if matches!(next_type, 1 | 2) && next_stage.is_none() {
        return Ok(false);
    }
    if let Some(object) = node.as_object_mut() {
        object.insert("type".into(), json!(next_type));
        if let Some(stage) = next_stage {
            object.insert("stage".into(), json!(stage));
        } else {
            object.remove("stage");
        }
        let refresh = object
            .entry("refresh".to_string())
            .or_insert_with(|| json!({}));
        if let Some(refresh) = refresh.as_object_mut() {
            refresh.insert("usedCount".into(), json!(used_count + 1));
        }
    }

    state.set_value(
        &[
            "rlv2", "current", "map", "zones", zone_key, "nodes", node_index,
        ],
        node,
    )?;
    for slot in &fragment_slots {
        state.set_value(
            &[
                "rlv2",
                "current",
                "module",
                "fragment",
                "fragments",
                slot,
                "used",
            ],
            json!(true),
        )?;
    }
    if consumable_debit > 0 {
        let path = [
            "rlv2",
            "current",
            "inventory",
            "consumable",
            cost_item_id.as_str(),
        ];
        let have = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, (have - consumable_debit).max(0))?;
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// 移动开战与战斗结算（切片 177）
// ---------------------------------------------------------------------------

/// 一场战斗的权威结果：battleFinish 请求里的 data（AES 战报）解密后得到。
#[derive(Debug, Clone, Copy)]
pub struct BattleOutcome {
    pub complete_state: i64,
    pub kill_cnt: i64,
    pub interrupt: bool,
    pub give_up: bool,
}

impl BattleOutcome {
    fn perfect(&self) -> bool {
        self.complete_state == 3
    }

    fn victory(&self) -> bool {
        self.complete_state >= 2
    }
}

/// 战斗结算后的走向（供 shard 记录日志/审计）。
#[derive(Debug, Clone, Copy)]
pub struct BattleFinishOutcome {
    pub victory: bool,
    pub final_battle: bool,
}

/// 内容包 PlayerLevelTable 的一行（达到该级所需经验与该级效果）。
struct LevelRow {
    level: i64,
    exp: i64,
    population_up: i64,
    squad_capacity_up: i64,
    max_hp_up: i64,
}

/// 移动到目标节点并开战（/rlv2/moveAndBattleStart，切片 177）。
///
/// 官方口径（docs/research/rlv2-combat-loop.md §2.1）：
/// - to 是权威输入：按坐标找当前层节点，取节点 stage 为实际关卡；
/// - 响应顶层额外回 battleId，目标节点补 fts=now；
/// - cursor=to、trace 追加一条、state=PENDING，pending 前插 BATTLE；
/// - 请求里的 stageId/squad 官方参考实现不消费，本实现同样忽略（WEAK：官服是否校验未知）。
pub fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    to: &Value,
) -> Result<String, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        return Err(RuleError::bad_request("当前不处于可移动状态"));
    }
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !pending.is_empty() {
        return Err(RuleError::bad_request("当前还有未处理的事件"));
    }
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if zone <= 0 {
        return Err(RuleError::bad_request("当前不在地图层"));
    }
    let (Some(x), Some(y)) = (
        to.get("x").and_then(Value::as_i64),
        to.get("y").and_then(Value::as_i64),
    ) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let Some(mut map) = state.get(&["rlv2", "current", "map"]) else {
        return Err(RuleError::bad_request("当前没有地图"));
    };
    let zone_key = zone.to_string();
    let node_index = {
        let nodes = map
            .get("zones")
            .and_then(|zones| zones.get(&zone_key))
            .and_then(|z| z.get("nodes"))
            .and_then(Value::as_object)
            .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
        nodes
            .iter()
            .find(|(_, node)| {
                node.get("pos")
                    .and_then(|pos| pos.get("x"))
                    .and_then(Value::as_i64)
                    == Some(x)
                    && node
                        .get("pos")
                        .and_then(|pos| pos.get("y"))
                        .and_then(Value::as_i64)
                        == Some(y)
            })
            .map(|(index, _)| index.clone())
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?
    };
    let (public_type, public_stage, visibility) = {
        let node = map
            .get("zones")
            .and_then(|zones| zones.get(&zone_key))
            .and_then(|z| z.get("nodes"))
            .and_then(|nodes| nodes.get(&node_index))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
        (
            node.get("type").and_then(Value::as_i64).unwrap_or(0),
            node.get("stage")
                .and_then(Value::as_str)
                .map(str::to_string),
            node.get("visibility").and_then(Value::as_i64),
        )
    };
    // 迷雾节点（type=256）以服务端私有 shadow 的真实类型/关卡为准，不信任公开字段。
    let truth = truth_node(state, &zone_key, &node_index);
    let (node_type, truth_stage) = match &truth {
        Some((ty, stage)) => (*ty, stage.clone()),
        None => (public_type, None),
    };
    // 战斗节点：官方事件位标志 BATTLE_NORMAL=1 / BATTLE_ELITE=2 / BATTLE_BOSS=4。
    let is_battle =
        node_type & 0b111 != 0 || public_type & 0b111 != 0 || visibility == Some(HIDE_BATTLE);
    if !is_battle {
        return Err(RuleError::bad_request("目标节点不是战斗节点"));
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let stage_id = match public_stage.or(truth_stage) {
        Some(stage) => stage,
        None => {
            let ty = if node_type & 0b111 != 0 {
                node_type
            } else {
                public_type
            };
            if ty & 0b111 == 0 {
                return Err(RuleError::bad_request("迷雾节点缺少关卡信息，请先进入该层"));
            }
            pick_battle_stage(&detail, &theme, zone, x, y, ty, now)?
        }
    };
    // 邻接校验与锁路扣费（1703：key 边扣 vision，不扣 consumable）。
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let from = player
        .get("cursor")
        .and_then(|cursor| cursor.get("position"))
        .cloned()
        .unwrap_or(Value::Null);
    let nodes_ref = map
        .get("zones")
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|z| z.get("nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
    let entry_x = nodes_ref.values().filter_map(node_pos_x).min().unwrap_or(0);
    let key_edge = check_reachable(nodes_ref, &from, x, y, entry_x)?;
    let key_spend = if key_edge {
        spend_route_key(pkg, &theme, &detail, &mut current)?
    } else {
        None
    };
    if let Some(spend) = &key_spend {
        match spend {
            RouteKeySpend::Vision => {
                if let Some(module) = current.get("module").cloned() {
                    state.set_value(&["rlv2", "current", "module"], module)?;
                }
            }
            RouteKeySpend::Consumable => {
                if let Some(inventory) = current.get("inventory").cloned() {
                    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
                }
            }
        }
    }
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    {
        let node = map
            .get_mut("zones")
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|z| z.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(&node_index))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
        node["stage"] = json!(stage_id);
        node["fts"] = json!(now);
        if node.get("visibility").is_some() {
            node["visibility"] = json!(0);
        }
        if node_type & 0b111 != 0 {
            node["type"] = json!(node_type);
        }
    }
    // moveAndBattleStart 揭示目标列与紧邻的下一列（官方 1675/1689/1703）。
    recompute_fog(state, &zone_key, &mut map, &[x, x + 1])?;
    let event_index = next_event_index(state)?;
    let sanity = state
        .get(&["rlv2", "current", "module", "san", "sanity"])
        .and_then(|value| value.as_i64())
        .unwrap_or(100);
    let mut trace = player
        .get("trace")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let to = json!({ "x": x, "y": y });
    trace.push(json!({ "zone": zone, "position": to }));
    player["state"] = json!("PENDING");
    player["cursor"] = json!({ "zone": zone, "position": to });
    player["trace"] = Value::Array(trace);
    player["pending"] = json!([{
        "index": format!("e_{event_index}"),
        "type": "BATTLE",
        "content": { "battle": {
            "state": 1,
            "chestCnt": 0,
            "goldTrapCnt": 0,
            "diceRoll": [1],
            "boxInfo": {},
            "tmpChar": [],
            "sanity": sanity,
            "unKeepBuff": [],
        } }
    }]);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId": battle_id,
            "stage": stage_id,
            "zone": zone,
            "position": { "x": x, "y": y },
            "node": node_index,
            "ts": now,
        }),
    )?;
    Ok(battle_id)
}

// ---------------------------------------------------------------------------
// 移动与落点事件（切片 181）
// ---------------------------------------------------------------------------

/// 内容包 RoguelikeEventType 的节点类型（与 rlv2_map.rs 的常量保持一致）。
const EV_SHOP: i64 = 8;
const EV_REST: i64 = 16;
const EV_WISH: i64 = 512;
const EV_SACRIFICE: i64 = 1_024;
const EV_EXPEDITION: i64 = 2_048;
const EV_BATTLE_SHOP: i64 = 4_096;
const EV_PORTAL: i64 = 8_192;
const EV_STORY: i64 = 32_768;
const EV_STORY_HIDDEN: i64 = 65_536;

/// 普通移动（/rlv2/moveTo，切片 181）。
///
/// 官方口径（docs/research/rlv2-move-scene.md §1）：
/// - 只有 WAIT_MOVE 且 pending 为空时客户端才发；响应是标准 delta，只写
///   `rlv2.current.player` 与 `rlv2.current.map`；
/// - 同层推进：to 必须在当前节点 next 内；key=true 的竖边要扣
///   gameConst.UnlockRouteItemId × UnlockRouteItemCount（不足拒绝）；新层入口
///   （cursor.position=null）只能选该层最小 x 列（抓包主题为 x=0）；
/// - 落点节点补 fts（首次）与 visibility=0，cursor=to、trace 追加、state=PENDING，
///   事件序号用服务端私有的全局计数器（ext rlv2.eventSeq，WAL 重放一致）；
/// - 战斗节点不能走 moveTo（客户端会走 /rlv2/moveAndBattleStart），这里显式 400；
/// - 落点事件只有两种形状：BATTLE_SHOP（商店）与 SCENE（其余事件）。
///
/// 确定性：场景/商店的随机全部由 (now, theme, type, event_index) 派生，WAL 重放用
/// record.ts 作 now 复算一致；pending 全文随状态落盘，不依赖重放时的内容包顺序。
pub fn move_to(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    to: &Value,
) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    {
        let Some(player) = current.get("player") else {
            return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
        };
        if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
            return Err(RuleError::bad_request("当前不处于可移动状态"));
        }
        let busy = player
            .get("pending")
            .and_then(Value::as_array)
            .map(|pending| !pending.is_empty())
            .unwrap_or(false);
        if busy {
            return Err(RuleError::bad_request("当前还有未处理的事件"));
        }
    }
    let (zone, from) = {
        let Some(cursor) = current
            .get("player")
            .and_then(|player| player.get("cursor"))
        else {
            return Err(RuleError::bad_request("当前不在地图层"));
        };
        let zone = cursor.get("zone").and_then(Value::as_i64).unwrap_or(0);
        if zone <= 0 {
            return Err(RuleError::bad_request("当前不在地图层"));
        }
        (zone, cursor.get("position").cloned().unwrap_or(Value::Null))
    };
    let (Some(x), Some(y)) = (
        to.get("x").and_then(Value::as_i64),
        to.get("y").and_then(Value::as_i64),
    ) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前层地图不存在"))?;
    // 新层入口列：题目生成的层起点列（抓包主题恒为 x=0；rogue_6 固定模板起点在非 0 列）。
    let entry_x = nodes
        .iter()
        .filter_map(|(_, node)| {
            node.get("pos")
                .and_then(|pos| pos.get("x"))
                .and_then(Value::as_i64)
        })
        .min()
        .unwrap_or(0);
    let node_index = nodes
        .iter()
        .find(|(_, node)| node_position_is(node, x, y))
        .map(|(index, _)| index.clone())
        .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
    let target = nodes
        .get(&node_index)
        .cloned()
        .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
    // 迷雾节点以服务端私有 shadow 的真实类型判定（公开 type=256 无信息量）。
    let truth = truth_node(state, &zone_key, &node_index);
    let public_type = target.get("type").and_then(Value::as_i64).unwrap_or(0);
    let node_type = truth.as_ref().map(|(ty, _)| *ty).unwrap_or(public_type);
    let hidden_battle = target.get("visibility").and_then(Value::as_i64) == Some(HIDE_BATTLE);
    if node_type & 0b111 != 0 || public_type & 0b111 != 0 || hidden_battle {
        return Err(RuleError::bad_request(
            "目标节点需要开战，请使用 /rlv2/moveAndBattleStart",
        ));
    }
    // 同层邻接（position=null 是新层入口：只允许入口列）。
    let key_edge = check_reachable(nodes, &from, x, y, entry_x)?;
    // 锁路扣费（rogue_3 的钥匙是抗干扰指数本身，官方 1703）。
    let key_spend = if key_edge {
        spend_route_key(pkg, &theme, &detail, &mut current)?
    } else {
        None
    };
    // 落点事件（BATTLE_SHOP / SCENE）。银行档位从 outer[theme].bank.reward 读。
    let event_index = next_event_index(state)?;
    let reward_keys = state
        .get(&["rlv2", "outer", &theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let event = if node_type == EV_BATTLE_SHOP || node_type == EV_SHOP {
        let shop = build_shop_content(
            &detail,
            &theme,
            zone,
            &target,
            &reward_keys,
            now,
            event_index,
            0,
        );
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE_SHOP",
            "content": { "battleShop": shop },
        })
    } else {
        let scene = build_scene_content(&detail, &theme, node_type, now, event_index)?;
        json!({
            "index": format!("e_{event_index}"),
            "type": "SCENE",
            "content": { "scene": scene },
        })
    };
    {
        let Some(player) = current.get_mut("player") else {
            return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
        };
        let mut trace = player
            .get("trace")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let to = json!({ "x": x, "y": y });
        trace.push(json!({ "zone": zone, "position": to }));
        player["state"] = json!("PENDING");
        player["cursor"] = json!({ "zone": zone, "position": to });
        player["trace"] = Value::Array(trace);
        player["pending"] = json!([event]);
    }
    {
        let node = current
            .get_mut("map")
            .and_then(|map| map.get_mut("zones"))
            .and_then(|zones| zones.get_mut(&zone_key))
            .and_then(|zone| zone.get_mut("nodes"))
            .and_then(|nodes| nodes.get_mut(node_index.as_str()))
            .ok_or_else(|| RuleError::bad_request("目标节点不存在"))?;
        if node.get("fts").is_none() {
            node["fts"] = json!(now);
        }
        // 只有带迷雾的主题（节点本来就序列化 visibility）才在落点揭示为可见；
        // rogue_1/2/4/5 的节点没有 visibility 字段，官方存档里也不会因移动新增。
        if node.get("visibility").is_some() {
            node["visibility"] = json!(0);
            node["type"] = json!(node_type);
        }
    }
    // moveTo 只额外揭示目标列（官方 1719/1725），不点亮下一列。
    {
        let mut map = current
            .get("map")
            .cloned()
            .ok_or_else(|| RuleError::bad_request("当前没有地图"))?;
        recompute_fog(state, &zone_key, &mut map, &[x])?;
        current["map"] = map;
    }
    // 官方 delta 只带被改动的 current 分区（player/map，锁路时再加 inventory），
    // 逐个路径写回；整块写 current 会让 delta 带出全部 8 个分区。
    let player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    let map = current
        .get("map")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前没有地图"))?;
    state.set_value(&["rlv2", "current", "map"], map)?;
    if let Some(spend) = &key_spend {
        match spend {
            RouteKeySpend::Vision => {
                if let Some(module) = current.get("module").cloned() {
                    state.set_value(&["rlv2", "current", "module"], module)?;
                }
            }
            RouteKeySpend::Consumable => {
                if let Some(inventory) = current.get("inventory").cloned() {
                    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
                }
            }
        }
    }
    Ok(())
}

/// 节点 pos 是否等于 (x,y)。
fn node_position_is(node: &Value, x: i64, y: i64) -> bool {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
        == Some(x)
        && node
            .get("pos")
            .and_then(|pos| pos.get("y"))
            .and_then(Value::as_i64)
            == Some(y)
}

/// 校验 to 是否从 from 可达；返回该边是否 key 边（新层入口只允许入口列）。
fn check_reachable(
    nodes: &Map<String, Value>,
    from: &Value,
    x: i64,
    y: i64,
    entry_x: i64,
) -> Result<bool, RuleError> {
    match from {
        Value::Object(position) => {
            let (Some(cx), Some(cy)) = (
                position.get("x").and_then(Value::as_i64),
                position.get("y").and_then(Value::as_i64),
            ) else {
                return Err(RuleError::bad_request("当前位置无效"));
            };
            if cx == x && cy == y {
                return Err(RuleError::bad_request("已经在该节点"));
            }
            let current_node = nodes
                .values()
                .find(|node| node_position_is(node, cx, cy))
                .ok_or_else(|| RuleError::bad_request("当前节点不存在"))?;
            let next = current_node
                .get("next")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for edge in &next {
                if edge.get("x").and_then(Value::as_i64) == Some(x)
                    && edge.get("y").and_then(Value::as_i64) == Some(y)
                {
                    return Ok(edge.get("key").and_then(Value::as_bool).unwrap_or(false));
                }
            }
            Err(RuleError::bad_request("目标节点不可达"))
        }
        _ => {
            if x != entry_x {
                return Err(RuleError::bad_request("新层入口只能选择第一列节点"));
            }
            Ok(false)
        }
    }
}

/// 内容包 Choices 的一行（选场景子集/预 roll 奖励用）。
struct ChoiceRow {
    id: String,
    ty: i64,
    func_icon: String,
    locked: String,
}

/// 读内容包 Choices 全表（保持内容包顺序）。
fn detail_choices(detail: &Record<'_>) -> Vec<ChoiceRow> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Choices") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(id) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let func_icon = value
            .table("DisplayData")
            .and_then(|display| display.str("FuncIconId"))
            .unwrap_or_default()
            .to_string();
        out.push(ChoiceRow {
            id: id.to_string(),
            ty: value.i64("Type").unwrap_or(0),
            func_icon,
            locked: value.str("LockedCoverDesc").unwrap_or_default().to_string(),
        });
    }
    out
}

/// 主题序号（"rogue_3" -> 3）。
fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

/// 内容包 Items 里按类别筛 id 池（保持内容包顺序）。
fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Items") else {
        return out;
    };
    let prefix = format!("{theme}_");
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let ty = value.i64("Type").unwrap_or(0);
        let rarity = value.i64("Rarity").unwrap_or(0);
        let matched = match kind {
            "relic" => {
                ty == 9 && rarity >= 2 && key.starts_with(&prefix) && !key.contains("_boss_")
            }
            "totem" => ty == 25,
            "ticket" => ty == 7,
            "tool" => ty == 13,
            "vision" => ty == 28,
            "fragment" => ty == 33,
            "boss_relic" => ty == 9 && key.contains("_boss_"),
            _ => false,
        };
        if matched {
            out.push(key.to_string());
        }
    }
    out
}

/// 可进入的场景池：先按主题前缀过滤，再按节点类型挑事件族；未知类型用通用事件池。
fn scene_pool(detail: &Record<'_>, theme: &str, node_type: i64) -> Vec<String> {
    let mut all = Vec::new();
    let mut themed = Vec::new();
    let short = format!("scene_ro{}_", theme_number(theme));
    let Some(list) = detail.list("ChoiceScenes") else {
        return all;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if !key.ends_with("_enter") {
            continue;
        }
        all.push(key.to_string());
        if key.starts_with(&short) {
            themed.push(key.to_string());
        }
    }
    // rogue_1 的场景 id 没有 ro1 段，只能退回该主题的全部 enter 场景。
    let base = if themed.is_empty() {
        all.clone()
    } else {
        themed
    };
    let keyword = match node_type {
        EV_REST => Some("rest"),
        EV_WISH => Some("wish"),
        EV_SACRIFICE => Some("sacrifice"),
        EV_PORTAL => Some("portal"),
        EV_EXPEDITION => Some("expedition"),
        EV_STORY | EV_STORY_HIDDEN => Some("story"),
        _ => None,
    };
    if let Some(keyword) = keyword {
        let needle = format!("_{keyword}");
        let hit: Vec<String> = base
            .iter()
            .filter(|scene| scene.contains(&needle))
            .cloned()
            .collect();
        if !hit.is_empty() {
            return hit;
        }
        // rogue_3/4/5 的 wish 对应 chest 家族；3/4/5/6 的 expedition 对应 scout。
        let alt = match keyword {
            "wish" => Some("_chest"),
            "expedition" => Some("_scout"),
            _ => None,
        };
        if let Some(alt) = alt {
            let hit: Vec<String> = base
                .iter()
                .filter(|scene| scene.contains(alt))
                .cloned()
                .collect();
            if !hit.is_empty() {
                return hit;
            }
        }
    }
    let special = [
        "_story",
        "_portal",
        "_sacrifice",
        "_rest",
        "_chest",
        "_wish",
        "_task",
        "_scout",
        "_expedition",
        "_month",
        "_startbuff",
        "_fin",
    ];
    let generic: Vec<String> = base
        .iter()
        .filter(|scene| !special.iter().any(|needle| scene.contains(needle)))
        .cloned()
        .collect();
    if !generic.is_empty() {
        return generic;
    }
    if base.is_empty() {
        all
    } else {
        base
    }
}

/// SCENE 事件内容：按节点类型挑场景族 → 随机场景 → choices 子集 → 预 roll 奖励。
///
/// WEAK（docs/research/rlv2-move-scene.md R1/R2）：内容包没有 scene→choice 映射、
/// 子集权重与节点→场景映射，这里按抓包规律拟合（1~4 项、剔除 LEAVE、locked 项可现 0、
/// 随机奖励类预 roll）。确定性由 (now, theme, event_index) 派生，WAL 重放一致。
fn build_scene_content(
    detail: &Record<'_>,
    theme: &str,
    node_type: i64,
    now: i64,
    event_index: i64,
) -> Result<Value, RuleError> {
    let scenes = scene_pool(detail, theme, node_type);
    if scenes.is_empty() {
        return Err(RuleError::bad_request("该主题没有可用的场景事件"));
    }
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("scene|{node_type}|{event_index}"),
    ));
    let index = rng_below(&mut rng, scenes.len());
    let scene_id = scenes[index.min(scenes.len() - 1)].clone();
    let stem = scene_id
        .strip_prefix("scene_")
        .unwrap_or(&scene_id)
        .strip_suffix("_enter")
        .unwrap_or("")
        .to_string();
    let family_prefix = format!("choice_{stem}_");
    let family: Vec<ChoiceRow> = detail_choices(detail)
        .into_iter()
        .filter(|choice| choice.id.starts_with(&family_prefix) && choice.ty != 1)
        .collect();
    let mut chosen: Vec<usize> = (0..family.len()).collect();
    if !chosen.is_empty() {
        let mut count = 1 + rng_below(&mut rng, family.len().min(4));
        count = count.min(family.len());
        let mut i = chosen.len();
        while i > 1 {
            i -= 1;
            let j = rng_below(&mut rng, i + 1);
            chosen.swap(i, j);
        }
        chosen.truncate(count);
        chosen.sort_unstable();
    }
    let mut choices = Map::new();
    let mut additional = Map::new();
    for take in chosen {
        let Some(choice) = family.get(take) else {
            continue;
        };
        let locked = !choice.locked.is_empty();
        let value = if locked && rng_chance(&mut rng, 0.5) {
            0
        } else {
            1
        };
        choices.insert(choice.id.clone(), json!(value));
        let rewards = if value == 0 {
            Vec::new()
        } else {
            roll_choice_rewards(detail, theme, &stem, choice, now, event_index)
        };
        additional.insert(choice.id.clone(), json!({ "rewards": rewards }));
    }
    Ok(json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
    }))
}

/// choice 的预 roll 奖励：随机奖励类（藏品/图腾）在生成 SCENE 时定格。
///
/// WEAK：内容包没有奖励池映射，按 DisplayData.FuncIconId 归类；ro2 task 场景的
/// MISSION 奖励池（rogue_2_task_*）不在内容包 Items 里，暂不预 roll。
fn roll_choice_rewards(
    detail: &Record<'_>,
    theme: &str,
    stem: &str,
    choice: &ChoiceRow,
    now: i64,
    event_index: i64,
) -> Vec<Value> {
    if stem.contains("task") {
        return Vec::new();
    }
    let kind = match choice.func_icon.as_str() {
        "relic" => "relic",
        "unknown" => "totem",
        _ => return Vec::new(),
    };
    let mut pool = item_pool(detail, theme, kind);
    if pool.is_empty() && kind == "totem" {
        pool = item_pool(detail, theme, "relic");
    }
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("reward|{event_index}|{}", choice.id),
    ));
    let index = rng_below(&mut rng, pool.len());
    vec![json!({
        "id": pool[index.min(pool.len() - 1)],
        "type": "ITEM",
        "count": 1,
    })]
}

/// BATTLE_SHOP 事件内容（ShopContent 投影）。
///
/// WEAK：id/withdrawMethod/refreshMethod/折扣触发均无内容包来源（§3），这里按抓包
/// 规律投影：普通层 zone_<layer>_shop、attach 商店 default_shop（半价）、
/// 1 券 + 1 战术道具 + 分层藏品，bank 档位决定 bank/canBattle/showRefresh。
fn build_shop_content(
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    node: &Value,
    reward_keys: &[String],
    now: i64,
    event_index: i64,
    refresh_generation: i64,
) -> Value {
    let has = |key: &str| reward_keys.iter().any(|reward| reward == key);
    let attached = node
        .get("attach")
        .and_then(Value::as_array)
        .map(|attach| !attach.is_empty())
        .unwrap_or(false);
    let id = if attached {
        String::from("default_shop")
    } else {
        format!("zone_{zone}_shop")
    };
    // 半价店按主题抓包（docs/research/rlv2-shop-data.md §3.3/§3.4）：
    // r3 = default_shop/zone_6_shop，r4 = zone_6_shop；r2 不按店半价，由每件的 rd 决定；
    // r1 没有抓包，沿用旧口径（default_shop 半价）并标 WEAK。
    let theme_no = theme_number(theme);
    let half = match theme_no {
        2 => false,
        3 => id == "default_shop" || id == "zone_6_shop",
        4 => id == "zone_6_shop",
        _ => id == "default_shop",
    };
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("shop|{zone}|{event_index}|{refresh_generation}"),
    ));
    let mut specs: Vec<(String, i64)> = Vec::new();
    take_shop_item(detail, theme, "ticket", 4, &mut rng, &mut specs);
    take_shop_item(detail, theme, "relic", 8, &mut rng, &mut specs);
    take_shop_item(detail, theme, "tool", 8, &mut rng, &mut specs);
    take_shop_item(detail, theme, "relic", 8, &mut rng, &mut specs);
    take_shop_item(detail, theme, "relic", 12, &mut rng, &mut specs);
    if theme_no == 3 {
        take_shop_item(detail, theme, "relic", 16, &mut rng, &mut specs);
    }
    if has("bank_reward_4") {
        take_shop_item(detail, theme, "vision", 12, &mut rng, &mut specs);
        take_shop_item(detail, theme, "totem", 8, &mut rng, &mut specs);
    }
    if has("bank_reward_2") {
        take_shop_item(detail, theme, "boss_relic", 1, &mut rng, &mut specs);
    }
    for reward in ["bank_reward_3", "bank_reward_5"] {
        if has(reward) {
            take_shop_item(detail, theme, "relic", 8, &mut rng, &mut specs);
        }
    }
    // 抓包商品数：r4 zone_1_shop 9、其余 r4 店 10；r3 半价店 9、普通店 6-7。
    // 内容包没有货架槽位表，只能按店 id 补齐藏品候选（WEAK：类型分布未取证）。
    let target_goods = match theme_no {
        3 if half => 9,
        3 => 6 + rng_below(&mut rng, 2),
        4 if id == "zone_1_shop" => 9,
        4 => 10,
        _ => specs.len(),
    };
    while specs.len() < target_goods {
        take_shop_item(detail, theme, "relic", 8, &mut rng, &mut specs);
    }
    let goods: Vec<Value> = specs
        .iter()
        .enumerate()
        .map(|(index, (item_id, cost))| {
            let base = *cost;
            // 折扣比例（priceCount = ceil(origCost * ratio)）：
            // - r2：按件 rd ∈ {0.4, 1, 1.5}（抓包 141 条里 14/111/13 条；0 只出现在全零清空快照）；
            // - r3/r4：半价店 ratio=0.5，其余 1；
            // - 其余主题（含 r1）：沿用旧口径 half → 0.5。
            let ratio = if theme_no == 2 {
                r2_price_ratio(&mut rng)
            } else if half {
                0.5
            } else {
                1.0
            };
            let price = ((base as f64) * ratio).ceil() as i64;
            let display = if theme_no == 2 { ratio != 1.0 } else { half };
            // _retainDiscount 的口径（抓包）：
            // - r2：写 rd 本身；
            // - r3/r4：无论全价/半价都写 1，折扣由 displayPriceChg 表达（§7.2#3）；
            // - r1（无抓包）：半价店写 0.5，其余 1。
            let retain = if theme_no == 2 {
                if ratio == 1.0 {
                    json!(1)
                } else {
                    json!(ratio)
                }
            } else if theme_no == 3 || theme_no == 4 {
                json!(1)
            } else if half {
                json!(0.5)
            } else {
                json!(1)
            };
            json!({
                "index": index.to_string(),
                "itemId": item_id,
                "count": 1,
                "priceId": format!("{theme}_gold"),
                "priceCount": price,
                "origCost": base,
                "displayPriceChg": display,
                "_retainDiscount": retain,
            })
        })
        .collect();
    // r4 回收列表：原始抓包每个商店都有 recycleGoods（f_1..f_N、fragment 池、price=origCost=1/2、
    // 无折扣、count=1；长度按店 5-12）。内容包没有回收价表，价格 1/2 与条数按抓包分布拟合（WEAK）。
    let recycle: Vec<Value> = if theme_no == 4 {
        let pool = item_pool(detail, theme, "fragment");
        if pool.is_empty() {
            Vec::new()
        } else {
            let count = match id.as_str() {
                "zone_6_shop" => 7 + rng_below(&mut rng, 2),
                "default_shop" => 8 + rng_below(&mut rng, 5),
                _ => 5 + rng_below(&mut rng, 4),
            };
            (0..count)
                .map(|index| {
                    let pick = rng_below(&mut rng, pool.len());
                    let item_id = pool[pick.min(pool.len() - 1)].clone();
                    let price = if rng_chance(&mut rng, 0.29) { 2 } else { 1 };
                    json!({
                        "index": format!("f_{}", index + 1),
                        "itemId": item_id,
                        "priceId": format!("{theme}_gold"),
                        "priceCount": price,
                        "origCost": price,
                        "displayPriceChg": false,
                        "count": 1,
                    })
                })
                .collect()
        }
    } else {
        Vec::new()
    };
    let open = has("bank_reward_1") || has("bank_reward_2") || has("bank_reward_3");
    let can_withdraw = open && has("bank_reward_1");
    let can_battle = has("bank_reward_2");
    let refresh_cnt = if has("bank_reward_5") { 1 } else { 0 };
    let withdraw_method = if theme_no == 2 { "exchange" } else { "fee_add" };
    let refresh_method = if theme_no == 2 { "dice" } else { "direct" };
    let mut bank = json!({
        "open": open,
        "canPut": open,
        "canWithdraw": can_withdraw,
        "withdraw": 0,
        "cost": if theme_no == 2 { 0 } else { 1 },
    });
    // r4 抓包 bank 多一个 withdrawLimit=20（44/44 快照）；其它主题无抓包，不输出。
    if theme_no == 4 {
        bank["withdrawLimit"] = json!(20);
    }
    let mut shop = json!({
        "bank": bank,
        "id": id,
        "goods": goods,
        "canBattle": can_battle,
        "hasBoss": true,
        "refreshCnt": refresh_cnt,
        "showRefresh": refresh_cnt > 0 || theme_no == 4,
        "withdrawMethod": withdraw_method,
        "refreshMethod": refresh_method,
        "_done": false,
    });
    if theme_no == 4 {
        shop["recycleGoods"] = json!(recycle);
        shop["recycleCount"] = json!(5);
    }
    shop
}

/// 定位 BATTLE_SHOP pending（旧版参考实现的 SHOP 形状也兼容）。
fn find_shop_event(pending: &[Value]) -> Option<usize> {
    pending.iter().position(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE_SHOP") | Some("SHOP")
        )
    })
}

/// 商店战尚未结算时，所有商店/银行动作都必须停在规则层，避免零价拿货或
/// 在 BATTLE_REWARD 期间继续改商店状态。
fn pending_has_battle(pending: &[Value]) -> bool {
    pending.iter().any(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE") | Some("BATTLE_REWARD")
        )
    })
}

/// 商店事件内容键：当前客户端 battleShop，旧参考实现 shop。
fn shop_content_key(event: &Value) -> Option<&'static str> {
    let content = event.get("content")?;
    if content.get("battleShop").is_some() {
        Some("battleShop")
    } else if content.get("shop").is_some() {
        Some("shop")
    } else {
        None
    }
}

/// 商店事件里的 ShopContent 副本。
fn shop_content(event: &Value) -> Option<Value> {
    let key = shop_content_key(event)?;
    event
        .get("content")
        .and_then(|content| content.get(key))
        .cloned()
}

/// 把重建后的 ShopContent 写回同 index 的事件。
fn replace_shop_content(event: &mut Value, shop: Value) {
    if let Some(key) = shop_content_key(event) {
        event["content"][key] = shop;
    }
}

/// select/recycle 里的商品 index。官方字段是字符串，并容忍数字。
fn shop_index(value: &str) -> Option<usize> {
    value.trim().parse::<usize>().ok()
}

/// 商品下标优先按数组位置；旧快照允许 index 字段与位置不一致时按 index 字段兜底。
fn good_position(goods: &[Value], select: &str) -> Option<usize> {
    let wanted = shop_index(select)?;
    if goods
        .get(wanted)
        .and_then(|good| good.get("index"))
        .and_then(Value::as_str)
        .map(|index| shop_index(index) == Some(wanted))
        .unwrap_or(true)
    {
        return Some(wanted);
    }
    goods
        .iter()
        .position(|good| good.get("index").and_then(Value::as_str) == Some(select))
}

/// 商店购买支付：gold/hp 走 player.property，其它 priceId 走 inventory.consumable。
/// 余额不足时返回 false 且不改任何状态（官方静默 no-op）。
fn pay_shop_price(
    player: &mut Value,
    current: &mut Value,
    detail: &Record<'_>,
    theme: &str,
    price_id: &str,
    price_count: i64,
) -> bool {
    if price_count <= 0 {
        return true;
    }
    let game_const = detail.table("GameConst");
    let gold_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("goldItemId"))
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{theme}_gold"));
    let hp_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("hpItemId"))
        .unwrap_or_default()
        .to_string();

    if price_id == gold_id {
        let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) else {
            return false;
        };
        let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
        if gold < price_count {
            return false;
        }
        property.insert("gold".into(), json!(gold - price_count));
        return true;
    }
    if !hp_id.is_empty() && price_id == hp_id {
        let Some(hp) = player
            .get_mut("property")
            .and_then(|property| property.get_mut("hp"))
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        let current_hp = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
        // HP 商店不能把当前生命扣到 0；余额不足同样静默 no-op。
        if current_hp <= price_count {
            return false;
        }
        hp.insert("current".into(), json!(current_hp - price_count));
        return true;
    }

    let Some(inv) = current.get_mut("inventory") else {
        return false;
    };
    let Some(consumable) = inv.get_mut("consumable").and_then(Value::as_object_mut) else {
        return false;
    };
    let have = consumable
        .get(price_id)
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if have < price_count {
        return false;
    }
    consumable.insert(price_id.to_string(), json!(have - price_count));
    true
}

/// 购买一个商店条目：先支付、再售罄、再发货；支付失败时整条 no-op。
fn buy_shop_good(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
    ticket_indexes: &mut Vec<String>,
) -> Result<bool, RuleError> {
    let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let Some(position) = good_position(goods, select) else {
        return Ok(false);
    };
    let good = &goods[position];
    let count = good.get("count").and_then(Value::as_i64).unwrap_or(0);
    if count <= 0 {
        return Ok(false);
    }
    let item_id = good
        .get("itemId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let price_id = good
        .get("priceId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let price_count = good.get("priceCount").and_then(Value::as_i64).unwrap_or(0);
    if item_id.is_empty() || !pay_shop_price(player, current, detail, theme, &price_id, price_count)
    {
        return Ok(false);
    }
    if let Some(good) = goods.get_mut(position).and_then(Value::as_object_mut) {
        good.insert("count".into(), json!(count - 1));
    }

    let kind = roguelike_item_type(pkg, detail, &item_id).unwrap_or_else(|| "NONE".into());
    let is_ticket = kind == "RECRUIT_TICKET"
        || kind == "UPGRADE_TICKET"
        || (kind == "CUSTOM_TICKET" && item_id.ends_with("_candle"));
    if is_ticket {
        let index = add_recruit_ticket_entry(current, &item_id, now);
        ticket_indexes.push(index);
    } else if kind == "ACTIVE_TOOL" {
        add_active_tool(current, &item_id, now);
    } else if kind == "EXPLORE_TOOL" {
        add_explore_tool(current, &item_id, 1, now);
    } else if kind == "FRAGMENT" && theme_number(theme) == 4 {
        add_shop_fragment(current, theme, &item_id, now);
    } else {
        let item = json!({ "id": item_id, "type": "ITEM", "count": 1 });
        grant_reward_item(state, pkg, theme, detail, player, current, &item, now)?;
    }
    crate::rlv2_settle::run_counter_add(state, &["shopBuy"], 1);
    Ok(true)
}

/// 回收店里的一次报价：移除对应 recycleGoods 条目、金币入账、recycleCount--。
fn recycle_shop_good(
    state: &mut PlayerState,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    shop: &mut Value,
    recycle: &str,
) -> bool {
    let Some(list) = shop.get_mut("recycleGoods").and_then(Value::as_array_mut) else {
        return false;
    };
    let Some(position) = list
        .iter()
        .position(|good| good.get("index").and_then(Value::as_str) == Some(recycle))
    else {
        return false;
    };
    let good = list[position].clone();
    let count = good.get("count").and_then(Value::as_i64).unwrap_or(0);
    if count <= 0 {
        return false;
    }
    let price = good.get("priceCount").and_then(Value::as_i64).unwrap_or(0);
    let price_id = good
        .get("priceId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let gold_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("goldItemId").map(str::to_string))
        .unwrap_or_else(|| format!("{theme}_gold"));
    if price_id != gold_id {
        return false;
    }
    if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
        let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
        property.insert("gold".into(), json!(gold.saturating_add(price)));
    } else {
        return false;
    }
    list.remove(position);
    if let Some(recycle_count) = shop.get("recycleCount").and_then(Value::as_i64) {
        shop["recycleCount"] = json!((recycle_count - 1).max(0));
    }
    crate::rlv2_settle::run_counter_add(state, &["shopSell"], 1);
    true
}

/// 基于当前 cursor 节点重建同 index 的 ShopContent（用于 direct refresh / r2 DICE 后换货）。
fn rebuild_shop_for_event(
    state: &mut PlayerState,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    event_index: i64,
    generation: i64,
) -> Option<Value> {
    let player = current.get("player")?;
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)?;
    let (_, node) = cursor_node(current)?;
    let reward_keys = state
        .get(&["rlv2", "outer", theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let mut shop = build_shop_content(
        detail,
        theme,
        zone,
        &node,
        &reward_keys,
        now,
        event_index,
        generation,
    );
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    Some(shop)
}

/// `/rlv2/shopAction` 的统一语义：buy[] → recycle[] → leave。
///
/// 2.7.71 客户端用本入口；2.7.91 的 `buyGoods/leaveShop` 由 shard 适配到同一规则。
/// 返回 false 表示没有可消费商店或购买/回收全部为 no-op。
pub fn shop_action(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if event_index.is_empty() {
        return Err(RuleError::bad_request("商店事件缺少 index"));
    }
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };

    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();
    let map_before = current.get("map").cloned();
    let mut changed = false;
    let mut ticket_indexes = Vec::new();
    for select in buy {
        changed |= buy_shop_good(
            state,
            pkg,
            &theme,
            &detail,
            now,
            &mut player,
            &mut current,
            &mut shop,
            select,
            &mut ticket_indexes,
        )?;
    }
    for recycle_index in recycle {
        changed |= recycle_shop_good(
            state,
            &theme,
            &detail,
            &mut player,
            &mut shop,
            recycle_index,
        );
    }
    if !changed && !leave {
        return Ok(false);
    }

    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    if leave {
        pending.retain(|event| {
            event.get("index").and_then(Value::as_str) != Some(event_index.as_str())
        });
        changed = true;
    }
    player["pending"] = Value::Array(pending);
    player["state"] = json!(if leave { "WAIT_MOVE" } else { "PENDING" });

    let mut map_changed = false;
    if leave {
        let still_pending = player
            .get("pending")
            .and_then(Value::as_array)
            .map(|pending| !pending.is_empty())
            .unwrap_or(false);
        if !still_pending {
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
            if advance.map_changed {
                let mut pending = player
                    .get("pending")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                pending.extend(advance.events);
                player["pending"] = Value::Array(pending);
                player["state"] = json!(advance.next_state);
            }
        }
    }

    current["player"] = player.clone();
    // 激活商店招募券：先把已扣费/已售罄的玩家与背包写入，再复用 activeRecruitTicket
    // 的候选生成逻辑；每个券只插入一个 RECRUIT pending。
    if !ticket_indexes.is_empty() {
        state.set_value(&["rlv2", "current", "player"], player.clone())?;
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
        for ticket_index in ticket_indexes {
            active_recruit_ticket(state, pkg, now, &ticket_index)?;
        }
        current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
        player = current
            .get("player")
            .cloned()
            .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
        map_changed |= current.get("map") != map_before.as_ref();
    }

    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    if map_changed || current.get("map") != map_before.as_ref() {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    Ok(changed)
}

/// 2.7.91 兼容：`buyGoods {select,leave}` → 统一 shopAction。
pub fn buy_goods(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    shop_action(state, pkg, now, select, &[], leave)
}

/// `/rlv2/leaveShop`：空 request，清商店并按层末规则推进。
pub fn leave_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    shop_action(state, pkg, now, &[], &[], true)
}

/// `/rlv2/refreshShop`：r2 先扣骰子并生成 DICE（延迟换货），其余主题直接换货。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index_text = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(event_index) = event_index_text
        .strip_prefix("e_")
        .and_then(|value| value.parse::<i64>().ok())
    else {
        return Err(RuleError::bad_request("商店事件缺少 index"));
    };
    let Some(shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    let refresh_cnt = shop.get("refreshCnt").and_then(Value::as_i64).unwrap_or(0);
    if refresh_cnt <= 0 {
        return Ok(false);
    }
    let method = shop
        .get("refreshMethod")
        .and_then(Value::as_str)
        .unwrap_or("direct");
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();

    if method == "dice" {
        let dice_count = current
            .get("module")
            .and_then(|module| module.get("dice"))
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if dice_count <= 0 {
            return Ok(false);
        }
        let module = current
            .get_mut("module")
            .ok_or_else(|| RuleError::bad_request("骰子模块缺失"))?;
        module["dice"]["count"] = json!(dice_count - 1);
        let san = module
            .get("san")
            .and_then(|san| san.get("sanity"))
            .and_then(Value::as_i64)
            .unwrap_or(100);
        let base =
            sancheck_group(pkg, &theme, san).unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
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
        let seq = next_event_index(state)?;
        let dice_event = json!({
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
                Vec::new(),
            ),
        });
        pending.insert(0, dice_event);
        set_event_seq(state, seq + 1)?;
        player["pending"] = Value::Array(pending);
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
        // 延迟换货标记只存在 dnExt，不污染客户端 current。
        crate::ext::ext_set(
            state,
            &["rlv2", "shopRefresh"],
            json!({ "event": event_index_text, "generation": 1 }),
        )?;
        state.set_value(&["rlv2", "current", "player"], player)?;
        if current.get("module") != module_before.as_ref() {
            if let Some(module) = current.get("module").cloned() {
                state.set_value(&["rlv2", "current", "module"], module)?;
            }
        }
        crate::rlv2_settle::run_counter_add(state, &["shopRefresh"], 1);
        return Ok(true);
    }

    // direct：r3/r4 抓包刷新不扣 gold；r5/r6 若有 shopRefreshCostId，按 1 次消耗。
    let cost_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("shopRefreshCostId"))
        .unwrap_or_default()
        .to_string();
    if !cost_id.is_empty()
        && !pay_shop_price(&mut player, &mut current, &detail, &theme, &cost_id, 1)
    {
        return Ok(false);
    }
    let Some(rebuilt) =
        rebuild_shop_for_event(state, now, &theme, &detail, &current, event_index, 1)
    else {
        return Ok(false);
    };
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index_text.as_str()))
    {
        replace_shop_content(event, rebuilt);
    }
    player["pending"] = Value::Array(pending);
    player["state"] = json!("PENDING");
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    crate::rlv2_settle::run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}

/// `/rlv2/shopBattleStart`：把当前商店切成战后洗劫状态，并在队首排入
/// `BATTLE { state: 0, addExcludeList }`。
///
/// 官服样本要求从 cursor 所在商店节点读取关卡；没有 stage 时保持 no-op，
/// 不在规则层猜关卡。所有校验完成前不得修改 eventSeq、pending 或 dnExt。
pub fn shop_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let _ = pkg;
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Ok(false);
    };
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Ok(false);
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_SHOP"))
    else {
        return Ok(false);
    };
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Ok(false);
    };
    if shop.get("canBattle").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    let Some(goods) = shop.get("goods").and_then(Value::as_array) else {
        return Ok(false);
    };
    let mut add_exclude_list = Vec::with_capacity(goods.len());
    for good in goods {
        let Some(item_id) = good.get("itemId").and_then(Value::as_str) else {
            return Ok(false);
        };
        add_exclude_list.push(item_id.to_string());
    }
    let Some((_zone_key, node_index, zone, x, y, node)) = cursor_node_with_index(&current) else {
        return Ok(false);
    };
    let Some(stage) = node
        .get("stage")
        .and_then(Value::as_str)
        .filter(|stage| !stage.is_empty())
        .map(str::to_string)
    else {
        return Ok(false);
    };
    let node_type = node.get("type").and_then(Value::as_i64).unwrap_or(0);
    if node_type != EV_BATTLE_SHOP && node_type != EV_SHOP {
        return Ok(false);
    }

    let event_index = next_event_index(state)?;
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    if let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) {
        for good in goods {
            good["priceCount"] = json!(0);
            good["_retainDiscount"] = json!(0);
            good["displayPriceChg"] = json!(false);
        }
    }
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    if let Some(bank) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank.insert("open".into(), json!(false));
        bank.insert("canPut".into(), json!(false));
    }
    replace_shop_content(&mut pending[shop_position], shop);
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE",
            "content": { "battle": {
                "state": 0,
                "addExcludeList": add_exclude_list,
            } }
        }),
    );
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId": battle_id,
            "stage": stage,
            "zone": zone,
            "position": { "x": x, "y": y },
            "node": node_index,
            "ts": now,
        }),
    )?;
    Ok(true)
}

/// 内容包 BankRewards 的字段兼容读取（schema 为 PascalCase，旧包可能 camelCase）。
fn bank_reward_field_str(row: &Record<'_>, pascal: &str, camel: &str) -> Option<String> {
    row.str(pascal)
        .or_else(|| row.str(camel))
        .map(str::to_string)
}

fn bank_reward_field_i64(row: &Record<'_>, pascal: &str, camel: &str) -> Option<i64> {
    row.i64(pascal).or_else(|| row.i64(camel))
}

const RLV2_BANK_REWARD_TYPE_ENUM: &str = "enum__Torappu_RoguelikeTopicBankRewardType";

fn bank_reward_type(pkg: &Package, row: &Record<'_>) -> String {
    if let Some(value) = bank_reward_field_str(row, "RewardType", "rewardType") {
        if !value.is_empty() {
            return value;
        }
    }
    bank_reward_field_i64(row, "RewardType", "rewardType")
        .and_then(|value| pkg.enum_name(RLV2_BANK_REWARD_TYPE_ENUM, value))
        .unwrap_or_default()
        .to_string()
}

/// 按显示名从 Items 查找物品 id（银行 UNLOCK_ITEM 的 desc 只有名称）。
fn item_id_by_name(detail: &Record<'_>, name: &str) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let entry = list.table(i)?;
        let value = entry.table("Value")?;
        if value.str("Name") == Some(name) {
            return entry.str("Key").map(str::to_string);
        }
    }
    None
}

/// `/rlv2/bankPut`：每次投入 1 源石锭，累计历史投资并按 BankRewards 解锁。
pub fn bank_put(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mode = current
        .get("game")
        .and_then(|game| game.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if mode == "MONTH_TEAM" {
        return Ok(false);
    }
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    let can_put = shop
        .pointer("/bank/canPut")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let open = shop
        .pointer("/bank/open")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !open || !can_put {
        return Ok(false);
    }
    let gold = player
        .pointer("/property/gold")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if gold < 1 {
        return Ok(false);
    }

    let mut bank = state
        .get(&["rlv2", "outer", theme.as_str(), "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    let bank_max = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("bankMaxGold"))
        .filter(|value| *value > 0)
        .unwrap_or(999);
    let deposited = bank.get("current").and_then(Value::as_i64).unwrap_or(0);
    if deposited >= bank_max {
        return Ok(false);
    }
    let next_current = deposited + 1;
    let total_put = bank.get("totalPut").and_then(Value::as_i64).unwrap_or(0) + 1;
    let record = bank
        .get("record")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(next_current);
    bank["show"] = json!(true);
    bank["current"] = json!(next_current);
    bank["totalPut"] = json!(total_put);
    bank["record"] = json!(record);
    let mut rewards = bank
        .get("reward")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let inventory_before = current.get("inventory").cloned();
    let mut can_withdraw = rewards.contains_key("bank_reward_1");
    let mut can_battle = rewards.contains_key("bank_reward_2");
    if let Some(rows) = detail.list("BankRewards") {
        for i in 0..rows.len() {
            let Some(row) = rows.table(i) else { continue };
            let reward_id = bank_reward_field_str(&row, "RewardId", "rewardId").unwrap_or_default();
            let threshold =
                bank_reward_field_i64(&row, "UnlockGoldCnt", "unlockGoldCnt").unwrap_or(i64::MAX);
            if reward_id.is_empty() || total_put < threshold || rewards.contains_key(&reward_id) {
                continue;
            }
            rewards.insert(reward_id.clone(), json!(1));
            let reward_type = bank_reward_type(pkg, &row);
            match reward_type.as_str() {
                "UNLOCK_WITHDRAW" => can_withdraw = true,
                "UNLOCK_SHOP_BATTLE" => can_battle = true,
                "UNLOCK_ITEM" => {
                    let desc = bank_reward_field_str(&row, "Desc", "desc").unwrap_or_default();
                    let name = desc
                        .split_once('【')
                        .and_then(|(_, rest)| rest.split_once('】').map(|(name, _)| name));
                    if let Some(name) = name {
                        if let Some(item_id) = item_id_by_name(&detail, name) {
                            add_inventory_relic(&mut current, &item_id, now);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    bank["reward"] = Value::Object(rewards);

    if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
        property.insert("gold".into(), json!(gold - 1));
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        let put = status.get("bankPut").and_then(Value::as_i64).unwrap_or(0);
        status.insert("bankPut".into(), json!(put + 1));
    }
    if let Some(bank_view) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank_view.insert("canPut".into(), json!(next_current < bank_max));
        bank_view.insert("canWithdraw".into(), json!(can_withdraw));
    }
    shop["canBattle"] = json!(can_battle);
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    crate::rlv2_settle::run_counter_add(state, &["bankPut"], 1);
    Ok(true)
}

/// 下一次取款费用：r4 等 fee_add 主题为 min(次数, 7)；rogue_1 为 2^(n-1) 封顶 32。
fn bank_withdraw_fee(theme: &str, draw_number: i64, bank_draw_limit: i64) -> i64 {
    let n = draw_number.max(1);
    if theme == "rogue_1" {
        return 1i64
            .checked_shl((n - 1).min(5) as u32)
            .unwrap_or(32)
            .min(32);
    }
    if bank_draw_limit > 0 {
        n.min(7)
    } else {
        1
    }
}

/// `/rlv2/bankWithdraw`：fee_add 每次换 1 锭并扣除递增余额；exchange 按 count 一换一。
pub fn bank_withdraw(
    state: &mut PlayerState,
    pkg: &Package,
    count: Option<i64>,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mode = current
        .get("game")
        .and_then(|game| game.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if mode == "MONTH_TEAM" {
        return Ok(false);
    }
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    let open = shop
        .pointer("/bank/open")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let can_withdraw = shop
        .pointer("/bank/canWithdraw")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !open || !can_withdraw {
        return Ok(false);
    }
    let mut bank = state
        .get(&["rlv2", "outer", theme.as_str(), "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(
            || json!({ "show": false, "current": 0, "record": 0, "reward": {}, "totalPut": 0 }),
        );
    let current_bank = bank
        .get("current")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let requested = count.unwrap_or(1).max(0);
    if requested <= 0 || current_bank <= 0 {
        return Ok(false);
    }
    let method = shop
        .pointer("/bank/withdrawMethod")
        .and_then(Value::as_str)
        .or_else(|| shop.get("withdrawMethod").and_then(Value::as_str))
        .unwrap_or("fee_add")
        .to_string();
    let exchange_key_cost = if method == "exchange" {
        detail
            .table("GameConst")
            .and_then(|consts| consts.str("bankCostId"))
            .unwrap_or_default()
            .to_string()
    } else {
        String::new()
    };
    if !exchange_key_cost.is_empty() {
        let key_count = current
            .pointer(&format!("/inventory/consumable/{}", exchange_key_cost))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if key_count < 1 {
            return Ok(false);
        }
    }
    let withdraw_before = shop
        .pointer("/bank/withdraw")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let bank_draw_limit = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("bankDrawLimit"))
        .unwrap_or(0)
        .max(0);
    let withdraw_limit = shop
        .pointer("/bank/withdrawLimit")
        .and_then(Value::as_i64)
        .unwrap_or(bank_draw_limit);
    let total_spent;
    let taken;
    if method == "exchange" {
        taken = requested.min(current_bank);
        total_spent = taken;
    } else {
        let remaining = if withdraw_limit > 0 {
            (withdraw_limit - withdraw_before).max(0)
        } else {
            requested
        };
        let loops = requested.min(remaining);
        let mut spent = 0i64;
        let mut got = 0i64;
        for k in 0..loops {
            let fee = bank_withdraw_fee(&theme, withdraw_before + k + 1, bank_draw_limit);
            if current_bank - spent < fee {
                break;
            }
            spent += fee;
            got += 1;
        }
        total_spent = spent;
        taken = got;
    }
    if taken <= 0 {
        return Ok(false);
    }
    let inventory_before = current.get("inventory").cloned();
    if !exchange_key_cost.is_empty() {
        if let Some(consumable) = current
            .get_mut("inventory")
            .and_then(|inventory| inventory.get_mut("consumable"))
            .and_then(Value::as_object_mut)
        {
            let key_count = consumable
                .get(&exchange_key_cost)
                .and_then(Value::as_i64)
                .unwrap_or(0);
            consumable.insert(exchange_key_cost.clone(), json!(key_count - 1));
        }
    }
    bank["show"] = json!(true);
    bank["current"] = json!(current_bank - total_spent);
    if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
        let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
        property.insert("gold".into(), json!(gold.saturating_add(taken)));
    }
    let withdraw_after = withdraw_before + taken;
    if let Some(bank_view) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank_view.insert("withdraw".into(), json!(withdraw_after));
        let next_cost = if method == "exchange" {
            withdraw_after.max(1)
        } else {
            bank_withdraw_fee(&theme, withdraw_after + 1, bank_draw_limit)
        };
        bank_view.insert("cost".into(), json!(next_cost));
    }
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    crate::rlv2_settle::run_counter_add(state, &["bankWithdraw"], taken);
    Ok(true)
}

/// `/rlv2/confirmTraderReturn`：发放 leaveShop 预置的商人返回礼物并回 WAIT_MOVE。
pub fn confirm_trader_return(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let inventory_before = current.get("inventory").cloned();
    let troop_before = current.get("troop").cloned();
    let buff_before = current.get("buff").cloned();
    let module_before = current.get("module").cloned();
    let rewards = player
        .pointer("/status/traderReturn")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    let mut reward_items = Vec::new();
    for reward in rewards.values() {
        match reward {
            Value::Array(items) => reward_items.extend(items.iter().cloned()),
            Value::Object(_) => reward_items.push(reward.clone()),
            _ => {}
        }
    }
    for reward in reward_items {
        let id = reward.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let item = json!({
            "id": id,
            "type": "ITEM",
            "count": reward.get("count").and_then(Value::as_i64).unwrap_or(1),
        });
        grant_reward_item(
            state,
            pkg,
            &theme,
            &detail,
            &mut player,
            &mut current,
            &item,
            now,
        )?;
        changed = true;
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        if status.get("traderReturn") != Some(&Value::Null) {
            status.insert("traderReturn".into(), Value::Null);
            changed = true;
        }
    }
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        player["state"] = json!("WAIT_MOVE");
        changed = true;
    }
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("troop") != troop_before.as_ref() {
        if let Some(troop) = current.get("troop").cloned() {
            state.set_value(&["rlv2", "current", "troop"], troop)?;
        }
    }
    if current.get("buff") != buff_before.as_ref() {
        if let Some(buff) = current.get("buff").cloned() {
            state.set_value(&["rlv2", "current", "buff"], buff)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    Ok(changed)
}

/// r2 每件商品的折扣 rd（抓包 r2 141 条：rd=1 111 条、0.4 14 条、1.5 13 条；
/// 0 只出现在全零清空/免费特殊快照，不参与生成）。
fn r2_price_ratio(rng: &mut SeededRng) -> f64 {
    let x = rng.next_f64();
    if x < 0.101 {
        0.4
    } else if x < 0.195 {
        1.5
    } else {
        1.0
    }
}

/// 往商店商品表里按类别随机取一件（池空时跳过）。
fn take_shop_item(
    detail: &Record<'_>,
    theme: &str,
    kind: &str,
    price: i64,
    rng: &mut SeededRng,
    out: &mut Vec<(String, i64)>,
) {
    let pool = item_pool(detail, theme, kind);
    if pool.is_empty() {
        return;
    }
    let index = rng_below(rng, pool.len());
    out.push((pool[index.min(pool.len() - 1)].clone(), price));
}

/// SeededRng 的 [0, n) 取样。
fn rng_below(rng: &mut SeededRng, n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (rng.next_f64() * n as f64) as usize
    }
}

/// SeededRng 的概率判定。
fn rng_chance(rng: &mut SeededRng, p: f64) -> bool {
    rng.next_f64() < p
}

/// 解密并结算一场集成战略战斗（/rlv2/battleFinish，切片 177）。
pub fn battle_finish_with_data(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    data: &str,
) -> Result<(BattleOutcome, BattleFinishOutcome), RuleError> {
    let login_time = crate::tower::login_time_of(state);
    let report = crate::tower::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据无效"))?;
    let outcome = BattleOutcome {
        complete_state: report
            .get("completeState")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        kill_cnt: report.get("killCnt").and_then(Value::as_i64).unwrap_or(0),
        interrupt: report
            .get("interrupt")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        give_up: report
            .get("giveUp")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let finish = battle_finish(state, pkg, now, &outcome)?;
    Ok((outcome, finish))
}

/// 结算一场集成战略战斗（已拿到权威结果，WAL 重放直接走这里）。
///
/// 官方口径（§2.2）：completeState>=2 胜、1 败；胜利把 BATTLE 换成
/// BATTLE_REWARD（exp/等级即时入账），失败或终战换成 GAME_SETTLE；
/// battleFinish 不写 map。奖励组生成留切片 178（此处返回空 rewards 骨架，标 WEAK）。
pub fn battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    outcome: &BattleOutcome,
) -> Result<BattleFinishOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Err(RuleError::bad_request("当前没有进行中的集成战略战斗"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(position) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE"))
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略战斗"));
    };
    let Some(snapshot) = crate::ext::ext_get(state, &["rlv2", "battle"]) else {
        return Err(RuleError::bad_request("战斗上下文已丢失"));
    };
    let zone = snapshot.get("zone").and_then(Value::as_i64).unwrap_or(0);
    let node_index = snapshot
        .get("node")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let node = state.get(&[
        "rlv2",
        "current",
        "map",
        "zones",
        &zone.to_string(),
        "nodes",
        &node_index,
    ]);
    let node_type = node
        .as_ref()
        .and_then(|node| node.get("type"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let zone_end = node
        .as_ref()
        .and_then(|node| node.get("zone_end"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let final_battle = zone_end || node_type & 4 != 0;
    let victory = outcome.victory();
    // 局内运行计数（阶段 2）：GAME_SETTLE 摘要的 cntBattle*/cntKillEnemy/cntPerfectBattle
    // 不能由 trace 推导（官方与到达数有偏差），在战斗结束时累加到 dnExt.rlv2.run.*。
    let battle_slot = if node_type & 4 != 0 {
        Some("boss")
    } else if node_type & 2 != 0 {
        Some("elite")
    } else if node_type & 1 != 0 {
        Some("normal")
    } else {
        None
    };
    if let Some(slot) = battle_slot {
        crate::rlv2_settle::run_counter_add(state, &["battles", slot], 1);
    }
    crate::rlv2_settle::run_counter_add(state, &["perfectBattle"], i64::from(outcome.perfect()));
    crate::rlv2_settle::run_counter_add(state, &["killEnemy"], outcome.kill_cnt);
    let event_index = next_event_index(state)?;
    let event = if victory && !final_battle {
        let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
            return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
        };
        let rows = player_level_table(&detail);
        let mut property = player.get("property").cloned().unwrap_or_else(|| json!({}));
        let earn = apply_battle_exp(&mut property, &rows, outcome.perfect());
        player["property"] = property;
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE_REWARD",
            "content": { "battleReward": {
                "earn": earn,
                "rewards": [],
                "show": "1",
                "state": 0,
            } }
        })
    } else {
        let success = if victory { 1 } else { 0 };
        let summary = crate::rlv2_settle::build_summary(state, pkg, now, success)?;
        let detail_str = crate::rlv2_settle::build_detail_str(
            state,
            &summary.theme,
            &summary.brief,
            &summary.record,
        );
        // 官方 battleFinish 把结算摘要写进 current.record.brief（抓包 702）。
        state.set_value(
            &["rlv2", "current", "record"],
            json!({ "brief": summary.brief.clone() }),
        )?;
        json!({
            "index": format!("e_{event_index}"),
            "type": "GAME_SETTLE",
            "content": {
                "success": success,
                "result": { "brief": summary.brief, "record": summary.record },
                "detailStr": detail_str,
                "popReport": success == 1,
            }
        })
    };
    pending[position] = event;
    player["pending"] = Value::Array(pending);
    player["state"] = json!("PENDING");
    state.set_value(&["rlv2", "current", "player"], player)?;
    crate::ext::ext_remove(state, &["rlv2", "battle"])?;
    Ok(BattleFinishOutcome {
        victory,
        final_battle,
    })
}

/// 指挥经验与升级：返回官方 earn 形状（exp / populationMax / squadCapacity / maxHpUp）。
///
/// 口径（docs/research/rlv2-combat-loop.md §2.2 + 参考实现 inventory.ts:levelUpOnce）：
/// 基础经验 = 达到下一级所需经验（+三星 3），达到阈值逐级升级并扣该级需求；
/// 每级把 populationUp/squadCapacityUp/maxHpUp 加到对应属性；earn 是实际增量。
/// WEAK：不叠藏品/分队经验加成（up_reward），内容包没有该口径的权威表。
fn apply_battle_exp(property: &mut Value, rows: &[LevelRow], perfect: bool) -> Value {
    let mut level = property.get("level").and_then(Value::as_i64).unwrap_or(1);
    let max_level = property
        .get("maxLevel")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX);
    let next_req = rows
        .iter()
        .find(|row| row.level == level + 1)
        .map(|row| row.exp)
        .unwrap_or(10);
    let gained = next_req + if perfect { 3 } else { 0 };
    let before_exp = property.get("exp").and_then(Value::as_i64).unwrap_or(0);
    let before_level = level;
    let mut exp = before_exp + gained;
    let mut population_up = 0i64;
    let mut squad_capacity_up = 0i64;
    let mut max_hp_up = 0i64;
    while level < max_level {
        let Some(row) = rows.iter().find(|row| row.level == level + 1) else {
            break;
        };
        if row.exp <= 0 || exp < row.exp {
            break;
        }
        exp -= row.exp;
        level += 1;
        population_up += row.population_up;
        squad_capacity_up += row.squad_capacity_up;
        max_hp_up += row.max_hp_up;
    }
    let add = |value: &mut Value, key: &str, amount: i64| {
        if amount == 0 {
            return;
        }
        if let Some(obj) = value.as_object_mut() {
            let current = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
            obj.insert(key.to_string(), json!(current + amount));
        }
    };
    add(property, "exp", exp - before_exp);
    add(property, "level", level - before_level);
    if population_up != 0 {
        if let Some(population) = property.get_mut("population") {
            add(population, "max", population_up);
        }
    }
    if squad_capacity_up != 0 {
        add(property, "capacity", squad_capacity_up);
    }
    if max_hp_up != 0 {
        if let Some(hp) = property.get_mut("hp") {
            add(hp, "max", max_hp_up);
            add(hp, "current", max_hp_up);
        }
    }
    if perfect {
        add(property, "conPerfectBattle", 1);
    }
    json!({
        "damage": 0,
        "hp": 0,
        "shield": 0,
        "exp": gained,
        "populationMax": population_up,
        "squadCapacity": squad_capacity_up,
        "maxHpUp": max_hp_up,
    })
}

/// 内容包 DetailConst.PlayerLevelTable（dict<等级, PlayerLevelData>）。
fn player_level_table(detail: &Record<'_>) -> Vec<LevelRow> {
    let Some(consts) = detail.table("DetailConst") else {
        return Vec::new();
    };
    let Some(rows) = consts.list("PlayerLevelTable") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else { continue };
        let (Some(level), Some(value)) = (entry.i64("Key"), entry.table("Value")) else {
            continue;
        };
        out.push(LevelRow {
            level,
            exp: value.i64("Exp").unwrap_or(0),
            population_up: value.i64("PopulationUp").unwrap_or(0),
            squad_capacity_up: value.i64("SquadCapacityUp").unwrap_or(0),
            max_hp_up: value.i64("MaxHpUp").unwrap_or(0),
        });
    }
    out.sort_by_key(|row| row.level);
    out
}

/// 目标战斗节点的关卡 id：按节点类型从内容包 Stages 的对应前缀池里确定性取一个。
///
/// 官方在开战响应里才给节点补 stage（生成地图时只有起点带 stage），具体选关规则未知
/// => 这里用 (now,theme,zone,坐标) 的确定性种子，保证 WAL 重放同一 now 复算一致（WEAK）。
fn pick_battle_stage(
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    x: i64,
    y: i64,
    node_type: i64,
    now: i64,
) -> Result<String, RuleError> {
    let Some(num) = theme.strip_prefix("rogue_") else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let kind = if node_type & 4 != 0 {
        "b"
    } else if node_type & 2 != 0 {
        "e"
    } else {
        "n"
    };
    let prefix = format!("ro{num}_{kind}_{zone}_");
    let pool = stage_pool(detail, &prefix);
    if pool.is_empty() {
        return Err(RuleError::bad_request("该节点没有可用的战斗关卡"));
    }
    let rng_seed = seed(now, theme, &format!("battle-stage|{zone}|{x}|{y}"));
    let mut rng = SeededRng::new(rng_seed);
    let index = (rng.next_f64() * pool.len() as f64) as usize;
    Ok(pool[index.min(pool.len() - 1)].clone())
}

/// 内容包 Stages 的 Key 向量按前缀过滤（保持内容包顺序）。
fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Stages") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if key.starts_with(prefix) {
            out.push(key.to_string());
        }
    }
    out
}

/// 顶层 battleId：官方是 UUID 文本；本实现用 (now,theme,层,坐标) 的确定性哈希，
/// WAL 重放同一 now 得到同一 id（客户端只当不透明字符串）。
fn battle_id_for(now: i64, theme: &str, zone: i64, x: i64, y: i64) -> String {
    let high = seed(now, theme, &format!("battleId|{zone}|{x}|{y}"));
    let low = seed(now, theme, &format!("battleId2|{zone}|{x}|{y}"));
    let hex = format!("{high:016x}{low:016x}");
    format!("{}-{}-11ee-ae17-{}", &hex[0..8], &hex[8..12], &hex[20..32])
}

/// 下一个 pending 事件序号（官方 e_N 是全局事件计数，wire 无字段，服务端私有持久化）。
///
/// 导入官方中途存档（没有 dnExt）时不能从 0 重新发号：先用当前 pending 的 e_N
/// 最大值 +1 建立基线（QA21 §5-S1），否则新事件会与既有 pending 重号。
fn next_event_index(state: &mut PlayerState) -> Result<i64, RuleError> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current + 1)?;
    Ok(current)
}

/// 从当前 pending 事件的 index（e_N）推下一个可用序号（无 pending / 无 e_N 返回 None）。
fn event_seq_from_pending(state: &mut PlayerState) -> Option<i64> {
    let pending = state.get(&["rlv2", "current", "player", "pending"])?;
    let max = pending
        .as_array()?
        .iter()
        .filter_map(|event| event.get("index").and_then(Value::as_str))
        .filter_map(|index| index.strip_prefix("e_"))
        .filter_map(|digits| digits.parse::<i64>().ok())
        .max()?;
    Some(max + 1)
}

/// 清空本局迷雾真相（createGame / giveUp 时调用；新局重新生成）。
fn clear_rlv2_truth(state: &mut PlayerState) -> Result<(), RuleError> {
    crate::ext::ext_remove(state, &["rlv2", "truth"])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 迷雾（rogue_3）shadow / vision 公共设施（切片 183）
// ---------------------------------------------------------------------------

/// 本仓 RoguelikeEventType::UNKNOWN（迷雾节点的公开 type）。
const EV_UNKNOWN: i64 = 256;
/// 迷雾 visibility：HIDE_BATTLE。
const HIDE_BATTLE: i64 = 2;
/// 迷雾 visibility：HIDE_INVISIBLE。
const HIDE_INVISIBLE: i64 = 1;

/// dnExt 真相分区：dnExt.rlv2.truth.<zone_key> = {"nodes":{<index>:{type[,stage]}}}。
fn truth_zone(state: &mut PlayerState, zone_key: &str) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone_key])
}

/// 读一个节点的 shadow 真实 type/stage（旧存档无 truth 返回 None）。
fn truth_node(
    state: &mut PlayerState,
    zone_key: &str,
    node_index: &str,
) -> Option<(i64, Option<String>)> {
    let zone = truth_zone(state, zone_key)?;
    let node = zone.get("nodes")?.get(node_index)?;
    let ty = node.get("type").and_then(Value::as_i64)?;
    let stage = node
        .get("stage")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some((ty, stage))
}

/// module.vision.value（module 是 current.module；非 rogue_3 / 旧档缺省 0）。
fn vision_value(module: &Value) -> i64 {
    module
        .get("vision")
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// current.module.vision.value。
fn current_vision(current: &Value) -> i64 {
    current.get("module").map(vision_value).unwrap_or(0)
}

/// 内容包 modules.<theme>.vision.moduleConsts.MaxVision。
fn vision_max(pkg: &Package, theme: &str) -> Option<i64> {
    let module = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)?;
    let vision = module.table("Vision")?;
    vision.table("ModuleConsts")?.i64("MaxVision")
}

/// 写 module.vision：夹在 [0, max]、isMax=到达上限（官方 chaos.ts:411-416 同口径；
/// WEAK：rogue_3_relic_res_12 的 vision_limitation_up 解除上限未实现）。
fn set_vision_value(module: &mut Value, value: i64, max: Option<i64>) {
    let Some(vision) = module.get_mut("vision").and_then(Value::as_object_mut) else {
        return;
    };
    let value = value.max(0);
    let value = match max {
        Some(max) => value.min(max.max(0)),
        None => value,
    };
    vision.insert("value".into(), json!(value));
    if let Some(max) = max {
        vision.insert("isMax".into(), json!(value >= max));
    }
}

/// rogue_3 难度 >=12：进入第 1/3/5 层时抗干扰指数 -1（抓包 grade15 进层 vision 2）。
fn apply_zone_vision_penalty(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    module: &mut Value,
) {
    if theme != "rogue_3" || !matches!(zone, 1 | 3 | 5) {
        return;
    }
    let grade = state
        .get(&["rlv2", "current", "game", "modeGrade"])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    if grade < 12 {
        return;
    }
    let Some(max) = vision_max(pkg, theme) else {
        return;
    };
    let value = vision_value(module);
    set_vision_value(module, value - 1, Some(max));
}

/// 节点 pos.x。
fn node_pos_x(node: &Value) -> Option<i64> {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
}

/// 层内已访问列：列内任一节点 fts>0（官方已访问列不回退）。
fn visited_columns(nodes: &Map<String, Value>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for node in nodes.values() {
        if node.get("fts").and_then(Value::as_i64).unwrap_or(0) > 0 {
            if let Some(x) = node_pos_x(node) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
    }
    out
}

/// 层内 BOSS 列：shadow 真实 type 含 BATTLE_BOSS（官方任意时刻 BOSS 列可见）。
fn boss_columns(truth: &Value) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    let Some(nodes) = truth.get("nodes").and_then(Value::as_object) else {
        return out;
    };
    for (index, node) in nodes {
        let ty = node.get("type").and_then(Value::as_i64).unwrap_or(0);
        if ty & 0b100 == 0 {
            continue;
        }
        let Some(x) = index.parse::<i64>().ok().map(|value| value / 100) else {
            continue;
        };
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// 按「可见列集合」重算一层迷雾（可见性可回退：官方 1701→1703）。
///
/// - visible_columns：本次动作保证可见的列；
/// - 已访问列（fts>0）与 BOSS 列恒可见；
/// - 可见节点恢复 shadow 真实 type + visibility=0，BOSS 补 stage，其余节点保留已分配 stage；
/// - 不可见节点重写 type=256 + visibility(战斗 2 / 非战斗 1) 并清 stage；
/// - 无 truth（非 rogue_3 / 旧存档）时 no-op。返回地图是否变化。
fn recompute_fog(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    visible_columns: &[i64],
) -> Result<bool, RuleError> {
    let Some(truth) = truth_zone(state, zone_key) else {
        return Ok(false);
    };
    let truth_nodes = truth
        .get("nodes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(nodes) = map
        .get_mut("zones")
        .and_then(|zones| zones.get_mut(zone_key))
        .and_then(|zone| zone.get_mut("nodes"))
        .and_then(Value::as_object_mut)
    else {
        return Ok(false);
    };
    let before = Value::Object(nodes.clone());
    let visited = visited_columns(nodes);
    let boss = boss_columns(&truth);
    for (index, node) in nodes.iter_mut() {
        let Some(x) = node_pos_x(node) else {
            continue;
        };
        let has_visibility = node.get("visibility").is_some();
        let truth_node = truth_nodes.get(index);
        let real_ty = truth_node
            .and_then(|value| value.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or_else(|| node.get("type").and_then(Value::as_i64).unwrap_or(0));
        let visible = visible_columns.contains(&x) || visited.contains(&x) || boss.contains(&x);
        if visible {
            node["type"] = json!(real_ty);
            if has_visibility {
                node["visibility"] = json!(0);
            }
            if node.get("stage").is_none() && real_ty & 0b111 != 0 {
                if let Some(stage) = truth_node
                    .and_then(|value| value.get("stage"))
                    .and_then(Value::as_str)
                {
                    node["stage"] = json!(stage);
                }
            }
        } else {
            let kind = if real_ty & 0b111 != 0 {
                HIDE_BATTLE
            } else {
                HIDE_INVISIBLE
            };
            node["type"] = json!(EV_UNKNOWN);
            if has_visibility {
                node["visibility"] = json!(kind);
            }
            if let Some(object) = node.as_object_mut() {
                object.remove("stage");
            }
        }
    }
    Ok(Value::Object(nodes.clone()) != before)
}

/// 进层初始揭示：入口列起 max(1, vision-1) 列（vision3→2 列、vision2→1 列）。
fn reveal_entry_layer(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    vision: i64,
) -> Result<bool, RuleError> {
    let Some(nodes) = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
    else {
        return Ok(false);
    };
    let entry_x = nodes.values().filter_map(node_pos_x).min().unwrap_or(0);
    let count = (vision - 1).max(1);
    let visible: Vec<i64> = (entry_x..entry_x + count).collect();
    recompute_fog(state, zone_key, map, &visible)
}

/// 按 current 里 cursor 的位置刷新迷雾（chooseBattleReward/selectChoice 结算后）。
fn refresh_cursor_fog(state: &mut PlayerState, current: &mut Value) -> Result<(), RuleError> {
    let Some(zone) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    if zone <= 0 {
        return Ok(());
    }
    let Some(cx) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("position"))
        .and_then(|position| position.get("x"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    let Some(mut map) = current.get("map").cloned() else {
        return Ok(());
    };
    let vision = current_vision(current);
    let visible: Vec<i64> = (cx..cx + vision.max(1)).collect();
    recompute_fog(state, &zone.to_string(), &mut map, &visible)?;
    current["map"] = map;
    Ok(())
}

/// 锁路扣费结果。
enum RouteKeySpend {
    /// 扣的是抗干扰指数（module.vision，已在 spend_route_key 内写回）。
    Vision,
    /// 扣的是 inventory.consumable 里的普通道具。
    Consumable,
}

/// 扣锁路费用（官方 gameConst.UnlockRouteItemId × UnlockRouteItemCount）。
///
/// rogue_3 的 key 物品是 VISION 资源本身（module.vision），其它主题仍走背包消耗品；
/// 未配置 key 物品时返回 None。
fn spend_route_key(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
) -> Result<Option<RouteKeySpend>, RuleError> {
    let game_const = detail.table("GameConst");
    let item_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("UnlockRouteItemId"))
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(None);
    }
    let count = game_const
        .as_ref()
        .and_then(|consts| consts.i64("UnlockRouteItemCount"))
        .unwrap_or(1)
        .max(1);
    if item_id.ends_with("_vision") {
        let Some(module) = current.get_mut("module") else {
            return Ok(None);
        };
        let have = vision_value(module);
        if have < count {
            return Err(RuleError::bad_request("钥匙不足，无法开启该路线"));
        }
        let max = vision_max(pkg, theme);
        set_vision_value(module, have - count, max);
        return Ok(Some(RouteKeySpend::Vision));
    }
    let have = current
        .get("inventory")
        .and_then(|inventory| inventory.get("consumable"))
        .and_then(|consumable| consumable.get(&item_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if have < count {
        return Err(RuleError::bad_request("钥匙不足，无法开启该路线"));
    }
    consumable_add(current, &item_id, -count);
    Ok(Some(RouteKeySpend::Consumable))
}

/// 覆盖式写入当前事件序号（createGame/finishEvent 的起点）。
fn set_event_seq(state: &mut PlayerState, value: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], value)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 内容包读取
// ---------------------------------------------------------------------------

/// 把请求里的 mode 归一为内容包的 ModeId 枚举名。接受枚举名，也接受数字字符串。
fn normalize_mode_name(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "EASY" | "1" => Some("EASY"),
        "NORMAL" | "2" => Some("NORMAL"),
        "MONTH_TEAM" | "5" => Some("MONTH_TEAM"),
        "CHALLENGE" | "6" => Some("CHALLENGE"),
        _ => None,
    }
}

/// ModeId 数值（schema enum Torappu.RoguelikeTopicMode：EASY=1/NORMAL=2/HARD=3/NORML_END=4/
/// MONTH_TEAM=5/CHALLENGE=6；Init 表里实际只出现 1/2/5/6）。
fn mode_id(mode: &str) -> i64 {
    match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => 2,
    }
}

/// 按 (ModeId, ModeGrade, PredefinedId) 三元组选 Init 行。
///
/// - NORMAL/EASY：ModeGrade 精确匹配，null 是独立的一行（按 0 比较，与参考实现一致）；
/// - MONTH_TEAM/CHALLENGE：ModeGrade 为 null，按 PredefinedId 匹配（month_team_N /
///   rogue_N_challenge_NN）。
fn find_init_row<'a>(
    detail: &Record<'a>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> Option<Record<'a>> {
    let init = detail.list("Init")?;
    let want_id = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..init.len() {
        let Some(row) = init.table(i) else { continue };
        if row.i64("ModeId") != Some(want_id) {
            continue;
        }
        let row_grade = row.i64("ModeGrade").unwrap_or(0);
        let row_predefined = row.str("PredefinedId").unwrap_or("");
        let matched = if want_id == 2 || want_id == 1 {
            row_grade == mode_grade
        } else {
            row_predefined == predefined
        };
        if matched {
            return Some(row);
        }
    }
    None
}

/// 读 record 里的 vec:string 字段（缺失返回空）。
fn vec_strings(record: &Record<'_>, field: &str) -> Vec<String> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i).map(str::to_string))
        .collect()
}

/// 开局 property。hp.current/max 取 InitialHp/InitialMaxHp（MaxHp 为 null 时回退 Hp，
/// rogue_1 全表如此）；level/exp 不重置（官方 create 沿用上一局）。
fn init_property(init: &Record<'_>, previous: Option<&Value>) -> Value {
    let hp = init.i64("InitialHp").unwrap_or(0);
    let max_hp = init.i64("InitialMaxHp").unwrap_or(hp);
    let gold = init.i64("InitialGold").unwrap_or(0);
    // InitialPopulation 在 MONTH_TEAM/CHALLENGE 行可为 null；回退到普通难度默认 6（推断）。
    let population = init.i64("InitialPopulation").unwrap_or(6);
    let capacity = init.i64("InitialSquadCapacity").unwrap_or(6);
    let shield = init.i64("InitialShield").unwrap_or(0);
    let level = previous
        .and_then(|p| p.get("level"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let exp = previous
        .and_then(|p| p.get("exp"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    json!({
        "exp": exp,
        "level": level,
        "maxLevel": 10,
        "hp": { "current": hp, "max": max_hp },
        "gold": gold,
        "shield": shield,
        "capacity": capacity,
        "population": { "cost": 0, "max": population },
        "conPerfectBattle": 0,
    })
}

/// 结局键：rogue_1 是 ro_ending_1，其余 ro<N>_ending_1。
fn default_ending(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    let num: i64 = num.parse().unwrap_or(1);
    if num <= 1 {
        ROGUE1_ENDING.to_string()
    } else {
        format!("ro{num}_ending_1")
    }
}

/// 等价难度：Difficulties 里 ModeDifficulty 与 Grade 都对得上的行的 EquivalentGrade，
/// 缺失时退回请求难度（普通难度 grade 15 的官服抓包 equivalentGrade=15）。
fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
    let Some(rows) = detail.list("Difficulties") else {
        return mode_grade;
    };
    let want = mode_id(mode);
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeDifficulty") != Some(want) {
            continue;
        }
        if row.i64("Grade").unwrap_or(0) != mode_grade {
            continue;
        }
        return row.i64("EquivalentGrade").unwrap_or(mode_grade);
    }
    mode_grade
}

/// 是否到达过第 3 层（决定 outer.support：官方 createGame 的归航信标支持开关）。
///
/// 参考实现按 stageCnt 键匹配 ro<N>_[ne]_[23]_ / ro<N>_(b|c)_[23]；这里手写同样的判断，
/// 不引入正则依赖。
fn has_reached_zone3(record: &Value) -> bool {
    let Some(stage_cnt) = record.get("stageCnt").and_then(Value::as_object) else {
        return false;
    };
    stage_cnt.keys().any(|key| {
        let Some((head, tail)) = key.split_once('_') else {
            return false;
        };
        if !head.starts_with("ro") || !head[2..].chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let mut parts = tail.split('_');
        let Some(kind) = parts.next() else {
            return false;
        };
        let Some(num) = parts.next().and_then(|n| n.parse::<i64>().ok()) else {
            return false;
        };
        match kind {
            // ro<N>_n_2_5 / ro<N>_e_3_1：层号之后还有节点号。
            "n" | "e" => num >= 2 && parts.next().is_some(),
            // ro<N>_b_3 / ro<N>_c_2：节点号就是层号。
            "b" | "c" => num >= 2,
            _ => false,
        }
    })
}

/// 建立/补齐 outer.<theme> 的节。只补缺失键，已有值一律不动（真实档历史不能覆盖）。
///
/// 形状以 2.7.71 真实存档为准：collect 12 个字典、bank/bp/buff/mission 的 NONE 初值、
/// record 的 last/stageCnt/bandCnt（rogue_3..6 另有 bandGrade）。monthTeam/challenge/
/// activity 不预建（存档里 rogue_5/rogue_6 也没有 monthTeam）。
fn ensure_outer_theme(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> Result<(), RuleError> {
    let existing = state.get(&["rlv2", "outer", theme]);
    let mut outer = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut collect = outer
        .get("collect")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in [
        "relic",
        "capsule",
        "activeTool",
        "bgm",
        "pic",
        "chat",
        "band",
        "buff",
        "endBook",
        "mode",
        "recruitSet",
        "chatV2",
    ] {
        if !collect.contains_key(key) {
            collect.insert(key.to_string(), json!({}));
        }
    }
    // collect.band：keys = InitialBandRelic ∪ BandRef.ItemId；基础分队 state=1，进阶分队 0。
    // 已有 band 条目绝不重写（真实档 22 条全是已解锁 state=1）。
    let mut band = collect
        .get("band")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let mut band_ids: Vec<String> = vec_strings(init, "InitialBandRelic");
    for (id, _) in &band_refs {
        if !band_ids.contains(id) {
            band_ids.push(id.clone());
        }
    }
    for id in band_ids {
        if band.contains_key(&id) {
            continue;
        }
        let level = band_refs
            .iter()
            .find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level)
            .unwrap_or(0);
        band.insert(
            id,
            json!({ "state": if level == 0 { 1 } else { 0 }, "progress": null }),
        );
    }
    collect.insert("band".into(), Value::Object(band));
    outer.insert("collect".into(), Value::Object(collect));

    outer
        .entry("bank".to_string())
        .or_insert_with(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    outer
        .entry("bp".to_string())
        .or_insert_with(|| json!({ "point": 0, "reward": {} }));
    outer
        .entry("buff".to_string())
        .or_insert_with(|| json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }));
    outer
        .entry("mission".to_string())
        .or_insert_with(|| json!({ "updateId": "", "refresh": 0, "list": [] }));
    if !outer.contains_key("record") {
        let mut record = Map::new();
        record.insert("last".into(), json!(0));
        record.insert("stageCnt".into(), json!({}));
        record.insert("bandCnt".into(), json!({}));
        record.insert("bandGrade".into(), json!({}));
        outer.insert("record".into(), Value::Object(record));
    }

    let _ = pkg; // 目前的初值都来自 Init/BandRef，保留参数方便后续切片接 ModuleConsts。
    state.set_value(&["rlv2", "outer", theme], Value::Object(outer))?;
    Ok(())
}

/// BandRef（band 升级组）：ItemId → (BandLevel, NormalBandId)。没有 Bands 表，这是唯一来源。
fn band_ref_rows(detail: &Record<'_>) -> Vec<(String, BandRefRow)> {
    let Some(rows) = detail.list("BandRef") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else { continue };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(item_id) = value.str("ItemId").map(str::to_string) else {
            continue;
        };
        out.push((
            item_id,
            BandRefRow {
                band_level: value.i64("BandLevel").unwrap_or(0),
                normal_band_id: value.str("NormalBandId").unwrap_or("").to_string(),
            },
        ));
    }
    out
}

/// GAME_INIT_RELIC 的候选 items（键 "0".."n"，值 {id,count:1}）。
///
/// 官方行为（抓包 + 参考实现）：collect.band 未初始化时全给；已初始化时只给已解锁
/// （state==1）的，而且进阶分队只保留每组最高阶（抓包里 22 个候选只剩 13 个：
/// 基础 10 + band_14/18/22）。这里两个条件都实现，fresh 账号因此只看到基础 10 个。
fn init_relic_items(
    state: &mut PlayerState,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let max_level: std::collections::HashMap<String, i64> = {
        let mut map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for (id, row) in &band_refs {
            if row.normal_band_id.is_empty() {
                continue;
            }
            let level = row.band_level;
            let _ = id;
            map.entry(row.normal_band_id.clone())
                .and_modify(|cur| *cur = (*cur).max(level))
                .or_insert(level);
        }
        map
    };
    let mut items = Map::new();
    let mut slot = 0i64;
    for id in ids {
        if !band.is_empty() {
            let Some(entry) = band.get(&id) else { continue };
            let unlocked = entry.get("state").and_then(Value::as_i64) == Some(1);
            if !unlocked {
                continue;
            }
            // 进阶分队只出该组的最高阶（抓包里 22 个候选只剩 13 个：band_14/18/22 +
            // 不属于任何升级组的基础 band_1..10；band_11/15/19 这种组内 0 阶也被挡掉）。
            if let Some((_, row)) = band_refs.iter().find(|(key, _)| key == &id) {
                let top = max_level
                    .get(&row.normal_band_id)
                    .copied()
                    .unwrap_or(row.band_level);
                if row.band_level != top {
                    continue;
                }
            }
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    Value::Object(items)
}

/// GAME_INIT_GIFT：outer.record.legacy 里每个 legacy 藏品的 init_gift 效果合并成 items
/// （按物品 id 聚合，保持首次出现顺序）。只有 veteran 账号（到达过第 3 层）才可能有 legacy。
fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for id in legacy {
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for buff in buffs {
            if buff.key != "init_gift" {
                continue;
            }
            let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            let count = count as i64;
            if count <= 0 {
                continue;
            }
            if !counts.contains_key(&item) {
                order.push(item.clone());
            }
            *counts.entry(item).or_insert(0) += count;
        }
    }
    order
        .into_iter()
        .map(|id| {
            let count = counts.get(&id).copied().unwrap_or(1);
            json!({ "id": id, "count": count })
        })
        .collect()
}

/// 深入调查（CHALLENGE）开局的探索工具选项字典。
///
/// 内容包 `ExploreTools` 的 key 顺序就是客户端展示与 `select` 使用的键序；
/// 只有 CHALLENGE 且该主题确实登记了工具时才返回 Some。
fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
    if mode != "CHALLENGE" {
        return None;
    }
    let rows = detail.list("ExploreTools")?;
    let mut items = Map::new();
    let mut slot = 0usize;
    for index in 0..rows.len() {
        let Some(entry) = rows.table(index) else {
            continue;
        };
        let Some(id) = entry.str("Key") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        items.insert(slot.to_string(), json!({ "id": id, "count": 1 }));
        slot += 1;
    }
    (!items.is_empty()).then_some(Value::Object(items))
}

/// 在 Details.<theme>.Relics 里按 id 找藏品记录。
fn find_relic<'a>(pkg: &'a Package, theme: &str, relic_id: &str) -> Option<Record<'a>> {
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?;
    let relics = detail.list("Relics")?;
    for i in 0..relics.len() {
        let entry = relics.table(i)?;
        if entry.str("Key") == Some(relic_id) {
            return entry.table("Value");
        }
    }
    None
}

/// 藏品效果表：Buffs 每行 Key 是效果名，Blackboard 是 list<Blackboard_DataPair>。
fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    let relic = find_relic(pkg, theme, relic_id)?;
    let buffs = relic.list("Buffs")?;
    let mut out = Vec::new();
    for i in 0..buffs.len() {
        let Some(buff) = buffs.table(i) else { continue };
        let Some(key) = buff.str("Key").map(str::to_string) else {
            continue;
        };
        let mut entries = Vec::new();
        if let Some(pairs) = buff.list("Blackboard") {
            for j in 0..pairs.len() {
                let Some(pair) = pairs.table(j) else { continue };
                let Some(pkey) = pair.str("Key").map(str::to_string) else {
                    continue;
                };
                // Value 是 float 字段：数值型 blackboard 用它；文本型用 ValueStr。
                let num = pair.f32("Value").map(f64::from);
                let text = pair.str("ValueStr").map(str::to_string);
                entries.push((pkey, num, text));
            }
        }
        out.push(RelicBuff { key, entries });
    }
    Some(out)
}

/// 逐行全表扫描的开销说明：Relics 每个主题最多 576 行，开局只调 1~2 次，不做索引。

/// band 变体：内容包里存在 "<id>_<数字>" 形式的藏品时，按确定性种子选一个
/// （参考实现 pickBandGrant 对 rogue_5_band_23 这么做；其它 band 没有变体就原样返回）。
fn pick_band_grant(pkg: &Package, theme: &str, relic_id: &str, now: i64, select: &str) -> String {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return relic_id.to_string();
    };
    let Some(relics) = detail.list("Relics") else {
        return relic_id.to_string();
    };
    let prefix = format!("{relic_id}_");
    let mut variants: Vec<String> = Vec::new();
    for i in 0..relics.len() {
        let Some(entry) = relics.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(suffix) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            variants.push(key.to_string());
        }
    }
    if variants.is_empty() {
        return relic_id.to_string();
    }
    variants.sort();
    let mut rng = SeededRng::new(seed(now, theme, select));
    let picked = (rng.next_f64() * variants.len() as f64) as usize;
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

/// 分队 immediate_reward 落到 property（资源型物品 id 的后缀即资源名）。
fn apply_resource_gain(property: &mut Value, item_id: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(obj) = property.as_object_mut() else {
        return;
    };
    let add_i64 = |obj: &mut Map<String, Value>, key: &str, amount: i64| {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur + amount));
    };
    if item_id.ends_with("_hpmax") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_hp") {
        if let Some(hp) = obj.get("hp").and_then(Value::as_object).cloned() {
            let mut hp = hp;
            add_i64(&mut hp, "current", amount);
            add_i64(&mut hp, "max", amount);
            obj.insert("hp".into(), Value::Object(hp));
        }
    } else if item_id.ends_with("_population") {
        if let Some(pop) = obj.get("population").and_then(Value::as_object).cloned() {
            let mut pop = pop;
            add_i64(&mut pop, "max", amount);
            obj.insert("population".into(), Value::Object(pop));
        }
    } else if item_id.ends_with("_squad_capacity") {
        add_i64(obj, "capacity", amount);
    } else if item_id.ends_with("_gold") {
        add_i64(obj, "gold", amount);
    } else if item_id.ends_with("_exp") {
        add_i64(obj, "exp", amount);
    } else if item_id.ends_with("_shield") {
        add_i64(obj, "shield", amount);
    }
}

/// 下一个槽位号：r_0/r_1（藏品，官方抓包首件是 r_0）、t_1/t_2（招募券，官方首张是 t_1）。
fn next_slot_index<'a>(keys: impl Iterator<Item = &'a String>, prefix: &str, start: i64) -> String {
    let mut max: Option<i64> = None;
    for key in keys {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let Ok(num) = rest.parse::<i64>() else {
            continue;
        };
        max = Some(max.map_or(num, |cur: i64| cur.max(num)));
    }
    format!("{prefix}{}", max.map_or(start, |cur| cur + 1))
}

/// 确定性种子（FNV-1a）：now + theme + select。实时与 WAL 重放用同一个 now ⇒ 同一序列。
fn seed(now: i64, theme: &str, select: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        theme.as_bytes(),
        select.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

/// 从候选里按确定性顺序取 n 个不重复项。
fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    let mut rng = SeededRng::new(rng_seed);
    // Fisher-Yates：确定性打乱后取前 n 个。
    for i in (1..pool.len()).rev() {
        let j = (rng.next_f64() * (i + 1) as f64) as usize;
        pool.swap(i, j.min(i));
    }
    pool.truncate(n.min(pool.len()));
    pool
}

// ---------------------------------------------------------------------------
// 招募券
// ---------------------------------------------------------------------------

/// 中文职业 → 招募券 id 里的英文职业名（RecruitTickets 的键后缀）。
const PROFESSIONS: [(&str, &str); 8] = [
    ("先锋", "pioneer"),
    ("近卫", "warrior"),
    ("重装", "tank"),
    ("狙击", "sniper"),
    ("术师", "caster"),
    ("医疗", "medic"),
    ("辅助", "support"),
    ("特种", "special"),
];

/// 随机组优先用的三张券（参考实现：5star + quad_melee + quad_ranged 都在包里才用）。
const RANDOM_TICKETS: [&str; 3] = ["5star", "quad_melee", "quad_ranged"];

fn ticket_pool(detail: &Record<'_>, theme: &str) -> Vec<String> {
    let Some(tickets) = detail.list("RecruitTickets") else {
        return Vec::new();
    };
    let prefix = format!("{theme}_recruit_ticket_");
    let mut out = Vec::new();
    for i in 0..tickets.len() {
        let Some(entry) = tickets.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if let Some(rest) = key.strip_prefix(&prefix) {
            if rest.chars().any(|c| c.is_ascii_alphabetic()) {
                out.push(rest.to_string());
            }
        }
    }
    out.sort();
    out
}

fn ticket_id(theme: &str, suffix: &str) -> String {
    format!("{theme}_recruit_ticket_{suffix}")
}

/// 招募组的 Desc（中文说明是唯一线索：RecruitGrps 只有 Name/Desc/IconId，没有职业字段）。
fn recruit_group_desc(detail: &Record<'_>, group: &str) -> Option<String> {
    let rows = detail.list("RecruitGrps")?;
    for i in 0..rows.len() {
        let entry = rows.table(i)?;
        if entry.str("Key") != Some(group) {
            continue;
        }
        return entry.table("Value")?.str("Desc").map(str::to_string);
    }
    None
}

/// 按 select 决定发哪几张招募券。
///
/// - 含「随机」的组：month_team_N → 随机 2 张职业券；其余随机组 → 5star/quad_melee/
///   quad_ranged（三张都在包内时），否则随机 3 张职业券；
/// - 写明「X、Y招募券各一张」的组：按职业映射各一张；
/// - 写明「各两张」的组（rogue_1 challenge 的 c4/c5）：每个职业两张；
/// - 都不命中：随机 3 张职业券（官方兜底行为）。
fn pick_recruit_tickets(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    select: &str,
    game_mode: &str,
    now: i64,
) -> Vec<String> {
    let _ = pkg;
    let pool = ticket_pool(detail, theme);
    let base_pool: Vec<String> = {
        let mut base: Vec<String> = PROFESSIONS
            .iter()
            .map(|(_, en)| ticket_id(theme, en))
            .filter(|id| pool.iter().any(|suffix| ticket_id(theme, suffix) == *id))
            .collect();
        base.sort();
        base
    };
    let rng_seed = seed(now, theme, select);
    let desc = recruit_group_desc(detail, select).unwrap_or_default();
    if desc.is_empty() {
        return pick_n(rng_seed, &base_pool, 3);
    }
    if desc.contains("随机") {
        if select.starts_with("recruit_group_m") || game_mode == "MONTH_TEAM" {
            return pick_n(rng_seed, &base_pool, 2);
        }
        let preferred: Vec<String> = RANDOM_TICKETS
            .iter()
            .map(|suffix| ticket_id(theme, suffix))
            .filter(|id| pool.iter().any(|suffix| ticket_id(theme, suffix) == *id))
            .collect();
        if preferred.len() == RANDOM_TICKETS.len() {
            return preferred;
        }
        return pick_n(rng_seed, &base_pool, 3);
    }
    // 按中文职业名在 Desc 里出现的先后顺序取券。
    let mut hits: Vec<(usize, String)> = Vec::new();
    for (cn, en) in PROFESSIONS {
        if let Some(pos) = desc.find(cn) {
            let id = ticket_id(theme, en);
            if pool.iter().any(|suffix| ticket_id(theme, suffix) == id) {
                hits.push((pos, id));
            }
        }
    }
    hits.sort_by_key(|(pos, _)| *pos);
    let repeat = if desc.contains("各两张") { 2 } else { 1 };
    let mut out = Vec::new();
    for (_, id) in hits {
        for _ in 0..repeat {
            out.push(id.clone());
        }
    }
    if out.is_empty() {
        return pick_n(rng_seed, &base_pool, 3);
    }
    out
}

// ---------------------------------------------------------------------------
// 模块初值
// ---------------------------------------------------------------------------

/// Modules.<theme> 的 current.module 初值。
///
/// 没有模块初值表：除 DicePredefines 外，所有模块字段在内容包里只有常量/候选池。
/// 形状照参考实现 modules/*.ts 的 toJSON 抄；数值能读 ModuleConsts 的就读包
/// （rogue_4 负重阈值 5/5、rogue_5 冻结费用档位数），读不到才用参考实现常量并注明。
fn module_state(
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
    unlocked: Option<&Value>,
) -> Value {
    let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) else {
        return json!({});
    };
    let mut out = Map::new();
    if module.table("SanCheck").is_some() {
        // 满灯火 100；官服抓包的 70 是难度灯火扣减（切片 172 不叠难度）。
        out.insert("san".into(), json!({ "sanity": 100 }));
    }
    if let Some(dice) = module.table("Dice") {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if module.table("Chaos").is_some() {
        // curMaxValue=4 来自参考实现（内容包只有 ChaosRanges 的 8/7/4 三档与 MaxChaosLevel=8，
        // 没有初值字段；先用参考实现值，等官服 createGame 抓包校正）。
        out.insert(
            "chaos".into(),
            json!({
                "value": 0,
                "level": 0,
                "curMaxValue": 4,
                "chaosList": [],
                "predict": "",
                "deltaChaos": { "dValue": 0, "preLevel": 0, "afterLevel": 0, "dChaos": [] },
                "lastBattleGain": 0,
            }),
        );
    }
    if module.table("TotemBuff").is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "rogue_3_totem_B_E2" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let (limit, over) = fragment_thresholds(&fragment);
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": over,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
                "inspirationUsed": 0,
                "battleInspirationUsed": 0,
            }),
        );
    }
    if module.table("Disaster").is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.table("NodeUpgrade").is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if let Some(copper) = module.table("Copper") {
        out.insert(
            "copper".into(),
            json!({
                "bag": {},
                "redrawCost": 2,
                "redrawFreeze": copper_freeze_slots(&copper),
                "redrawFreezeCnt": 0,
                "forcedRerollUses": {},
                "exchangeTransformed": [],
                "drawTimes": 0,
                "lowOnlyDraws": 0,
            }),
        );
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        // 天空（界园）八节照参考实现；candle 模块参考实现跳过（Candle 组件不需要下发状态）。
        out.insert(
            "sky".into(),
            json!({
                "zones": {},
                "activeZone": null,
                "returnZone": 0,
                "returnNode": null,
                "secretOnceUsed": [],
                "curNode": null,
                "allRewardDone": [],
                "enterCount": 0,
                "skyBattleWins": 0,
            }),
        );
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 20, "needConfirmStepZero": false }),
        );
    }
    if module.table("Weather").is_some() {
        out.insert(
            "weather".into(),
            json!({
                "currentMain": "",
                "currentSub": "",
                "eye": "",
                "effectArea": {},
                "weatherStep": 0,
            }),
        );
    }
    if module.table("Scrap").is_some() {
        out.insert(
            "scrap".into(),
            json!({
                "activeVehicle": { "isWalk": true },
                "inventory": {},
                "limit": 10,
            }),
        );
    }
    Value::Object(out)
}

/// Dice 初始个数：DicePredefines 里 (ModeId, ModeGrade, PredefinedId) 对得上的行，缺失为 1。
fn dice_predefine_count(
    dice: &Record<'_>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> i64 {
    let Some(rows) = dice.list("DicePredefines") else {
        return 1;
    };
    let want = mode_id(mode);
    let predefined = predefined.unwrap_or("");
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        if row.i64("ModeId") != Some(want) {
            continue;
        }
        if row.i64("ModeGrade").unwrap_or(0) != mode_grade {
            continue;
        }
        if row.str("PredefinedId").unwrap_or("") != predefined {
            continue;
        }
        return row.i64("InitialDiceCount").unwrap_or(1);
    }
    1
}

/// outer.<theme>.buff.unlocked 里某外 buff 是否已解锁（值可能是 1 / true / 对象）。
fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return false;
    };
    match map.get(buff_id) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().unwrap_or(1) > 0,
        Some(_) => true,
    }
}

/// 已解锁外 buff 的 display_dice_point 总和（「命运认同」初始掷骰次数+1）。
///
/// 官方 createGame 2/2 与同账号快照：predefine 1 + outbuff_38/43 各 1 = 3。
/// 只有 rogue_2 有 Dice 模块，其成长树在 CustomizeData.Rl02.Developments。
fn unlocked_dice_points(pkg: &Package, theme: &str, unlocked: Option<&Value>) -> i64 {
    if theme != "rogue_2" {
        return 0;
    }
    let Some(map) = unlocked.and_then(Value::as_object) else {
        return 0;
    };
    if map.is_empty() {
        return 0;
    }
    let Some(root) = pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable") else {
        return 0;
    };
    let Some(developments) = root
        .table("CustomizeData")
        .and_then(|customize| customize.table("Rl02"))
        .and_then(|rl02| rl02.list("Developments"))
    else {
        return 0;
    };
    let mut total = 0;
    for i in 0..developments.len() {
        let Some(row) = developments.table(i) else {
            continue;
        };
        let Some(node_id) = row.str("Key") else {
            continue;
        };
        if !buff_unlocked(unlocked, node_id) {
            continue;
        }
        let Some(value) = row.table("Value") else {
            continue;
        };
        let Some(display) = value.list("BuffDisplayInfo") else {
            continue;
        };
        for j in 0..display.len() {
            let Some(item) = display.table(j) else {
                continue;
            };
            if item.str("DisplayType") != Some("display_dice_point") {
                continue;
            }
            total += item.i64("DisplayNum").unwrap_or(0);
        }
    }
    total
}

/// rogue_4 思维负荷阈值：内容包 ModuleConsts 明确给 5/5（参考实现硬编码 3/4 已过时）。
fn fragment_thresholds(fragment: &Record<'_>) -> (i64, i64) {
    let Some(consts) = fragment.table("ModuleConsts") else {
        return (5, 5);
    };
    let limit = consts.i64("LimitWeightThresholdValue").unwrap_or(5);
    let over = consts.i64("OverWeightThresholdValue").unwrap_or(5);
    (limit, over)
}

/// rogue_5 重抽冻结档位数：ModuleConsts.CopperDrawFreezeCostCount 的长度（本包 [1,5] → 2）。
fn copper_freeze_slots(copper: &Record<'_>) -> i64 {
    let Some(consts) = copper.table("ModuleConsts") else {
        return 2;
    };
    consts
        .list("CopperDrawFreezeCostCount")
        .map(|list| list.len() as i64)
        .unwrap_or(2)
}

// ---------------------------------------------------------------------------
// 事件与状态小工具
// ---------------------------------------------------------------------------

/// 开局 pending 事件：{index:"e_N", type, content}，N 从 0 开始。
fn pending_event(event_type: &str, step: i64, content: Value) -> Value {
    json!({
        "index": format!("e_{}", step - 1),
        "type": event_type,
        "content": content,
    })
}

/// 当前对局主题（NONE/空态返回 None）。
fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get(&["rlv2", "current", "game", "theme"])
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|theme| !theme.is_empty())
}

/// 开局支援场景 id：rogue_1 没有 ro 前缀（scene_startbuff_enter），其余 scene_ro<N>_startbuff_enter。
fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

/// 开局支援的三个选项：从该主题 choice_*startbuff_* 里确定性取 3 个（rogue_6 只取 1..6，
/// 与参考实现一致——它的基础支援选项就是 6 个）。
fn startbuff_choices(pkg: &Package, theme: &str, detail: &Record<'_>, now: i64) -> Value {
    let _ = pkg;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(choices) = detail.list("Choices") {
        for i in 0..choices.len() {
            let Some(entry) = choices.table(i) else {
                continue;
            };
            let Some(key) = entry.str("Key") else {
                continue;
            };
            if !key.contains("startbuff") {
                continue;
            }
            if theme == "rogue_6" {
                let suffix = key.rsplit('_').next().unwrap_or("");
                match suffix.parse::<i64>() {
                    Ok(num) if num > 6 => continue,
                    Ok(_) => {}
                    Err(_) => continue,
                }
            }
            candidates.push(key.to_string());
        }
    }
    candidates.sort();
    let picked = pick_n(seed(now, theme, "startbuff"), &candidates, 3);
    let mut map = Map::new();
    for id in picked {
        map.insert(id, json!(1));
    }
    Value::Object(map)
}

// ---------------------------------------------------------------------------
// 战斗奖励领取与结束（切片 178）
// ---------------------------------------------------------------------------

const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

/// 内容包 Items 字典里某件集成战略物品的类型枚举名（未收录 → None，按 NONE 处理）。
///
/// Items 是 Detail 上的 dict<string, RoguelikeGameItemData>，dtnext-data 只暴露 list 视图
/// （List 元素是 {Key, Value}），故逐行线性查找；每个主题最多 366 行，领取一次最多查 2 件。
fn roguelike_item_type(pkg: &Package, detail: &Record<'_>, item_id: &str) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        if entry.str("Key") != Some(item_id) {
            continue;
        }
        let value = entry.table("Value")?;
        let kind = value.i64("Type").unwrap_or(0);
        return pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_string);
    }
    None
}

/// 玩家 property 子对象里的一个 i64 字段加值（字段缺失按 0）。
fn add_property_i64(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    if let Some(obj) = player.get_mut("property").and_then(Value::as_object_mut) {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur.saturating_add(amount)));
    }
}

/// 玩家 property.hp 的 current/max 加值（先读后写，缺失子对象时不动）。
fn add_hp(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let mut hp = hp;
    let cur = hp.get(key).and_then(Value::as_i64).unwrap_or(0);
    hp.insert(key.to_string(), json!(cur.saturating_add(amount)));
    if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
        prop.insert("hp".into(), Value::Object(hp));
    }
}

/// property.hp.current 夹到 hp.max（官方 addHp 之后 clampHpCurrent）。
fn clamp_hp_current(player: &mut Value) {
    let Some(hp) = player
        .get("property")
        .and_then(|p| p.get("hp"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let max = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
    let cur = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
    if cur > max {
        let mut hp = hp;
        hp.insert("current".into(), json!(max));
        if let Some(prop) = player.get_mut("property").and_then(Value::as_object_mut) {
            prop.insert("hp".into(), Value::Object(hp));
        }
    }
}

/// 当前对局背包 inventory 子对象（rlv2.current.inventory，缺失/坏形状时按官方空态补建）。
///
/// 注意：inv 与 player 是 current 下的兄弟节点（真实存档 current 键序为
/// player,record,map,inventory,game,troop,buff,module），不要写进 player 里。
fn inventory_obj(current: &Value) -> Value {
    match current.get("inventory") {
        Some(inv) if inv.is_object() => inv.clone(),
        _ => json!({}),
    }
}

/// 藏品类物品入账：inventory.relic 的槽位 r_0/r_1/...（官方首件是 r_0）。
fn add_inventory_relic(current: &mut Value, relic_id: &str, now: i64) {
    if relic_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut relics = inv
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relics.keys(), "r_", 0);
    relics.insert(
        index.clone(),
        json!({ "index": index, "id": relic_id, "count": 1, "ts": now }),
    );
    inv["relic"] = Value::Object(relics);
    current["inventory"] = inv;
}

/// 机制物品计数（官方钥匙/战术道具/定制券等都记在 inventory.consumable[id]，有 0 下限）。
fn consumable_add(current: &mut Value, item_id: &str, count: i64) {
    if item_id.is_empty() || count == 0 {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut consumable = inv
        .get("consumable")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = consumable.get(item_id).and_then(Value::as_i64).unwrap_or(0);
    consumable.insert(
        item_id.to_string(),
        json!(before.saturating_add(count).max(0)),
    );
    inv["consumable"] = Value::Object(consumable);
    current["inventory"] = inv;
}

/// 招募券入账到 inventory.recruit 的槽位 t_1/t_2/...（不生成 pending）。
///
/// 商店购买与战斗奖励共用同一槽位规则；调用方决定随后是否直接激活候选
/// （商店）或只插入 RECRUIT 待办（战斗奖励）。
fn add_recruit_ticket_entry(current: &mut Value, ticket_id: &str, now: i64) -> String {
    let mut inv = inventory_obj(current);
    let mut recruit = inv
        .get("recruit")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(recruit.keys(), "t_", 1);
    recruit.insert(
        index.clone(),
        json!({
            "index": index,
            "id": ticket_id,
            "state": 0,
            "list": [],
            "result": null,
            "ts": now,
            "from": "shop",
            "mustExtra": 0,
            "needAssist": false,
        }),
    );
    inv["recruit"] = Value::Object(recruit);
    current["inventory"] = inv;
    index
}

/// 主动道具入账：官方商店抓包为 `inventory.trap` 单对象。
fn add_active_tool(current: &mut Value, item_id: &str, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    inv["trap"] = json!({
        "index": item_id,
        "id": item_id,
        "count": 1,
        "ts": now,
    });
    current["inventory"] = inv;
}

/// 探索工具入账：`inventory.exploreTool` 的 e_0/e_1... 槽位（无官方商店样本，C）。
fn add_explore_tool(current: &mut Value, item_id: &str, count: i64, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut tools = inv
        .get("exploreTool")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(tools.keys(), "e_", 0);
    tools.insert(
        index.clone(),
        json!({ "index": index, "id": item_id, "count": count, "ts": now }),
    );
    inv["exploreTool"] = Value::Object(tools);
    current["inventory"] = inv;
}

/// r4 构想碎片入账：`module.fragment.fragments` 的 f_N 槽位。
///
/// 抓包确认字段形状（used/ts/weight/value/ei）；weight 1..5、value 1..4 的官方
/// 分布未取证，这里按 (now,id) 确定性派生，保持 WAL 重放一致。
fn add_shop_fragment(current: &mut Value, theme: &str, item_id: &str, now: i64) {
    if item_id.is_empty() {
        return;
    }
    let Some(module) = current.get_mut("module").and_then(Value::as_object_mut) else {
        return;
    };
    let mut fragment = module
        .get("fragment")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(|| {
            json!({
                "totalWeight": 0,
                "limitWeight": 10,
                "overWeight": 0,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
            })
            .as_object()
            .cloned()
            .unwrap_or_default()
        });
    let mut fragments = fragment
        .get("fragments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(fragments.keys(), "f_", 1);
    let mut rng = SeededRng::new(seed(now, theme, &format!("shop-fragment|{item_id}")));
    let weight = 1 + rng_below(&mut rng, 5) as i64;
    let value = 1 + rng_below(&mut rng, 4) as i64;
    fragments.insert(
        index.clone(),
        json!({
            "index": index,
            "id": item_id,
            "used": false,
            "ts": now,
            "weight": weight,
            "value": value,
            "ei": -1,
        }),
    );
    fragment.insert("fragments".into(), Value::Object(fragments));
    module.insert("fragment".into(), Value::Object(fragment));
}

/// 招募券入账：inventory.recruit 的槽位 t_1/t_2/...，并前插 RECRUIT pending 事件。
///
/// 官方抓包（chooseBattleReward 2025-01-20T08-26-03）：选到招募券时 inventory.recruit 新增
/// t_N（state=1 且 list 是服务端摇出的候选），pending 头部插入
/// {index:"e_N",type:"RECRUIT",content:{recruit:{ticket:"t_N"}}}。
/// 本实现没有候选生成器（招募流程未实现），只按「开局券」形状写 state=0/list=[]，
/// 由后续招募端点补齐候选（WEAK）。
fn gain_recruit_ticket(
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    ticket_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let index = add_recruit_ticket_entry(current, ticket_id, now);
    if let Some(ticket) = current
        .get_mut("inventory")
        .and_then(|inv| inv.get_mut("recruit"))
        .and_then(|recruit| recruit.get_mut(index.as_str()))
    {
        ticket["from"] = json!("battle");
    }
    let event_index = next_event_index(state)?;
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_index}"),
            "type": "RECRUIT",
            "content": { "recruit": { "ticket": index } },
        }),
    );
    player["pending"] = Value::Array(pending);
    Ok(())
}

/// 招募链结果（切片 184）：顶层 chars + 是否真的改了档（false = 200 空 delta，不写 WAL）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecruitOutcome {
    /// recruitChar 成功时返回的 chars（官方是完整养成结构的单元素数组）。
    pub chars: Vec<Value>,
    /// 是否真的写了状态；false 时 shard 不写 WAL。
    pub changed: bool,
}

impl RecruitOutcome {
    fn empty() -> Self {
        Self {
            chars: Vec::new(),
            changed: false,
        }
    }
}

/// 招募候选的希望在内容包里没有表（report §3 / tmp/s185 NOTES 标 WEAK）：
/// rogue_5/6 是 [0,0,0,0,2,6]，其余主题 [0,0,0,2,3,6]（参考实现 recruit.ts:221-233）。
fn recruit_population_for(theme: &str, rarity_idx: i64) -> i64 {
    let table = if theme == "rogue_5" || theme == "rogue_6" {
        [0, 0, 0, 0, 2, 6]
    } else {
        [0, 0, 0, 2, 3, 6]
    };
    if rarity_idx < 0 {
        return 0;
    }
    table.get(rarity_idx as usize).copied().unwrap_or(0)
}

/// RecruitTickets / UpgradeTickets 的条目（都是 dict<string, Data>，dtnext-data 只暴露 list 视图）。
fn recruit_ticket_info<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<Record<'a>> {
    for field in ["RecruitTickets", "UpgradeTickets"] {
        let Some(list) = detail.list(field) else {
            continue;
        };
        for i in 0..list.len() {
            let Some(entry) = list.table(i) else { continue };
            if entry
                .str("Key")
                .map(|key| key == ticket_id)
                .unwrap_or(false)
            {
                return entry.table("Value");
            }
        }
    }
    None
}

fn list_contains_i64(list: &List<'_>, value: i64) -> bool {
    for i in 0..list.len() {
        if list.i64(i) == Some(value) {
            return true;
        }
    }
    false
}

/// 招募券的 ProfessionList 是 ProfessionID 枚举（WARRIOR=0/SNIPER=1/TANK=2/...），
/// 而 character_table.Characters[].Profession 是 ProfessionCategory 位掩码（1<<ProfessionID，
/// 如 CASTER=32）。两者不能直接相等比较，先折成位掩码再按位匹配。
fn profession_mask(list: &List<'_>) -> i64 {
    let mut mask = 0i64;
    for i in 0..list.len() {
        if let Some(id) = list.i64(i) {
            if (0..63).contains(&id) {
                mask |= 1i64 << id;
            }
        }
    }
    mask
}

/// 存档里的数值可能是整数或浮点（favorPoint 历史数据有过小数）；客户端只接受 int。
fn value_round_i64(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number.round() as i64))
        .unwrap_or(0)
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// 主账号干员 → 招募候选（官方抓包 res1049：候选是源干员字段的裁剪拷贝，
/// 保留 skills/equip/currentEquip，去掉 gainTime/voiceLan/currentTmpl/tmpl）。
fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity_idx: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Value {
    let source_evolve = source
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.get("level").and_then(Value::as_i64).unwrap_or(1);
    let mut exp = source.get("exp").and_then(Value::as_i64).unwrap_or(0);
    // 首次招募精二干员：官方降为精一满级（参考实现 recruit.ts:424-431；抓包 res1049 候选 26）。
    if source_evolve == 2 {
        evolve_phase = 1;
        exp = 0;
        if rarity_idx >= 0 {
            level = max_levels
                .get(rarity_idx as usize)
                .and_then(|row| row.get(1))
                .copied()
                .unwrap_or(1);
        }
    }
    let mut obj = Map::new();
    obj.insert("instId".into(), json!(index.to_string()));
    obj.insert(
        "charId".into(),
        json!(source.get("charId").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("type".into(), json!("NORMAL"));
    obj.insert(
        "favorPoint".into(),
        json!(source.get("favorPoint").map(value_round_i64).unwrap_or(0)),
    );
    obj.insert(
        "potentialRank".into(),
        json!(source
            .get("potentialRank")
            .and_then(Value::as_i64)
            .unwrap_or(0)),
    );
    obj.insert(
        "mainSkillLvl".into(),
        json!(source
            .get("mainSkillLvl")
            .and_then(Value::as_i64)
            .unwrap_or(1)),
    );
    obj.insert(
        "skin".into(),
        json!(source.get("skin").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("level".into(), json!(level));
    obj.insert("exp".into(), json!(exp));
    obj.insert("evolvePhase".into(), json!(evolve_phase));
    obj.insert(
        "defaultSkillIndex".into(),
        json!(source
            .get("defaultSkillIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)),
    );
    obj.insert(
        "skills".into(),
        source.get("skills").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert("upgradeLimited".into(), json!(true));
    obj.insert("upgradePhase".into(), json!(0));
    obj.insert("isUpgrade".into(), json!(false));
    obj.insert("isCure".into(), json!(false));
    obj.insert("population".into(), json!(population.max(0)));
    obj.insert(
        "charBuff".into(),
        source.get("charBuff").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert(
        "troopInstId".into(),
        json!(source
            .get("instId")
            .map(value_to_string)
            .unwrap_or_default()),
    );
    for key in ["master", "equip", "currentEquip"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() {
                obj.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(obj)
}

/// /rlv2/activeRecruitTicket（切片 184）：state0 → 1，生成候选 list 并前插 RECRUIT pending。
///
/// 候选池是主账号 troop.chars（非对局内 troop），按票的 ProfessionList/RarityList 过滤；
/// 随机只有 FREE（extraFreeRarity 命中项里挑一个）与 THIRD_LOW（稀有度第 3 低），
/// 用 now+theme+票号派生 FNV 种子（禁止 rand()；WAL 重放 record.ts 复算一致）。
pub fn active_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if ticket_state != 0 {
        return Ok(false);
    }
    let ticket_id = ticket
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(info) = recruit_ticket_info(&detail, &ticket_id) else {
        return Ok(false);
    };
    let Some(professions) = info.list("ProfessionList") else {
        return Ok(false);
    };
    if professions.is_empty() {
        return Ok(false);
    }
    let Some(rarities) = info.list("RarityList") else {
        return Ok(false);
    };
    let professions = profession_mask(&professions);
    if professions == 0 {
        return Ok(false);
    }
    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let mut rows: Vec<(i64, Value)> = Vec::new();
    if let Some(chars) = state
        .get(&["troop", "chars"])
        .and_then(|value| value.as_object().cloned())
    {
        let mut entries: Vec<(i64, String, Value)> = chars
            .into_iter()
            .map(|(key, value)| (key.parse::<i64>().unwrap_or(i64::MAX), key, value))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        for (_, _, source) in entries {
            let Some(char_id) = source.get("charId").and_then(Value::as_str) else {
                continue;
            };
            let Some(data) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
                continue;
            };
            let profession = data.i64("Profession").unwrap_or(-1);
            let rarity = data.i64("Rarity").unwrap_or(-1);
            if (profession & professions) == 0 {
                continue;
            }
            if !list_contains_i64(&rarities, rarity) {
                continue;
            }
            let population = recruit_population_for(&theme, rarity);
            let index = rows.len();
            rows.push((
                rarity,
                build_recruit_candidate(&source, index, rarity, population, &max_levels),
            ));
        }
    }
    // FREE：extraFreeRarity 命中的候选中按确定性 rng 挑一个（参考实现用 random()，这里不能）。
    let free_rarities: Vec<i64> = info
        .list("ExtraFreeRarity")
        .map(|list| {
            (0..list.len())
                .filter_map(|i| list.i64(i))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !free_rarities.is_empty() {
        let candidates: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, (rarity, _))| free_rarities.contains(rarity))
            .map(|(index, _)| index)
            .collect();
        if !candidates.is_empty() {
            let mut rng = SeededRng::new(seed(now, &theme, &format!("recruit-active|{id}")));
            let pick = (rng.next_f64() * candidates.len() as f64) as usize;
            let picked = candidates[pick.min(candidates.len() - 1)];
            rows[picked].1["type"] = json!("FREE");
            rows[picked].1["population"] = json!(0);
        }
    }
    // THIRD_LOW：按稀有度升序第 3 个（稳定排序，同稀有度保持候选顺序）。
    if rows.len() >= 3 {
        let rarities: Vec<i64> = rows.iter().map(|(rarity, _)| *rarity).collect();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|index| (rarities[*index], *index));
        let third = order[2];
        rows[third].1["type"] = json!("THIRD_LOW");
    }
    let list: Vec<Value> = rows.into_iter().map(|(_, value)| value).collect();
    ticket["state"] = json!(1);
    ticket["list"] = Value::Array(list);
    ticket["result"] = json!(null);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let event_index = next_event_index(state)?;
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_index}"),
            "type": "RECRUIT",
            "content": { "recruit": { "ticket": id } },
        }),
    );
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

/// /rlv2/recruitChar（切片 184）：state1 → 2，扣希望、移除该票 RECRUIT、troop.chars 入队。
///
/// 候选已在 active 落档，这里只做选择消费（抓包 res1051）：chars[0] 是候选原样（instId 保留
/// 选项号），troop.chars 用 1 基顺序号新增并去掉 isUpgrade/isCure/population/troopInstId。
pub fn recruit_char(
    state: &mut PlayerState,
    ticket_index: &str,
    option_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if ticket_state == 2 {
        let result = ticket.get("result").cloned().unwrap_or(Value::Null);
        if result.is_null() {
            return Ok(RecruitOutcome::empty());
        }
        return Ok(RecruitOutcome {
            chars: vec![result],
            changed: false,
        });
    }
    if ticket_state != 1 {
        return Ok(RecruitOutcome::empty());
    }
    let Some(list) = ticket.get("list").and_then(Value::as_array) else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut result) = list
        .iter()
        .find(|item| item.get("instId").and_then(Value::as_str) == Some(option_id))
        .cloned()
    else {
        return Ok(RecruitOutcome::empty());
    };
    // 官方 chars[].instId 就是请求的 optionId（候选序号）；防御性补齐。
    result["instId"] = json!(option_id);
    let cost = result
        .get("population")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let hope = player
        .get("property")
        .and_then(|property| property.get("population"))
        .cloned();
    let max_hope = hope
        .as_ref()
        .and_then(|value| value.get("max"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let used_hope = hope
        .as_ref()
        .and_then(|value| value.get("cost"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let available = max_hope.saturating_sub(used_hope);
    if cost > available {
        return Err(RuleError::bad_request(format!(
            "希望不足：招募需要 {cost}，当前可用 {available}"
        )));
    }
    if cost > 0 {
        let mut hope = hope.unwrap_or_else(|| json!({ "cost": 0, "max": 0 }));
        hope["cost"] = json!(used_hope.saturating_add(cost));
        if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
            property.insert("population".into(), hope);
        }
    }
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = troop
        .get("chars")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let troop_no = troop_chars.len() as i64 + 1;
    let mut troop_char = result.clone();
    if let Some(object) = troop_char.as_object_mut() {
        for key in ["isUpgrade", "isCure", "population", "troopInstId"] {
            object.remove(key);
        }
        object.insert("instId".into(), json!(troop_no));
    }
    troop_chars.insert(troop_no.to_string(), troop_char);
    troop["chars"] = Value::Object(troop_chars);
    current["troop"] = troop;
    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["result"] = result.clone();
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.retain(|event| {
        let is_recruit = event.get("type").and_then(Value::as_str) == Some("RECRUIT");
        let same_ticket = event
            .get("content")
            .and_then(|content| content.get("recruit"))
            .and_then(|recruit| recruit.get("ticket"))
            .and_then(Value::as_str)
            == Some(ticket_index);
        !(is_recruit && same_ticket)
    });
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    state.set_value(&["rlv2", "current", "troop"], troop)?;
    Ok(RecruitOutcome {
        chars: vec![result],
        changed: true,
    })
}

/// /rlv2/closeRecruitTicket（切片 184）：state≠3 → 3、list=[]；票保留，pending 按参考保留。
pub fn close_recruit_ticket(state: &mut PlayerState, id: &str) -> Result<bool, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    if ticket.get("state").and_then(Value::as_i64) == Some(3) {
        return Ok(false);
    }
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

/// /rlv2/diceChoice（切片 186）：DICE pending 的 LEAVE / REROLL。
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
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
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
            let inventory_before = current.get("inventory").cloned();
            let module_before = current.get("module").cloned();
            let buff_before = current.get("buff").cloned();
            let mut troop_changed = false;
            if let Some(mutation) = old_result.get("mutation") {
                troop_changed = apply_dice_mutation(&mut current, mutation);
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
            for reward in rewards {
                grant_reward_item(
                    state,
                    pkg,
                    &theme,
                    &detail,
                    &mut player,
                    &mut current,
                    &reward,
                    now,
                )?;
            }
            // 发奖可能前插 RECRUIT pending，必须在发奖后重新读 pending，再按事件 index 移除 DICE。
            let mut pending = player
                .get("pending")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(pos) = pending.iter().position(|event| {
                event.get("index").and_then(Value::as_str) == Some(event_index.as_str())
                    && event.get("type").and_then(Value::as_str) == Some("DICE")
            }) {
                pending.remove(pos);
            }
            // r2 灯火检定来源的商店刷新：DICE LEAVE 时才真正换货并消耗 refreshCnt。
            // dnExt 只保存目标商店事件 index，重放时 refreshShop → diceChoice 仍按原顺序生效。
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
                    if let Some(rebuilt) = rebuild_shop_for_event(
                        state,
                        now,
                        &theme,
                        &detail,
                        &current,
                        shop_event_index,
                        1,
                    ) {
                        if let Some(shop_event) = pending.iter_mut().find(|event| {
                            event.get("index").and_then(Value::as_str)
                                == Some(refresh_target.as_str())
                        }) {
                            replace_shop_content(shop_event, rebuilt);
                        }
                    }
                    crate::ext::ext_remove(state, &["rlv2", "shopRefresh"])?;
                }
            }
            let next_state = if pending.is_empty() {
                "WAIT_MOVE"
            } else {
                "PENDING"
            };
            player["state"] = json!(next_state);
            player["pending"] = Value::Array(pending);
            current["player"] = player;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            state.set_value(&["rlv2", "current", "player"], player)?;
            if troop_changed {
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
            Ok(true)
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
            let new_result = dice_reroll_result(
                pkg,
                &theme,
                now,
                &event_index,
                history_len,
                &current,
                &detail,
                &old_result,
            );
            dice["result"] = new_result;
            dice["_history"] = Value::Array(history);
            dice["rerollCount"] = json!((reroll_count - 1).max(0));
            // 「自我审视」是本局限一次的能力：用过即写 run 级标记（随 player 持久化）。
            player["diceRerollUsed"] = json!(true);
            event["content"]["dice"] = dice;
            if let Some(module_dice) = module.get_mut("dice").and_then(Value::as_object_mut) {
                module_dice.insert("count".into(), json!(dice_count - 1));
            }
            let mut pending = pending;
            pending[0] = event;
            player["state"] = json!("PENDING");
            player["pending"] = Value::Array(pending);
            current["player"] = player;
            current["module"] = module;
            let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
            let module = current.get("module").cloned().unwrap_or_else(|| json!({}));
            state.set_value(&["rlv2", "current", "player"], player)?;
            state.set_value(&["rlv2", "current", "module"], module)?;
            Ok(true)
        }
        other => Err(RuleError::bad_request(format!(
            "未知的骰子选项：{other}（仅 LEAVE/REROLL）"
        ))),
    }
}

/// 把 DICE result.mutation 写进对局 troop：chars 是 troop.chars 的 instId 字符串键。
///
/// 每名干员最多一种排异（参考实现 buff.ts gainMutation）；charBuff 非空时跳过（WEAK）。
fn apply_dice_mutation(current: &mut Value, mutation: &Value) -> bool {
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
        return false;
    }
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let Some(mut troop_chars) = troop.get("chars").and_then(Value::as_object).cloned() else {
        return false;
    };
    let mut changed = false;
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
        changed = true;
    }
    if changed {
        troop["chars"] = Value::Object(troop_chars);
        current["troop"] = troop;
    }
    changed
}

/// module.dice.id → Dice.DiceFaceCount；读不到时按官方抓包常见值 6 面回退（WEAK）。
fn dice_face_count(pkg: &Package, theme: &str, dice_id: &str) -> i64 {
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
fn sancheck_group(pkg: &Package, theme: &str, san: i64) -> Option<String> {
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

/// CHALLENGE（深海）灯火档 = 基础灯火组 +18（g1..g4 → g19..g22；抓包 run2 一局）。
fn challenge_group(group: &str) -> Option<String> {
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
fn group_for_choice(pkg: &Package, theme: &str, choice: &str) -> Option<String> {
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
fn free_reroll_available(unlocked: Option<&Value>, player: &Value) -> bool {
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
fn virtue_pool(detail: &Record<'_>, theme: &str) -> Vec<String> {
    let Some(rows) = detail.list("SquadBuffData") else {
        return Vec::new();
    };
    let prefix = format!("{theme}_virtue_");
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else {
            continue;
        };
        if let Some(key) = row.str("Key") {
            if key.starts_with(&prefix) {
                out.push(key.to_string());
            }
        }
    }
    out
}

/// 统一投点 + 档位选择 + 效果生成。
///
/// - 面数：module.dice.id → DiceFaceCount（空 id 回退 6）；
/// - 档位：组内 DicePointMax 升序取第一个 roll<=max（19/19 抓包），无候选回退最大档；
/// - 效果：MUTATION 按 DiceResultClass 取 1/2 名未排异干员 + 同事件共用一个排异 id；
///   VIRTUE 从启示池抽 1 个（result.virtue 为 string[]）。
///
/// seed_key 由调用方给（dice|<seq> / dice-reroll|<index>|<hist>|<group>），
/// now+theme+seed_key 全由持久化输入派生，WAL 重放一致。
fn roll_dice_result(
    pkg: &Package,
    theme: &str,
    now: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    seed_key: &str,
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
            let pool = mutation_pool(detail);
            let mutation = pick_n(
                seed(now, theme, &format!("dice-mutation-id|{seed_key}")),
                &pool,
                1,
            );
            if let (Some(mutation_id), false) = (mutation.first(), chars.is_empty()) {
                result.insert(
                    "mutation".into(),
                    json!({ "id": mutation_id, "chars": chars }),
                );
            }
        } else if show == DICE_SHOW_VIRTUE {
            let pool = virtue_pool(detail, theme);
            let virtue = pick_n(
                seed(now, theme, &format!("dice-virtue|{seed_key}")),
                &pool,
                1,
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
    let (_, mut result) = roll_dice_result(pkg, theme, now, current, detail, &group, &seed_key);
    if let Some(reward) = old_result.get("reward") {
        result.insert("reward".into(), reward.clone());
    }
    Value::Object(result)
}

/// 发放一件战斗奖励物品（官方分发表按 items[id].type 走，参考实现 inventory.ts:338-680）。
///
/// 已落地类型：GOLD/HP/HPMAX/POPULATION/EXP/SQUAD_CAPACITY/SHIELD/KEY_POINT/DICE_POINT/
/// RELIC/RECRUIT_TICKET/UPGRADE_TICKET/LOCKED_TREASURE/CAPSULE/BP_POINT；
/// 机制计数类（ACTIVE_TOOL/CUSTOM_TICKET/FRAGMENT 等）统一落 inventory.consumable（WEAK：
/// rogue_4 构想按缕存在 module.fragment，本实现没有该模块的状态机）。
fn grant_reward_item(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    item: &Value,
    now: i64,
) -> Result<(), RuleError> {
    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
    let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
    let actual = item.get("_actual_id").and_then(Value::as_str);
    let kind = roguelike_item_type(pkg, detail, id).unwrap_or_else(|| "NONE".to_string());
    match kind.as_str() {
        "GOLD" => add_property_i64(player, "gold", count),
        "HP" => {
            add_hp(player, "current", count);
            clamp_hp_current(player);
        }
        "HPMAX" => {
            add_hp(player, "current", count);
            add_hp(player, "max", count);
        }
        "POPULATION" => {
            let key = if count >= 0 { "max" } else { "cost" };
            let delta = if count >= 0 { count } else { -count };
            if let Some(property) = player.get("property").and_then(Value::as_object).cloned() {
                let mut property = property;
                let mut pop = property
                    .get("population")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let cur = pop.get(key).and_then(Value::as_i64).unwrap_or(0);
                pop.insert(key.to_string(), json!(cur.saturating_add(delta)));
                property.insert("population".into(), Value::Object(pop));
                player["property"] = Value::Object(property);
            }
        }
        "EXP" => {
            let rows = player_level_table(detail);
            add_property_i64(player, "exp", count);
            if let Some(mut property) = player.get("property").and_then(Value::as_object).cloned() {
                let mut level = property.get("level").and_then(Value::as_i64).unwrap_or(1);
                let max_level = property
                    .get("maxLevel")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MAX);
                let mut exp = property.get("exp").and_then(Value::as_i64).unwrap_or(0);
                while level < max_level {
                    let Some(row) = rows.iter().find(|row| row.level == level + 1) else {
                        break;
                    };
                    if row.exp <= 0 || exp < row.exp {
                        break;
                    }
                    exp -= row.exp;
                    level += 1;
                    if row.population_up != 0 {
                        if let Some(pop) = property
                            .get("population")
                            .and_then(Value::as_object)
                            .cloned()
                        {
                            let mut pop = pop;
                            let cur = pop.get("max").and_then(Value::as_i64).unwrap_or(0);
                            pop.insert("max".into(), json!(cur.saturating_add(row.population_up)));
                            property.insert("population".into(), Value::Object(pop));
                        }
                    }
                    if row.squad_capacity_up != 0 {
                        let cur = property
                            .get("capacity")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        property.insert(
                            "capacity".into(),
                            json!(cur.saturating_add(row.squad_capacity_up)),
                        );
                    }
                    if row.max_hp_up != 0 {
                        if let Some(hp) = property.get("hp").and_then(Value::as_object).cloned() {
                            let mut hp = hp;
                            let cur = hp.get("max").and_then(Value::as_i64).unwrap_or(0);
                            hp.insert("max".into(), json!(cur.saturating_add(row.max_hp_up)));
                            let cur = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
                            hp.insert("current".into(), json!(cur.saturating_add(row.max_hp_up)));
                            property.insert("hp".into(), Value::Object(hp));
                        }
                    }
                }
                property.insert("level".into(), json!(level));
                property.insert("exp".into(), json!(exp));
                player["property"] = Value::Object(property);
            }
        }
        "SQUAD_CAPACITY" => add_property_i64(player, "capacity", count),
        "SHIELD" => add_property_i64(player, "shield", count),
        "RELIC" => add_inventory_relic(current, actual.unwrap_or(id), now),
        "LOCKED_TREASURE" => {
            // 官方钥匙路径：只有奖励带 _actual_id（客户端已开出的藏品 id）才扣钥匙并发藏品；
            // 没有 _actual_id 时秘匣留在背包等客户端后续开启（WEAK：骰子路径未实现）。
            if let Some(relic_id) = actual {
                let consts = detail.table("GameConst");
                let key_id = consts
                    .as_ref()
                    .and_then(|c| c.str("ChestKeyItemId"))
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{theme}_key"));
                let key_cnt = consts
                    .as_ref()
                    .and_then(|c| c.i64("ChestKeyCnt"))
                    .unwrap_or(1);
                let mut inv = inventory_obj(current);
                let mut consumable = inv
                    .get("consumable")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let have = consumable.get(&key_id).and_then(Value::as_i64).unwrap_or(0);
                if key_cnt > 0 && have >= key_cnt {
                    consumable.insert(key_id.clone(), json!(have - key_cnt));
                    inv["consumable"] = Value::Object(consumable);
                    current["inventory"] = inv;
                    add_inventory_relic(current, relic_id, now);
                }
            }
        }
        "RECRUIT_TICKET" | "UPGRADE_TICKET" | "CUSTOM_TICKET"
            if kind != "CUSTOM_TICKET" || id.ends_with("_candle") =>
        {
            gain_recruit_ticket(state, player, current, id, now)?;
        }
        "VISION" => {
            // 抗干扰指数是 module.vision 资源，不是背包消耗品（官方 inventory.ts:703）。
            if let Some(module) = current.get_mut("module") {
                let max = vision_max(pkg, theme);
                let value = vision_value(module) + count;
                set_vision_value(module, value, max);
            }
        }
        "KEY_POINT" | "ACTIVE_TOOL" | "CUSTOM_TICKET" | "FRAGMENT" | "TOTEM" | "TOTEM_EFFECT"
        | "SCRAP" | "COPPER" | "COPPER_BUFF" | "COPPER_DRAW_NUM" | "DIVINATION_KIT"
        | "EXPLORE_TOOL" | "MAX_WEIGHT" => {
            consumable_add(current, id, count);
        }
        "DICE_POINT" => {
            // module 与 buff 也是 current 的兄弟节点（官方存档形状）。
            if let Some(dice) = current
                .get_mut("module")
                .and_then(|m| m.get_mut("dice"))
                .and_then(Value::as_object_mut)
            {
                let cur = dice.get("count").and_then(Value::as_i64).unwrap_or(0);
                dice.insert("count".into(), json!((cur + count).max(0)));
            }
        }
        "CAPSULE" => {
            if !id.is_empty() {
                if let Some(buff) = current.get_mut("buff").and_then(Value::as_object_mut) {
                    buff.insert(
                        "capsule".into(),
                        json!({ "id": id, "ts": now, "active": false }),
                    );
                }
            }
        }
        "BP_POINT" => {
            let path = ["rlv2", theme, "bp", "point"];
            let refs: Vec<&str> = path.to_vec();
            let cur = state.get(&refs).and_then(|v| v.as_i64()).unwrap_or(0);
            state.set_value(&refs, json!(cur.saturating_add(count)))?;
        }
        "NONE" | "BAND" | "GROW_POINT" | "RL_BP" | "RL_GP" => {}
        _ => consumable_add(current, id, count),
    }
    Ok(())
}

/// 领取一组战斗奖励（/rlv2/chooseBattleReward，切片 178）。
///
/// 官方语义（docs/research/rlv2-combat-loop.md §2.3 + 76 份 choose 抓包）：
/// - 请求 {index,sub}：index 选组、sub 选组内子项（同组多子项只在「多张券二选一」出现）；
/// - 只把该组 done 置 1 并发该子项 items；已选组/未知组按参考实现静默返回（不改档，返回 false）；
/// - 返回 true 表示确实改了档，shard 只在 true 时写 WAL（QA20 M3）；
/// - 发到招募券时前插 RECRUIT pending；EXP 走无三星加成的升级循环。
pub fn choose_battle_reward(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    index: i64,
    sub: i64,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD"))
    else {
        return Ok(false);
    };
    let Some(rewards) = pending[pos]
        .get("content")
        .and_then(|c| c.get("battleReward"))
        .and_then(|b| b.get("rewards"))
        .and_then(Value::as_array)
        .cloned()
    else {
        return Ok(false);
    };
    let Some(group_pos) = rewards
        .iter()
        .position(|group| group.get("index").and_then(Value::as_i64) == Some(index))
    else {
        return Ok(false);
    };
    let group = &rewards[group_pos];
    if group.get("done").and_then(Value::as_i64).unwrap_or(0) != 0 {
        return Ok(false);
    }
    let Some(items) = group.get("items").and_then(Value::as_array) else {
        return Ok(false);
    };
    // QA19 M1：sub 必须精确命中组内 item；不允许回退 items.first()（参考实现 reward.ts:21-22 不匹配即 no-op）。
    let Some(item) = items
        .iter()
        .find(|item| item.get("sub").and_then(Value::as_i64) == Some(sub))
        .cloned()
    else {
        return Ok(false);
    };
    if let Some(group) = pending[pos]
        .get_mut("content")
        .and_then(|c| c.get_mut("battleReward"))
        .and_then(|b| b.get_mut("rewards"))
        .and_then(Value::as_array_mut)
        .and_then(|rewards| rewards.get_mut(group_pos))
    {
        group["done"] = json!(1);
    }
    player["pending"] = Value::Array(pending);
    grant_reward_item(
        state,
        pkg,
        &theme,
        &detail,
        &mut player,
        &mut current,
        &item,
        now,
    )?;
    // 漂流秘匣：选到 LOCKED_TREASURE 立刻开一次 g9 骰子（抓包 302/324：sub=1 的
    // rogue_2_treasure → count-1 且 pending[0]=DICE group9）；次数不足则不掷。
    let treasure = roguelike_item_type(
        pkg,
        &detail,
        item.get("id").and_then(Value::as_str).unwrap_or(""),
    )
    .unwrap_or_default();
    if theme.as_str() == "rogue_2" && treasure == "LOCKED_TREASURE" {
        let left = current
            .get("module")
            .and_then(|module| module.get("dice"))
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if left > 0 {
            if let Some(dice) = current
                .get_mut("module")
                .and_then(|module| module.get_mut("dice"))
                .and_then(Value::as_object_mut)
            {
                dice.insert("count".into(), json!(left - 1));
            }
            let seq = next_event_index(state)?;
            let content = dice_event_content(
                pkg,
                &theme,
                now,
                seq,
                &current,
                &detail,
                "rogue_2_dicegroup_9",
                false,
                0,
                Vec::new(),
            );
            let mut pending_now = player
                .get("pending")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let insert_at = pending_now
                .iter()
                .position(|event| {
                    event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD")
                })
                .unwrap_or(0);
            pending_now.insert(
                insert_at,
                json!({ "index": format!("e_{seq}"), "type": "DICE", "content": content }),
            );
            player["pending"] = Value::Array(pending_now);
            player["state"] = json!("PENDING");
            set_event_seq(state, seq + 1)?;
        }
    }
    current["player"] = player;
    // 选到抗干扰指数等奖励后按当前 cursor 重算可见列（官方 1681 vision2→3 扩列）。
    refresh_cursor_fog(state, &mut current)?;
    state.set_value(&["rlv2", "current"], current)?;
    Ok(true)
}

/// 结束战斗奖励界面（/rlv2/finishBattleReward，切片 178）。
///
/// 官方 51 份 finish 抓包：49 份 state=WAIT_MOVE + pending 清空并展开 map；另有 2 份在层终点
/// 立刻转入 PENDING（DICE/PREDICT）。层末判断与 leaveShop/selectChoice 共用同一 helper。
pub fn finish_battle_reward(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_REWARD"))
    else {
        return Err(RuleError::bad_request("当前没有待领取的战斗奖励"));
    };
    let event_index = pending[pos]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    pending.remove(pos);
    let has_battle_shop = pending
        .iter()
        .any(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_SHOP"));
    player["pending"] = Value::Array(pending);
    player["state"] = json!(if has_battle_shop {
        "PENDING"
    } else {
        "WAIT_MOVE"
    });

    let mut map_changed = false;
    let still_pending = player
        .get("pending")
        .and_then(Value::as_array)
        .map(|pending| !pending.is_empty())
        .unwrap_or(false);
    if !still_pending {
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
        if advance.map_changed {
            let mut pending = player
                .get("pending")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            pending.extend(advance.events);
            player["pending"] = Value::Array(pending);
            player["state"] = json!(advance.next_state);
        }
    }

    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    // 官方 1687/1701：清事件后按 visited ∪ [cursor_x, cursor_x+vision-1] 重算迷雾，
    // 可见的战斗节点补齐预分配关卡（第二场战斗可直接开）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, &mut refreshed)?;
        if map_changed || refreshed.get("map") != current.get("map") {
            state.set_value(&["rlv2", "current", "map"], refreshed["map"].clone())?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 场景选项结算（切片 182：/rlv2/selectChoice）
// ---------------------------------------------------------------------------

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
fn dice_event_content(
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
) -> Value {
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        now,
        current,
        detail,
        group,
        &format!("dice|{event_seq}"),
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
fn cursor_node_with_index(current: &Value) -> Option<(String, String, i64, i64, i64, Value)> {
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
fn cursor_node(current: &Value) -> Option<(String, Value)> {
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
fn merge_generated_zones(map: &mut Value, generated: &Value) {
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
struct LeaveAdvance {
    map_changed: bool,
    next_state: &'static str,
    events: Vec<Value>,
}

fn advance_after_node_leave(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> Result<LeaveAdvance, RuleError> {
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
    let generated = crate::rlv2_map::generate_zone(pkg, theme, next_zone, map_seed)?;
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
                ),
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        _ => {}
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

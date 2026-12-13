//! 建局投影：初始配置、主题局外默认值和开局事件。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use crate::workshop_synth::SeededRng;
use crate::RuleError;

use super::content::{band_ref_rows, relic_buffs, vec_strings};
use super::random::{pick_pool_n, pool_index};
use super::{
    blackstream_progress, caerula_progress, development, jiyuan_copper, mode_id, sami_chaos, seed,
    training_effects, RLV2_DETAILS, RLV2_MODULES, RLV2_TABLE,
};

/// 把请求里的 mode 归一为内容包的 ModeId 枚举名。接受枚举名，也接受数字字符串。
pub(super) fn normalize_mode_name(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_uppercase().as_str() {
        "EASY" | "1" => Some("EASY"),
        "NORMAL" | "2" => Some("NORMAL"),
        "MONTH_TEAM" | "5" => Some("MONTH_TEAM"),
        "CHALLENGE" | "6" => Some("CHALLENGE"),
        _ => None,
    }
}

/// 按 (ModeId, ModeGrade, PredefinedId) 三元组选 Init 行。
///
/// - NORMAL/EASY：ModeGrade 精确匹配，null 是独立的一行（按 0 比较，与参考实现一致）；
/// - MONTH_TEAM/CHALLENGE：ModeGrade 为 null，按 PredefinedId 匹配（month_team_N /
///   rogue_N_challenge_NN）。
pub(super) fn find_init_row<'a>(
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

/// 开局 property。hp.current/max 取 InitialHp/InitialMaxHp（MaxHp 为 null 时回退 Hp，
/// rogue_1 全表如此）；level/exp 不重置（官方 create 沿用上一局）。
pub(super) fn init_property(init: &Record<'_>, previous: Option<&Value>) -> Value {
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

/// 等价难度：Difficulties 里 ModeDifficulty 与 Grade 都对得上的行的 EquivalentGrade，
/// 缺失时退回请求难度（普通难度 grade 15 的官服抓包 equivalentGrade=15）。
pub(super) fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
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
pub(super) fn has_reached_zone3(record: &Value) -> bool {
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
pub(crate) fn ensure_outer_theme(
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
        if theme == "rogue_6" {
            if let Some(gate) = development::band_gate(&id) {
                let open = buff_unlocked(
                    outer.get("buff").and_then(|buff| buff.get("unlocked")),
                    gate,
                );
                band.insert(id, json!({"state": i64::from(open), "progress":null}));
                continue;
            }
        }
        if band.contains_key(&id) {
            continue;
        }
        let level = band_refs
            .iter()
            .find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level)
            .unwrap_or(0);
        let unlocked = match theme {
            "rogue_1" => level == 0 && id == "rogue_1_band_1",
            "rogue_2" => level == 0 && !caerula_progress::conditionally_unlocked_band(&id),
            "rogue_3" => id == "rogue_3_band_1",
            "rogue_6" => level == 0 && !blackstream_progress::conditional_band(&id),
            _ => level == 0,
        };
        band.insert(id, json!({"state": i64::from(unlocked), "progress": null}));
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

/// 只解析本次待选快照中的选项；优先按编号匹配，分队 ID 必须唯一。
pub(super) fn resolve_initial_relic<'a>(
    event: &'a Value,
    select: &str,
) -> Option<(&'a str, &'a Value)> {
    if select.is_empty() {
        return None;
    }
    let items = event["content"]["initRelic"]["items"].as_object()?;
    if let Some((key, item)) = items.get_key_value(select) {
        return Some((key.as_str(), item));
    }
    let mut matches = items.iter().filter(|(_, item)| item["id"].as_str() == Some(select));
    let (key, item) = matches.next()?;
    matches.next().is_none().then_some((key.as_str(), item))
}

/// GAME_INIT_RELIC 的候选 items（键 "0".."n"，值 {id,count:1}）。
///
/// 官方行为（抓包 + 参考实现）：collect.band 未初始化时全给；已初始化时只给已解锁
/// （state==1）的，而且进阶分队只保留每组最高阶（抓包里 22 个候选只剩 13 个：
/// 基础 10 + band_14/18/22）。这里两个条件都实现，fresh 账号因此只看到基础 10 个。
pub(super) fn init_relic_items(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    mode: &str,
) -> Value {
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let max_level: std::collections::HashMap<String, i64> = {
        let mut map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for (id, row) in &band_refs {
            if row.normal_band_id.is_empty()
                || theme == "rogue_2" && (!available(id) || !ids.contains(id))
            {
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
        if theme == "rogue_4" && mode == "NORMAL"
            && matches!(id.as_str(), "rogue_4_band_20" | "rogue_4_band_26" | "rogue_4_band_27")
        {
            if id == "rogue_4_band_20" && available(&id) {
                let unlocked = state.get(&["rlv2", "outer", theme, "buff", "unlocked"]);
                let granted = if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_75") {
                    "rogue_4_band_27"
                } else if buff_unlocked(unlocked.as_ref(), "rogue_4_outbuff_65") {
                    "rogue_4_band_26"
                } else {
                    &id
                };
                items.insert(slot.to_string(), json!({"id":granted,"count":1}));
                slot += 1;
            }
            continue;
        }
        if theme == "rogue_5" && matches!(id.as_str(), "rogue_5_band_3" | "rogue_5_band_4") {
            if id == "rogue_5_band_3" {
                let granted = training_effects::account_band(state, pkg, theme, &id).unwrap_or(&id);
                items.insert(slot.to_string(), json!({"id":granted,"count":1}));
                slot += 1;
            }
            continue;
        }
        if !band.is_empty() {
            if !available(&id) {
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
pub(super) fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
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
pub(super) fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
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

/// band 变体：内容包里存在 "<id>_<数字>" 形式的藏品时，按确定性种子选一个
/// （参考实现 pickBandGrant 对 rogue_5_band_23 这么做；其它 band 没有变体就原样返回）。
pub(super) fn pick_band_grant(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    now: i64,
    select: &str,
    pool_config: Option<&RunPoolConfig>,
) -> String {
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
    let Some(picked) = pool_index(&mut rng, &variants, pool_config, PoolKind::BandVariant) else {
        return relic_id.to_string();
    };
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

/// Modules.<theme> 的 current.module 初值。
///
/// 没有模块初值表：除 DicePredefines 外，所有模块字段在内容包里只有常量/候选池。
/// 形状照参考实现 modules/*.ts 的 toJSON 抄；数值能读 ModuleConsts 的就读包
/// （rogue_4 负重阈值 5/5、rogue_5 冻结费用档位数），读不到才用参考实现常量并注明。
pub(super) fn module_state(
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
        // 满灯火为 100，抓包中的 70 已扣除难度惩罚。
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
                "curMaxValue": sami_chaos::initial_threshold(pkg, mode, mode_grade),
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
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let limit = fragment.table("ModuleConsts")
            .and_then(|row| row.i64("LimitWeightThresholdValue")).unwrap_or(5);
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": limit * 3 / 2,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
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
    if module.table("Copper").is_some() {
        out.insert("copper".into(), jiyuan_copper::projection());
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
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
pub(super) fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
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

/// 开局支援场景 id：rogue_1 没有 ro 前缀（scene_startbuff_enter），其余 scene_ro<N>_startbuff_enter。
pub(super) fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

/// 开局支援的三个选项：从该主题 choice_*startbuff_* 里确定性取 3 个（rogue_6 只取 1..6，
/// 与参考实现一致——它的基础支援选项就是 6 个）。
pub(super) fn startbuff_choices(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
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
    let picked = pick_pool_n(
        seed(now, theme, "startbuff"),
        &candidates,
        3,
        pool_config,
        PoolKind::StartBuff,
    );
    let mut map = Map::new();
    for id in picked {
        map.insert(id, json!(1));
    }
    Value::Object(map)
}

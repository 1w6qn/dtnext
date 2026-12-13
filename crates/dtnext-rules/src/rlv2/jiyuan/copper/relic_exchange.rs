use super::*;
use crate::ext::{ext_get, ext_remove, ext_set};

const EXCHANGE: &[&str] = &["rlv2", "run", "jiyuanRelicExchange"];
const CUP: &str = "rogue_5_relic_legacy_120";
const LOCK: &str = "rogue_5_relic_farmer_1";
const UPGRADED_LOCK: &str = "rogue_5_relic_farmer_2";

enum Trade {
    Normal,
    FlowerFirst,
    FlowerSecond,
    FlowerThird,
}

impl Trade {
    fn from_choice(choice: &str) -> Option<Self> {
        match choice {
            "choice_ro5_sacrifice1_1" => Some(Self::Normal),
            "choice_ro5_sacrifice1_9" => Some(Self::FlowerFirst),
            "choice_ro5_sacrifice1_11" => Some(Self::FlowerSecond),
            "choice_ro5_sacrifice1_18" => Some(Self::FlowerThird),
            _ => None,
        }
    }

    fn origin(&self) -> &'static str {
        match self {
            Self::Normal => "scene_ro5_sacrifice1_enter",
            Self::FlowerFirst => "scene_ro5_sacrifice1_10",
            Self::FlowerSecond => "scene_ro5_sacrifice1_12",
            Self::FlowerThird => "scene_ro5_sacrifice1_19",
        }
    }

    fn result(&self, variant: usize) -> (String, String) {
        // 普通、稀有、珍奇、桂花杯、易锁的结果幕按内容包对应的剧情文本排列。
        let results = match self {
            Self::Normal => [(2, 2), (3, 3), (4, 4), (6, 6), (7, 7)],
            Self::FlowerFirst => [(11, 10), (13, 12), (17, 16), (15, 14), (16, 15)],
            Self::FlowerSecond => [(18, 17), (21, 20), (22, 21), (23, 22), (24, 23)],
            Self::FlowerThird => [(25, 24), (27, 25), (28, 26), (29, 27), (30, 28)],
        };
        let (scene, choice) = results[variant];
        (
            format!("scene_ro5_sacrifice1_{scene}"),
            format!("choice_ro5_sacrifice1_{choice}"),
        )
    }
}

fn rarity(detail: &Record<'_>, id: &str) -> Option<i64> {
    let item = crate::rlv2::scrap::row(detail, "Items", id)?;
    if item.i64("Type") != Some(9) || item.bool("CanSacrifice") != Some(true) {
        return None;
    }
    item.i64("Rarity").filter(|rarity| matches!(rarity, 2..=4))
}

fn inventory_ids(current: &Value) -> impl Iterator<Item = &str> {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.values().filter_map(|item| item["id"].as_str()))
}

pub(in crate::rlv2) fn choice_available(
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<bool> {
    Trade::from_choice(choice)?;
    Some(inventory_ids(current).any(|id| rarity(detail, id).is_some()))
}

pub(in crate::rlv2) fn enqueue(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    scene: &Value,
    choice: &str,
) -> Result<Value, RuleError> {
    let trade = Trade::from_choice(choice)
        .ok_or_else(|| RuleError::bad_request("当前不能选择该收藏品交换"))?;
    if scene["type"].as_str() != Some("SCENE")
        || scene.pointer("/content/scene/id").and_then(Value::as_str) != Some(trade.origin())
    {
        return Err(RuleError::bad_request("收藏品交换选项与当前场景不符"));
    }
    if choice_available(detail, current, choice) != Some(true) {
        return Err(RuleError::bad_request("没有可以交换的收藏品"));
    }
    let seq = next_event_index(state)?;
    let event = pending_event(
        "SACRIFICE",
        seq + 1,
        json!({"sacrifice": {"type": 0, "priceId": "", "cost": 0}}),
    );
    ext_set(
        state,
        EXCHANGE,
        json!({"index": event["index"], "cursor": current["player"]["cursor"], "scene": scene, "choice": choice}),
    )?;
    Ok(event)
}

pub(in crate::rlv2) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let mut candidate = state.fork();
    let current = candidate.get(&["rlv2", "current"]).unwrap_or_default();
    let event = &current["player"]["pending"][0];
    let context = ext_get(&mut candidate, EXCHANGE)
        .filter(|trade| {
            event["type"].as_str() == Some("SACRIFICE")
                && trade["index"] == event["index"]
                && trade["cursor"] == current["player"]["cursor"]
        })
        .ok_or_else(|| RuleError::bad_request("当前没有可处理的界园收藏品交换"))?;
    let mut player = current["player"].clone();
    if leave {
        player["pending"][0] = context["scene"].clone();
    } else {
        let instance = choice
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("未选择要交换的收藏品"))?;
        let id = current["inventory"]["relic"][instance]["id"]
            .as_str()
            .ok_or_else(|| RuleError::bad_request("待交换收藏品实例不存在"))?;
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("界园主题缺失"))?;
        let tier = rarity(&detail, id).ok_or_else(|| RuleError::bad_request("该收藏品不可交换"))?;
        let trade = context["choice"]
            .as_str()
            .and_then(Trade::from_choice)
            .ok_or_else(|| RuleError::internal("收藏品交换选项缺失"))?;
        let variant = match id {
            CUP => 3,
            LOCK => 4,
            _ => (tier - 2) as usize,
        };
        let (scene, accept) = trade.result(variant);
        let mut ids = if id == LOCK {
            vec![UPGRADED_LOCK.to_owned()]
        } else {
            let held: BTreeSet<_> = inventory_ids(&current).collect();
            let pool = records(&detail, "Items")
                .into_keys()
                .filter(|item| {
                    *item != UPGRADED_LOCK
                        && !held.contains(item)
                        && rarity(&detail, item) == Some(tier)
                        && relic_buffs(pkg, THEME, item).is_some()
                })
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let count = if id == CUP { 2 } else { 1 };
            if pool.len() < count {
                return Err(RuleError::bad_request("该收藏品的交换池没有足够可用奖励"));
            }
            let seed = seed(
                now,
                THEME,
                &format!("relic-exchange|{}|{instance}", event["index"]),
            );
            pick_n(seed, &pool, count)
        };
        let extra: usize = active_buffs(pkg, &current).into_iter()
            .filter(|buff| buff.key == "gift_on_sacrifice"
                && buff.text("id").as_deref() == Some("pool_sacrifice_rdm"))
            .filter_map(|buff| buff.num("count"))
            .map(|count| count as usize)
            .sum();
        if extra > 0 {
            // 备用梁的额外随机池与原交换档位独立，奖励随同一场景落盘。
            let archive = candidate.get(&["rlv2", "outer", THEME, "collect", "relic"]).unwrap_or_default();
            let pool: Vec<_> = divine::relic_pool(&detail, &current, false).into_iter()
                .filter(|item| item != UPGRADED_LOCK && !ids.contains(item)
                    && rarity(&detail, item).is_some()
                    && scrap::row(&detail, "Items", item).is_some_and(|row| {
                        row.str("UnlockCondDesc").is_none_or(|desc| desc.trim().is_empty())
                            || archive[item]["state"].as_i64().unwrap_or(0) >= 1
                    }))
                .collect();
            let config = active_pool_config(&mut candidate, THEME)?;
            let random = seed(now, THEME, &format!("sacrifice-gift|{}|{instance}", event["index"]));
            ids.extend(pick_pool_n(random, &pool, extra, config.as_ref(), PoolKind::ItemRelic));
        }
        jiyuan_mechanics::trade_hope(pkg, &current, &mut player, "gift_on_sacrifice");
        let rewards = ids
            .into_iter()
            .map(|reward| json!({"id": reward, "type": "ITEM", "count": 1}))
            .collect::<Vec<_>>();
        let seq = next_event_index(&mut candidate)?;
        player["pending"][0] = pending_event(
            "SCENE",
            seq + 1,
            json!({"scene": {
                "id": scene,
                "choices": {(accept.as_str()): 1},
                "choiceAdditional": {(accept.as_str()): {"rewards": rewards}},
                "independent": false,
            }}),
        );
        candidate.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", instance])?;
    }
    ext_remove(&mut candidate, EXCHANGE)?;
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(Vec::new())
}

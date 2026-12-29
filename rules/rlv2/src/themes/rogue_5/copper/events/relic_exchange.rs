use crate::rogue_5::copper::*;
use crate::ext::{ext_get, ext_remove, ext_set};

const EXCHANGE: &[&str] = &["rlv2", "run", "jiyuanRelicExchange"];
const CUP: &str = "rogue_5_relic_legacy_120";
const LOCK: &str = "rogue_5_relic_farmer_1";
pub(crate) const UPGRADED_LOCK: &str = "rogue_5_relic_farmer_2";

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

fn inventory_ids(current: &Value) -> impl Iterator<Item = &str> {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.values().filter_map(|item| item["id"].as_str()))
}

pub(crate) fn choice_available(
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<bool> {
    Trade::from_choice(choice)?;
    Some(inventory_ids(current).any(|id| common::sacrifice_rarity(detail, id, 9).is_some()))
}

pub(crate) fn enqueue(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    scene: &Value,
    choice: &str,
) -> RuleResult<Value> {
    let trade = Trade::from_choice(choice).or_bad_request("当前不能选择该收藏品交换")?;
    if scene["type"].as_str() != Some("SCENE")
        || scene["content"]["scene"]["id"].as_str() != Some(trade.origin())
    {
        return Err(RuleError::bad_request("收藏品交换选项与当前场景不符"));
    }
    RuleError::reject_if(choice_available(detail, current, choice) != Some(true), "没有可以交换的收藏品")?;
    let event = common::sacrifice_event(state, false, None)?;
    ext_set(
        state,
        EXCHANGE,
        json!({"index": event["index"], "cursor": current["player"]["cursor"], "scene": scene, "choice": choice}),
    )?;
    Ok(event)
}

pub(crate) fn resolve(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut candidate = state.fork();
    let current = candidate.get(&["rlv2", "current"]).unwrap_or_default();
    let event = &current["player"]["pending"][0];
    if event["type"] == "SACRIFICE" && event["content"]["sacrifice"]["type"] == 2 {
        let pushes = exchange::resolve(&mut candidate, pkg, now, choice, leave)?;
        *state = candidate;
        return Ok(pushes);
    }
    let context = ext_get(&mut candidate, EXCHANGE)
        .filter(|trade| {
            event["type"].as_str() == Some("SACRIFICE")
                && trade["index"] == event["index"]
                && trade["cursor"] == current["player"]["cursor"]
        }).or_bad_request("当前没有可处理的界园收藏品交换")?;
    let mut player = current["player"].clone();
    if leave {
        player["pending"][0] = context["scene"].clone();
    } else {
        let instance = choice.filter(|id| !id.is_empty()).or_bad_request("未选择要交换的收藏品")?;
        let id = current["inventory"]["relic"][instance]["id"]
            .as_str().or_bad_request("待交换收藏品实例不存在")?;
        let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
        let tier = common::sacrifice_rarity(&detail, id, 9).or_bad_request("该收藏品不可交换")?;
        let trade = context["choice"]
            .as_str().and_then(Trade::from_choice).or_internal("收藏品交换选项缺失")?;
        let variant = match id {
            CUP => 3,
            LOCK => 4,
            _ => (tier - 2) as usize,
        };
        let (scene, accept) = trade.result(variant);
        let config = active_pool_config(&mut candidate, THEME)?;
        let pool = rogue_5_mechanics::relic_pool(&mut candidate, &detail, &current, false).into_iter()
            .filter(|item| common::sacrifice_rarity(&detail, item, 9).is_some()
                && relic_buffs(pkg, THEME, item).is_some())
            .collect::<Vec<_>>();
        let mut excluded = current["inventory"]["relic"].object_values()
            .filter_map(|slot| slot.field_str("id"))
            .map(|id| content::base_relic_id(pkg, THEME, id).to_owned())
            .collect::<BTreeSet<_>>();
        // 按原条目和权重抽取，命中同族变体才补抽。预览和领取共用当前难度的实际奖励。
        let mut draw = |seed, mut candidates: Vec<String>, count: usize| {
            let mut rng = SeededRng::new(seed);
            let mut ids = Vec::new();
            while ids.len() < count {
                candidates.retain(|item| !excluded.contains(content::base_relic_id(pkg, THEME, item)));
                let picked = pool_pick_indices(
                    &mut rng, &candidates, count - ids.len(), config.as_ref(), PoolKind::ItemRelic,
                );
                if picked.is_empty() { break; }
                for index in picked {
                    let item = &candidates[index];
                    if excluded.insert(content::base_relic_id(pkg, THEME, item).to_owned()) {
                        ids.push(content::effective_relic_id(pkg, &current, item).to_owned());
                    }
                }
            }
            ids
        };
        let mut ids = if id == LOCK {
            vec![UPGRADED_LOCK.to_owned()]
        } else {
            let same_tier = pool.iter()
                .filter(|item| common::sacrifice_rarity(&detail, item, 9) == Some(tier))
                .cloned().collect::<Vec<_>>();
            let count = if id == CUP { 2 } else { 1 };
            let random = random::keyed(
                &mut candidate, &current, "relic-exchange", &format!("{}|{instance}", event["index"]),
            );
            let picked = draw(random, same_tier, count);
            RuleError::reject_if(picked.len() < count, "该收藏品的交换池没有足够可用奖励")?;
            picked
        };
        let extra: usize = active_buffs(pkg, &current).into_iter()
            .filter(|buff| buff.key == "gift_on_sacrifice"
                && buff.text("id").as_deref() == Some("pool_sacrifice_rdm"))
            .filter_map(|buff| buff.num("count"))
            .map(|count| count as usize)
            .sum();
        if extra > 0 {
            // 备用梁的额外随机池与原交换档位独立，奖励随同一场景落盘。
            let random = random::keyed(
                &mut candidate, &current, "sacrifice-gift", &format!("{}|{instance}", event["index"]),
            );
            ids.extend(draw(random, pool, extra));
        }
        rogue_5_mechanics::trade_hope(&mut candidate, pkg, &current, &mut player, "gift_on_sacrifice");
        player["pending"][0] = common::exchange_result(&mut candidate, &scene, &accept, ids)?;
        candidate.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", instance])?;
    }
    ext_remove(&mut candidate, EXCHANGE)?;
    candidate.save_part("player", player)?;
    crate::endbook::note_current_scene(&mut candidate, pkg, now)?;
    *state = candidate;
    Ok(Vec::new())
}

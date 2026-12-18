use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use super::*;
use dtnext_rules_core::item::consumable::{self, GrantSource};

const BOUNTY: (&str, &str) = ("CRISIS_SHOP_COIN", "CRS_SHOP_COIN");
const PROTOCOL: (&str, &str) = ("CRISIS_RUNE_COIN", "CRS_RUNE_COIN");

#[derive(Clone, Copy)]
pub enum V1Claim<'a> {
    Point(i64),
    Task(&'a str),
    All,
}

fn add_client_amount(value: &mut Value, amount: i64) -> Result<(), RuleError> {
    let old = match value {
        Value::Null => 0,
        _ => value
            .as_i64()
            .filter(|n| (0..=MAX_CLIENT).contains(n))
            .ok_or_else(|| RuleError::internal("危机合约 V1 货币余额非法"))?,
    };
    *value = json!(old
        .checked_add(amount)
        .filter(|n| (0..=MAX_CLIENT).contains(n))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 货币余额超出上限"))?);
    Ok(())
}

fn grant_currency(
    root: &mut Value,
    season_id: &str,
    bounty: i64,
    protocol: i64,
    items: &mut Vec<GrantedItem>,
) -> Result<(), RuleError> {
    if bounty > 0 {
        add_client_amount(&mut root["shop"]["coin"], bounty)?;
        merge_item(
            items,
            GrantedItem {
                id: BOUNTY.0.to_string(),
                count: bounty,
                ty: BOUNTY.1.to_string(),
            },
        );
    }
    if protocol > 0 {
        let season = ensure_v1_season(root, season_id);
        add_client_amount(&mut season["coin"], protocol)?;
        add_client_amount(&mut season["tCoin"], protocol)?;
        merge_item(
            items,
            GrantedItem {
                id: PROTOCOL.0.to_string(),
                count: protocol,
                ty: PROTOCOL.1.to_string(),
            },
        );
    }
    Ok(())
}

fn grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    season_id: &str,
    now: i64,
    bundles: impl IntoIterator<Item = RewardBundle>,
    items: &mut Vec<GrantedItem>,
) -> Result<(), RuleError> {
    for bundle in bundles {
        match bundle.item_type.as_str() {
            ty if ty == BOUNTY.1 && bundle.id == BOUNTY.0 => {
                grant_currency(root, season_id, bundle.count, 0, items)?
            }
            ty if ty == PROTOCOL.1 && bundle.id == PROTOCOL.0 => {
                grant_currency(root, season_id, 0, bundle.count, items)?
            }
            "VOUCHER_MGACHA" => {
                grant_supply(state, package, bundle, items)?;
            }
            _ => dtnext_rules_core::reward::merge_items(items, grant_rewards(state, package, now, &[bundle])?),
        }
    }
    Ok(())
}

// 赛季补给与训练物资均须写入数字实例，不能落到通用发奖的旧空键。
fn grant_supply(
    state: &mut PlayerState,
    package: Option<&Package>,
    bundle: RewardBundle,
    items: &mut Vec<GrantedItem>,
) -> Result<(), RuleError> {
    if let Some(pkg) = package {
        let ty = pkg
            .record(ITEM_TABLE, ITEMS_CONTAINER, &bundle.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|ty| pkg.enum_name(ITEM_TYPE_ENUM, ty));
        if ty != Some(bundle.item_type.as_str())
            || pkg.record(ITEM_TABLE, "ItemTimeLimit", &bundle.id).is_some()
        {
            return Err(RuleError::internal("危机合约 V1 物资补给类型或期限不符"));
        }
    }
    consumable::grant(state, &bundle.id, bundle.count, -1, GrantSource::Crisis)?;
    merge_item(
        items,
        GrantedItem {
            id: bundle.id,
            count: bundle.count,
            ty: bundle.item_type,
        },
    );
    Ok(())
}

pub fn v1_claim_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    requested_season: &str,
    kind: StageKind,
    claim: V1Claim<'_>,
) -> Result<Vec<GrantedItem>, RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    check_entry(state)?;
    check_season(requested_season, season_id)?;
    if !tables.v1_rules.rewards_open(now) {
        return Err(RuleError::bad_request("危机合约 V1 领奖期未开放"));
    }
    let (record, group) = match kind {
        StageKind::Permanent => ("permanent", catalog::permanent(season)),
        StageKind::Temporary => (
            "temporary",
            active_rotation(tables, now).and_then(|r| catalog::rotation_group(season, &r.id)),
        ),
        StageKind::Training => {
            return Err(RuleError::bad_request("危机合约 V1 训练奖励由地图等级领取"))
        }
    };
    let group =
        group.ok_or_else(|| RuleError::bad_request("危机合约 V1 缺少当前关卡的挑战目录"))?;
    let mut root = read_crisis(state);
    refresh_root(&mut root, tables, data, season, season_id, now);
    let challenge = &mut root["season"][season_id][record]["challenge"];
    let score = challenge["topPoint"].as_i64().unwrap_or(-1);
    let mut pending = Vec::new();
    if !matches!(claim, V1Claim::Task(_)) {
        let mut points: Vec<_> = catalog::point_entries(group).collect();
        points.sort_by_key(|(_, entry)| json_i64(entry, "pointCount"));
        if let V1Claim::Point(requested) = claim {
            let key = requested.to_string();
            points.retain(|(id, _)| *id == key);
            if points.is_empty() || requested > score {
                return Err(RuleError::bad_request("危机合约 V1 积分档不存在或未达成"));
            }
        }
        for (id, entry) in points {
            if json_i64(entry, "pointCount") <= score
                && challenge["pointList"][id].as_i64() == Some(-1)
            {
                pending.push(entry);
                challenge["pointList"][id] = json!(now);
            }
        }
    }
    if !matches!(claim, V1Claim::Point(_)) {
        let mut tasks: Vec<_> = catalog::tasks(group)
            .filter(|task| json_i64(task, "unlockTime") <= now)
            .collect();
        if let V1Claim::Task(requested) = claim {
            tasks.retain(|task| task["challengeId"].as_str() == Some(requested));
            if tasks.is_empty()
                || challenge["taskList"][requested]["fts"]
                    .as_i64()
                    .is_none_or(|ts| ts < 0)
            {
                return Err(RuleError::bad_request("危机合约 V1 挑战不存在或未完成"));
            }
        }
        for task in tasks {
            let id = json_str(task, "challengeId");
            let record = &mut challenge["taskList"][id];
            if record["fts"].as_i64().is_some_and(|ts| ts >= 0)
                && record["rts"].as_i64() == Some(-1)
            {
                pending.push(task);
                record["rts"] = json!(now);
            }
        }
    }
    let mut items = Vec::new();
    for entry in pending {
        let reward: catalog::Reward = serde_json::from_value(entry.clone())
            .map_err(|e| RuleError::internal(format!("危机合约 V1 奖励定义损坏：{e}")))?;
        grant_currency(
            &mut root,
            season_id,
            reward.shop_coin,
            reward.rune_coin,
            &mut items,
        )?;
        grant(
            state,
            package,
            &mut root,
            season_id,
            now,
            reward.item_reward,
            &mut items,
        )?;
    }
    if kind == StageKind::Temporary {
        let record = &root["season"][season_id]["temporary"];
        let claims = &record["challenge"];
        let mut tasks = catalog::tasks(group).peekable();
        if claims["pointList"]["8"].as_i64().is_some_and(|ts| ts >= 0)
            && tasks.peek().is_some()
            && tasks.all(|task| {
                claims["taskList"][json_str(task, "challengeId")]["rts"]
                    .as_i64()
                    .is_some_and(|ts| ts >= 0)
            })
        {
            ext_set(
                state,
                &[
                    "crisis",
                    "v1Progress",
                    season_id,
                    "completedRotations",
                    json_str(record, "schedule"),
                ],
                json!(true),
            )?;
        }
    }
    store_crisis(state, &root)?;
    Ok(items)
}

pub(super) fn update_map_rank(root: &mut Value, tables: &CrisisTables, map_id: &str, score: i64) {
    let rank = tables
        .v1_rules
        .ranks
        .iter()
        .filter(|(_, rule)| score >= rule.unlock_point)
        .map(|(&level, _)| level)
        .next_back()
        .unwrap_or(0);
    let map = ensure_obj_child(&mut root["map"], map_id);
    map["rank"] = json!(json_i64(map, "rank").max(rank));
    if map.get("confirmed").is_none() {
        map["confirmed"] = json!(0);
    }
}

pub fn v1_unlock_map_rank_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    requested: Option<i64>,
) -> Result<Vec<GrantedItem>, RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    check_entry(state)?;
    let known = [&data["trainingInfo"]["stages"], &season["stages"]]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(|stages| stages.values())
        .any(|stage| stage["mapId"].as_str() == Some(map_id));
    if !known || map_id.is_empty() {
        return Err(RuleError::bad_request("危机合约 V1 地图不属于当前目录"));
    }
    let mut root = read_crisis(state);
    let map = &root["map"][map_id];
    let rank = map["rank"]
        .as_i64()
        .filter(|rank| (0..=3).contains(rank))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 地图等级尚未解锁"))?;
    let confirmed = map["confirmed"]
        .as_i64()
        .filter(|confirmed| (0..=rank).contains(confirmed))
        .ok_or_else(|| RuleError::internal("危机合约 V1 地图确认等级非法"))?;
    let level = requested.unwrap_or((confirmed + 1).min(rank));
    if !(1..=rank).contains(&level) {
        return Err(RuleError::bad_request("危机合约 V1 地图等级尚未解锁"));
    }
    if level <= confirmed {
        return Ok(Vec::new());
    }
    if level != confirmed + 1 {
        return Err(RuleError::bad_request("危机合约 V1 地图等级奖励须逐档领取"));
    }
    let rule = tables
        .v1_rules
        .ranks
        .get(&level)
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 地图等级未配置奖励"))?;
    let mut items = Vec::new();
    let rewards = rule
        .rewards
        .iter()
        .filter(|reward| {
            reward.id != PROTOCOL.0 || (!season_id.is_empty() && tables.v1_rules.battle_open(now))
        })
        .cloned();
    grant(
        state, package, &mut root, season_id, now, rewards, &mut items,
    )?;
    root["map"][map_id]["confirmed"] = json!(level);
    store_crisis(state, &root)?;
    Ok(items)
}

pub(super) fn queue_season_boxes(
    package: Option<&Package>,
    tables: &CrisisTables,
    root: &mut Value,
    now: i64,
) -> Result<(), RuleError> {
    let Some(package) = package else {
        return Ok(());
    };
    let active = tables.v1_season_id();
    let Some(seasons) = root["season"].as_object_mut() else {
        return Err(RuleError::internal("危机合约 V1 赛季存档非法"));
    };
    let mut boxes = Vec::new();
    for (id, season) in seasons {
        let count = json_i64(season, "tCoin");
        if count <= 0 {
            continue;
        }
        let Some(entry) = package.record("crisis_table", "SeasonInfo", id) else {
            continue;
        };
        let ended = if *id == active {
            tables
                .v1_rules
                .reward_end_ts
                .or(tables.v1_rules.battle_end_ts)
                .is_some_and(|end| now >= end)
        } else {
            entry.i64("EndTs").is_some_and(|end| now > end)
        };
        if !ended {
            continue;
        }
        let reward = entry
            .table("CrisisRuneCoinUnlockItem")
            .filter(|item| {
                item.i64("Count") == Some(1)
                    && item
                        .i64("Type")
                        .and_then(|ty| package.enum_name(ITEM_TYPE_ENUM, ty))
                        == Some("VOUCHER_MGACHA")
            })
            .and_then(|item| item.str("Id"))
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("危机合约 V1 赛季物资定义缺失"))?;
        if count > MAX_CLIENT {
            return Err(RuleError::internal("危机合约 V1 累计行动协议超出范围"));
        }
        boxes.push(json!({"id":reward,"count":count,"type":"VOUCHER_MGACHA"}));
        season["coin"] = json!(0);
        season["tCoin"] = json!(0);
    }
    if !boxes.is_empty() {
        root["box"]
            .as_array_mut()
            .ok_or_else(|| RuleError::internal("危机合约 V1 物资箱存档非法"))?
            .extend(boxes);
    }
    Ok(())
}

pub fn v1_get_all_items_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
) -> Result<(Vec<GrantedItem>, Value, Value), RuleError> {
    check_entry(state)?;
    let mut root = read_crisis(state);
    queue_season_boxes(package, tables, &mut root, now)?;
    let boxes = root["box"]
        .as_array()
        .ok_or_else(|| RuleError::internal("危机合约 V1 物资箱存档非法"))?;
    let mut rewards = Vec::with_capacity(boxes.len());
    for box_item in boxes {
        let id = box_item["id"].as_str().filter(|id| !id.is_empty());
        let count = box_item["count"]
            .as_i64()
            .filter(|count| (1..=MAX_CLIENT).contains(count));
        let ty = box_item["type"].as_str().or_else(|| {
            package?.enum_name(ITEM_TYPE_ENUM, box_item["type"].as_i64()?)
        });
        let allowed_type = ty == Some("VOUCHER_MGACHA");
        let (Some(id), Some(count), true) = (id, count, allowed_type) else {
            return Err(RuleError::internal("危机合约 V1 物资箱条目非法"));
        };
        let reward = RewardBundle::new(id, count, "VOUCHER_MGACHA");
        rewards.push(reward);
    }
    let mut next = state.fork();
    let mut items = Vec::new();
    for reward in rewards {
        grant_supply(&mut next, package, reward, &mut items)?;
    }
    root["box"] = json!([]);
    store_crisis(&mut next, &root)?;
    *state = next;
    Ok((items, root["shop"].clone(), root["box"].clone()))
}

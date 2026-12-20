use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::item::{item_type_name, pack_rewards};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::grant::grant_activity_rewards;
use super::{
    active_end, activity_window, game_day_key, json_reward,
    require_dyn_act_config, require_type, response_field,
};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::{random::next_u64, RuleError};

const FAMILY: &str = "FLIP_ONLY";
const GRILL: &str = "furni_act36d0_grill_01";
const STORAGE_BOX: &str = "furni_act36d0_MaterialBox_01";
// 2023 哗啦啦祈愿牌的普通奖励未随 DynActs 下发。各牌数量由当期奖品表还原。
const ACT1_PRIZES: [(&str, i64); 16] = [
    ("mod_unlock_token", 1),
    ("mod_update_token_1", 10),
    ("32001", 1),
    ("4001", 30_000),
    ("4001", 30_000),
    ("2004", 10),
    ("2002", 25),
    ("3303", 5),
    ("3003", 20),
    ("7001", 5),
    ("7002", 5),
    ("3401", 200),
    ("ap_supply_lt_120", 1),
    ("ap_supply_lt_120", 1),
    (STORAGE_BOX, 1),
    (GRILL, 1),
];

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Board {
    raffle_count: usize,
    today_raffle_count: usize,
    remaining_raffle_count: usize,
    lucky_today: bool,
    normal_rewards: BTreeMap<usize, Card>,
    grand_status: u8,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Card {
    id: String,
    #[serde(rename = "type")]
    item_type: String,
    count: i64,
    ts: i64,
    prize_id: String,
}

fn prizes(id: &str, config: &Value) -> Result<&'static [(&'static str, i64)], RuleError> {
    let grid = config["gridAmount"].as_u64().filter(|size| *size > 0);
    let ignored: Option<BTreeSet<_>> = config["ignorePos"]
        .as_array()
        .and_then(|rows| rows.iter().map(Value::as_u64).collect());
    let Some((grid, ignored)) = grid.zip(ignored) else {
        return Err(RuleError::internal("翻牌活动缺少牌位配置"));
    };
    if ignored.iter().any(|pos| !(1..=grid).contains(pos)) {
        return Err(RuleError::internal("翻牌活动的隐藏牌位无效"));
    }
    match id {
        "act1flip" if grid - ignored.len() as u64 == ACT1_PRIZES.len() as u64 => Ok(&ACT1_PRIZES),
        _ => Err(RuleError::internal(format!(
            "活动 {id} 缺少对应的普通牌奖池"
        ))),
    }
}

fn miss_day_path(id: &str) -> [&str; 3] {
    ["flipOnly", id, "missDay"]
}

fn board(
    state: &mut PlayerState,
    id: &str,
    now: i64,
    active: bool,
    size: usize,
) -> Result<Board, RuleError> {
    let mut board: Board = state
        .get(&["activity", FAMILY, id])
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| RuleError::internal(format!("翻牌活动存档无效：{error}")))?
        .unwrap_or_default();
    let now_day = game_day_key(now);
    if board.normal_rewards.values().any(|card| card.ts > now) {
        return Err(RuleError::bad_request("当前时间早于上次翻牌"));
    }
    let mut seen = BTreeSet::new();
    let mut today = 0;
    let mut yesterday = 0;
    for (&position, card) in &board.normal_rewards {
        if position >= size || !seen.insert(&card.prize_id) {
            return Err(RuleError::internal("翻牌活动存档含无效牌位或重复奖品"));
        }
        let day = game_day_key(card.ts);
        today += usize::from(day == now_day);
        yesterday += usize::from(day == now_day - 1);
    }
    let yesterday_missed =
        today == 0 && yesterday == 1 && board.today_raffle_count == 1 && !board.lucky_today;
    board.raffle_count = board.normal_rewards.len();
    board.today_raffle_count = today;
    board.lucky_today = today > 1 || (today == 1 && board.lucky_today);
    board.remaining_raffle_count = if active && board.raffle_count < size {
        (1 + usize::from(board.lucky_today))
            .saturating_sub(today)
            .min(size - board.raffle_count)
    } else {
        0
    };
    board.grand_status = match (board.raffle_count == size, board.grand_status) {
        (true, 2) => 2,
        (true, _) => 1,
        (false, 0) => 0,
        _ => return Err(RuleError::internal("翻牌活动存档的大奖状态无效")),
    };
    // 官服导入的快照可能仍展示昨日首次翻牌的幸运状态。
    if yesterday_missed && ext_get_i64(state, &miss_day_path(id)).is_none() {
        ext_set_i64(state, &miss_day_path(id), now_day - 1)?;
    }
    Ok(board)
}

fn write_board(state: &mut PlayerState, id: &str, board: Board) -> Result<(), RuleError> {
    let value = serde_json::to_value(board)?;
    state.set_value(&["activity", FAMILY, id], value)?;
    Ok(())
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    active: bool,
) -> Result<(), RuleError> {
    let config = require_dyn_act_config(package, id)?;
    let pool = prizes(id, &config)?;
    let board = board(state, id, now, active, pool.len())?;
    write_board(state, id, board)
}

pub(super) fn raffle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    position: Option<i64>,
    mut seed: u64,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, FAMILY)?;
    let (start, _) = activity_window(package, id, now)?;
    let end = active_end(package, id)
        .filter(|end| *end >= start)
        .ok_or_else(|| RuleError::internal("翻牌活动缺少有效结束时间"))?;
    if now > end {
        return Err(RuleError::bad_request("当前不在可翻牌时间内"));
    }
    let config = require_dyn_act_config(package, id)?;
    let pool = prizes(id, &config)?;
    let position = position
        .and_then(|value| usize::try_from(value).ok())
        .filter(|position| *position < pool.len())
        .ok_or_else(|| RuleError::bad_request("翻牌位置超出范围"))?;
    let mut board = board(state, id, now, true, pool.len())?;
    if board.normal_rewards.contains_key(&position) {
        write_board(state, id, board)?;
        let mut fields = response_field("rewards", &[]);
        fields.insert("extraRaffle".into(), Value::from(0));
        return Ok(fields);
    }
    if board.remaining_raffle_count == 0 {
        return Err(RuleError::bad_request("今日翻牌次数已用完"));
    }

    let mut remaining = pool.to_vec();
    // 普通奖品的官服编号未公开，导入存档按已发物品扣除剩余份数。
    for card in board.normal_rewards.values() {
        let index = remaining
            .iter()
            .position(|&(id, count)| id == card.id && count == card.count)
            .ok_or_else(|| RuleError::internal("翻牌存档包含超出奖池的奖品"))?;
        remaining.remove(index);
    }
    let index = next_u64(&mut seed)
        .checked_rem(remaining.len() as u64)
        .ok_or_else(|| RuleError::internal("翻牌活动奖池已空"))?;
    let (item_id, count) = remaining[index as usize];
    let prize_ids = match item_id {
        STORAGE_BOX => 15..=15,
        GRILL => 16..=16,
        _ => 1..=14,
    };
    let prize_id = prize_ids
        .map(|id| format!("prize_{id}"))
        .find(|id| {
            board
                .normal_rewards
                .values()
                .all(|card| card.prize_id != *id)
        })
        .ok_or_else(|| RuleError::internal("翻牌活动奖品编号已用尽"))?;
    let item_type = if matches!(item_id, STORAGE_BOX | GRILL) {
        "FURN".to_owned()
    } else {
        item_type_name(package, item_id)
            .filter(|item_type| item_type != "NONE")
            .ok_or_else(|| RuleError::internal(format!("翻牌奖励物品无效：{item_id}")))?
    };
    let reward = RewardBundle::new(item_id, count, &item_type);
    let items = grant_activity_rewards(
        state,
        package,
        now,
        id,
        &[reward],
        config.get("apSupplyOutOfDateDict"),
    )?;
    board.normal_rewards.insert(
        position,
        Card {
            id: item_id.to_owned(),
            item_type,
            count,
            ts: now,
            prize_id,
        },
    );
    board.raffle_count += 1;
    board.today_raffle_count += 1;
    board.remaining_raffle_count -= 1;
    let mut extra = false;
    if board.raffle_count == pool.len() {
        board.grand_status = 1;
        board.remaining_raffle_count = 0;
    } else if board.today_raffle_count == 1 {
        let day = game_day_key(now);
        // 官服只公开了次日保底。没有保底时按等概率决定是否触发。
        extra =
            ext_get_i64(state, &miss_day_path(id)) == Some(day - 1) || next_u64(&mut seed) % 2 == 0;
        board.lucky_today = extra;
        if extra {
            board.remaining_raffle_count = 1;
        } else {
            ext_set_i64(state, &miss_day_path(id), day)?;
        }
    }
    write_board(state, id, board)?;
    let mut fields = response_field("rewards", &items);
    fields.insert("extraRaffle".into(), Value::from(u8::from(extra)));
    Ok(fields)
}

pub(super) fn grand(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, FAMILY)?;
    activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let size = prizes(id, &config)?.len();
    let mut board = board(state, id, now, false, size)?;
    match board.grand_status {
        2 => {
            write_board(state, id, board)?;
            return Ok(response_field("rewards", &[]));
        }
        1 => {}
        _ => return Err(RuleError::bad_request("翻开全部祈愿牌后才可领取大奖")),
    }
    let reward = json_reward(package, &config["grandRewards"])?;
    let rewards = if reward.item_type == "ITEM_PACK" {
        let contents = pack_rewards(package, &reward.id, reward.count);
        if contents.is_empty() {
            return Err(RuleError::internal("翻牌大奖礼包配置无效"));
        }
        contents
            .into_iter()
            .map(|item| RewardBundle::new(&item.id, item.count, &item.ty))
            .collect()
    } else {
        vec![reward]
    };
    let items = grant_activity_rewards(
        state,
        package,
        now,
        id,
        &rewards,
        config.get("apSupplyOutOfDateDict"),
    )?;
    board.grand_status = 2;
    write_board(state, id, board)?;
    Ok(response_field("rewards", &items))
}

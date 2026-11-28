//! 故事集活动的开放窗口、关卡代币和客户端状态。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::json;

use crate::battle::{self, StandardBattleStage};
use crate::grant::RewardBundle;
use crate::RuleError;

pub mod legacy;

const TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";
const TYPE: &str = "MINISTORY";
const DISPLAY_TYPE: &str = "enum__Torappu_ActivityDisplayType";
pub const MAIN_ENTRY: &str = "main_01-10";

fn rows(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |index| list.table(index))
}

fn details(package: &Package) -> Option<List<'_>> {
    package
        .root_record(TABLE, ROOT)?
        .table("Activity")?
        .list("DefaultMiniStoryData")
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    rows(details(package)?)
        .find(|row| row.str("Key") == Some(id))?
        .table("Value")
}

fn activity_type<'a>(package: &'a Package, basic: &Record<'_>) -> Option<&'a str> {
    package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)
}

fn in_window(basic: &Record<'_>, end_key: &str, now: i64) -> bool {
    matches!((basic.i64("StartTime"), basic.i64(end_key)),
        (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
}

pub(crate) fn reward_open(package: &Package, id: &str, now: i64) -> bool {
    package.record(TABLE, "BasicInfo", id).is_some_and(|basic| {
        basic
            .i64("DisplayType")
            .and_then(|ty| package.enum_name(DISPLAY_TYPE, ty))
            == Some(TYPE)
            && in_window(&basic, "RewardEndTime", now)
    })
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    legacy::has_open_rewards(package, now)
        || details(package).into_iter().flat_map(rows).any(|row| {
            row.str("Key")
                .is_some_and(|id| reward_open(package, id, now))
        })
}

fn modern_basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    (activity_type(package, &basic) == Some(TYPE)).then_some(basic)
}

fn stage_activity(stage: &str) -> Option<&str> {
    let (id, _) = stage.split_once('_')?;
    id.starts_with("act").then_some(id)
}

pub fn stage_belongs(package: &Package, stage: &str) -> bool {
    stage_activity(stage).is_some_and(|id| modern_basic(package, id).is_some())
        || legacy::stage_gate(package, stage, 0).is_some()
}

pub(crate) fn stage_gate(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if let Some(open) = legacy::stage_gate(package, stage, now) {
        return Some(open);
    }
    let basic = modern_basic(package, stage_activity(stage)?)?;
    Some(in_window(&basic, "EndTime", now) && stage_in_window(package, stage, now))
}

fn stage_in_window(package: &Package, stage: &str, now: i64) -> bool {
    package
        .record(
            battle::STAGE_TABLE,
            battle::STAGE_VALID_INFO_CONTAINER,
            stage,
        )
        .is_none_or(|window| {
            window.i64("StartTs").is_none_or(|start| now >= start)
                && window.i64("EndTs").is_none_or(|end| end <= 0 || now <= end)
        })
}

fn favor_fallback(id: &str) -> &'static [&'static str] {
    match id {
        "act10d5" => &[
            "char_197_poca",
            "char_373_lionhd",
            "char_258_podego",
            "char_405_absin",
        ],
        "act13d0" => &[
            "char_350_surtr",
            "char_365_aprl",
            "char_388_mint",
            "char_271_spikes",
        ],
        "act15d5" => &["char_332_archet", "char_338_iris", "char_452_bstalk"],
        "act7mini" => &[
            "char_426_billro",
            "char_478_kirara",
            "char_369_bena",
            "char_469_indigo",
        ],
        "act9mini" => &["char_430_fartth", "char_431_ashlok"],
        "act10mini" => &["char_377_gdglow", "char_492_quercu"],
        "act12mini" => &["char_4064_mlynar", "char_4032_provs"],
        "act13mini" => &["char_4067_lolxh"],
        "act14mini" => &["char_4082_qiubai", "char_4083_chimes"],
        "act15mini" => &["char_2012_typhon", "char_341_sntlla"],
        "act16mini" => &["char_4117_ray", "char_4081_warmy"],
        "act17mini" => &["char_4146_nymph", "char_4147_mitm"],
        "act18mini" => &["char_4010_etlchi", "char_4173_nowell"],
        "act19mini" => &["char_1043_leizi2", "char_4196_reckpr"],
        "act20mini" => &["char_4037_demetr", "char_4031_liesel"],
        "act21mini" => &["char_4229_aphris", "char_4234_pedro"],
        _ => &[],
    }
}

fn favor_chars<'a>(id: &str, data: &Record<'a>, now: i64) -> Vec<&'a str> {
    let Some(list) = data.list("FavorUpList").filter(|list| list.len() > 0) else {
        return favor_fallback(id).to_vec();
    };
    rows(list)
        .filter_map(|row| {
            let value = row.table("Value")?;
            let start = value.i64("DisplayStartTime").unwrap_or(0);
            let end = value.i64("DisplayEndTime").unwrap_or(0);
            (now >= start && (end <= 0 || now <= end))
                .then(|| value.str("CharId").or_else(|| row.str("Key")))?
        })
        .collect()
}

fn wallet(
    state: &mut PlayerState,
    id: &str,
    shop: &str,
    token: &str,
    added: i64,
) -> Result<(), RuleError> {
    let activity_path = ["activity", TYPE, id, "coin"];
    let shop_path = ["tshop", shop, "coin"];
    let activity = state.get_i64(&activity_path);
    let shop_coin = state.get_i64(&shop_path);
    let inventory = state.inventory_count(token).max(0);
    // 导入档可能只含商店余额，通用发奖的旧库存也要纳入同一钱包。
    let balance = shop_coin
        .or(activity)
        .unwrap_or(0)
        .checked_add(inventory)
        .and_then(|balance| balance.checked_add(added))
        .filter(|balance| *balance >= 0)
        .ok_or_else(|| RuleError::internal("故事集商店余额无效"))?;
    state.set_i64(&activity_path, balance)?;
    state.set_i64(&shop_path, balance)?;
    if !state.contains(&["tshop", shop, "info"]) {
        state.set_value(&["tshop", shop, "info"], json!([]))?;
    }
    if !state.contains(&["tshop", shop, "progressInfo"]) {
        state.set_value(&["tshop", shop, "progressInfo"], json!({}))?;
    }
    if inventory > 0 {
        state.remove_value_with_delta(&["inventory", token])?;
    }
    Ok(())
}

pub(crate) fn prepare_shop(
    state: &mut PlayerState,
    package: &Package,
    shop: &str,
    now: i64,
) -> Result<Option<bool>, RuleError> {
    let Some(id) = shop.strip_prefix("shop_") else {
        return Ok(None);
    };
    let Some(basic) = modern_basic(package, id) else {
        return Ok(None);
    };
    if basic.str("TemplateShopId") != Some(shop) {
        return Ok(None);
    }
    if !entered(state) || !in_window(&basic, "RewardEndTime", now) {
        return Ok(Some(false));
    }
    let token = detail(package, id)
        .and_then(|data| data.str("TokenItemId"))
        .ok_or_else(|| RuleError::internal("故事集代币配置缺失"))?;
    wallet(state, id, shop, token, 0)?;
    Ok(Some(true))
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: Option<&Package>,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let Some(package) = package else {
        return Ok(false);
    };
    let Some(id) = stage_activity(&reward.id) else {
        return Ok(false);
    };
    let Some(basic) = modern_basic(package, id) else {
        return Ok(false);
    };
    let Some(shop) = basic.str("TemplateShopId") else {
        return Ok(false);
    };
    if detail(package, id).and_then(|data| data.str("TokenItemId")) != Some(reward.id.as_str()) {
        return Ok(false);
    }
    wallet(state, id, shop, &reward.id, reward.count)?;
    Ok(true)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    legacy::refresh(state, package, now)?;
    if !entered(state) {
        return Ok(());
    }
    for row in details(package).into_iter().flat_map(rows) {
        let Some(id) = row.str("Key") else { continue };
        let Some(basic) = modern_basic(package, id) else {
            continue;
        };
        if !in_window(&basic, "RewardEndTime", now) {
            continue;
        }
        if let (Some(shop), Some(data)) = (basic.str("TemplateShopId"), row.table("Value")) {
            if let Some(token) = data.str("TokenItemId") {
                wallet(state, id, shop, token, 0)?;
                let path = ["activity", TYPE, id, "favorList"];
                let favor = json!(favor_chars(id, &data, now));
                if state.get(&path).as_ref() != Some(&favor) {
                    state.set_value(&path, favor)?;
                }
            }
        }
        if in_window(&basic, "EndTime", now) {
            seed_stages(state, package, id, now)?;
        }
    }
    Ok(())
}

pub(crate) fn seed_stages(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let prefix = format!("{id}_");
    for stage_id in package
        .keys(battle::STAGE_TABLE, "Stages")
        .into_iter()
        .flatten()
        .filter(|stage| stage.starts_with(&prefix))
    {
        let path = ["dungeon", "stages", stage_id.as_str()];
        if !state.contains(&path)
            && stage_gate(package, &stage_id, now) == Some(true)
            && battle::resolve_stage(package, &stage_id).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(&stage_id))?;
        }
    }
    Ok(())
}

// 各期关卡首通数量取 PRTS 明细。内容包的掉落展示只有物品 ID 和掉落类型。
fn first_coin(id: &str, stage: &str) -> Option<i64> {
    let suffix = stage.get(id.len() + 1..)?;
    let number = suffix.trim_end_matches("#f#").parse::<usize>().ok()?;
    if id == "act9mini" && suffix == "05#f#" {
        return Some(60);
    }
    let amounts: &[i64] = match id {
        "act7mini" => &[30, 30, 40, 40, 60],
        "act8mini" => &[30, 30, 40, 40, 50, 50, 60],
        "act9mini" => &[30, 30, 40, 50, 50, 70],
        "act10mini" => &[20, 20, 30, 30, 40, 40, 50, 50, 50, 50],
        _ => &[20, 20, 30, 30, 40, 40, 50, 50],
    };
    amounts.get(number.checked_sub(1)?).copied()
}

pub(crate) fn adjust_first_rewards(package: &Package, stage: &str, rewards: &mut [RewardBundle]) {
    let Some(id) = stage_activity(stage).filter(|id| modern_basic(package, id).is_some()) else {
        return;
    };
    let Some(token) = detail(package, id).and_then(|data| data.str("TokenItemId")) else {
        return;
    };
    if let Some(count) = first_coin(id, stage) {
        for reward in rewards.iter_mut().filter(|reward| reward.id == token) {
            reward.count = count;
        }
    }
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    ap_charged: i64,
    first: &mut [RewardBundle],
    unusual: &mut Vec<RewardBundle>,
    additional: &mut Vec<RewardBundle>,
) -> bool {
    adjust_first_rewards(package, &stage.stage_id, first);
    let mut changed = false;
    let stage_activity = stage_activity(&stage.stage_id);
    for row in details(package).into_iter().flat_map(rows) {
        let Some(id) = row.str("Key") else { continue };
        let Some(basic) = modern_basic(package, id) else {
            continue;
        };
        if !in_window(&basic, "EndTime", started_at) {
            continue;
        }
        let Some(data) = row.table("Value") else {
            continue;
        };
        let Some(token) = data.str("TokenItemId") else {
            continue;
        };
        unusual.retain(|reward| reward.id != token);
        let own_stage = stage_activity == Some(id);
        let eligible = if own_stage {
            stage
                .drop_entries
                .iter()
                .any(|entry| entry.item_id == token && entry.drop_type == 3)
        } else {
            !stage.stage_id.starts_with("hard_")
                && data.list("ExtraDropZoneList").is_some_and(|zones| {
                    (0..zones.len()).any(|index| zones.str(index) == Some(stage.zone_id.as_str()))
                })
        };
        let count = if rank == battle::COMPLETE_STATE {
            ap_charged
        } else {
            ap_charged / 2
        };
        if eligible && count > 0 {
            let drops = if own_stage {
                &mut *unusual
            } else {
                &mut *additional
            };
            drops.push(RewardBundle::new(token, count, "ACTIVITY_ITEM"));
            changed = true;
        }
    }
    changed
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> Vec<&'a str> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(record) = package.record(battle::STAGE_TABLE, "Stages", stage) else {
        return Vec::new();
    };
    let zone = record.str("ZoneId");
    let mut boosted = Vec::new();
    for row in details(package).into_iter().flat_map(rows) {
        let Some(id) = row.str("Key") else { continue };
        let Some(basic) = modern_basic(package, id) else {
            continue;
        };
        let Some(data) = row.table("Value") else {
            continue;
        };
        if in_window(&basic, "EndTime", now)
            && (stage_activity(stage) == Some(id)
                || (!stage.starts_with("hard_")
                    && data.list("ExtraDropZoneList").is_some_and(|zones| {
                        (0..zones.len()).any(|index| zones.str(index) == zone)
                    })))
        {
            boosted.extend(favor_chars(id, &data, now));
        }
    }
    boosted.extend(legacy::battle_favor(Some(package), now, stage));
    boosted
}

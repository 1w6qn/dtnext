use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::SKIN_TABLE;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub use dtnext_rules_core::gallery::initialize;
use dtnext_rules_core::gallery::{flag, item_definition, leaf_definition, magazine_data, meta};
use crate::grant::gallery::{grant_bundles, rewards_from_list};

// 官方模板中的 f32 缩放包含 1.000008 等量化误差，不能按精确十进制边界拒绝。
const SCALE_EPSILON: f64 = 0.0001;

fn dict_entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    record.list(field)?.find_by_str("Key", key)
}

fn string<'a>(value: &'a Value, field: &str) -> RuleResult<&'a str> {
    nonempty(value.get(field).and_then(Value::as_str), field)
}

fn nonempty<'a>(value: Option<&'a str>, field: &str) -> RuleResult<&'a str> {
    value.filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{field} 必须是非空字符串")))
}

fn owned_leaf(state: &mut PlayerState, package: &Package, id: &str, now: i64) -> RuleResult<Value> {
    leaf_definition(package, id, now)?;
    state
        .get(&["gallery", "leafMap", id])
        .filter(Value::is_object)
        .ok_or_else(|| RuleError::bad_request(format!("尚未拥有特辑封面：{id}")))
}

fn type_name(package: &Package, value: &Value) -> RuleResult<String> {
    if let Some(raw) = value.as_i64() {
        return package
            .enum_name(ITEM_TYPE_ENUM, raw).map(str::to_string).or_bad_request("未知版面元素类型");
    }
    let name = value.str_or_empty();
    if matches!(
        name,
        "HOME_THEME"
            | "HOME_BACKGROUND"
            | "NAME_CARD_SKIN"
            | "PLAYER_AVATAR"
            | "STICKER"
            | "CHAR_SKIN"
    ) {
        Ok(name.to_string())
    } else {
        Err(RuleError::bad_request("版面元素类型无效"))
    }
}

/// 仅枚举官方支持的形艺素材；拥有记录本身不能把未知 id 变成合法素材。
fn released(record: Record<'_>, ty: &str, now: i64) -> bool {
    let field = match ty {
        "HOME_THEME" => "StartTime",
        "HOME_BACKGROUND" => "BgStartTime",
        "NAME_CARD_SKIN" => "SkinStartTime",
        "PLAYER_AVATAR" => "AvatarStartTs",
        _ => return true,
    };
    // 官方永久/默认素材使用有符号 -1，直接读 FBO，避免 JSON 解码的 u64 误读。
    record.i64(field).unwrap_or(0) <= now
}

fn built_in_skin_owned(
    state: &mut PlayerState,
    package: &Package,
    skin: Record<'_>,
    id: &str,
) -> bool {
    let Some(base) = skin.str("CharId") else {
        return false;
    };
    let target = skin.nonempty_str("TmplId")
        .unwrap_or(base);
    let Some(characters) = state
        .get(&["troop", "chars"])
        .and_then(|v| v.as_object().cloned())
    else {
        return false;
    };
    let Some(root) = package.root_record(SKIN_TABLE, "clz_Torappu_SkinTable") else {
        return false;
    };
    characters.values().any(|character| {
        if character.field_str("charId") != Some(base) {
            return false;
        }
        if target != base {
            if character.get("tmpl").and_then(|v| v.get(target)).is_none() {
                return false;
            }
            return dict_entry(root, "BuildinPatchMap", base)
                .and_then(|entry| entry.list("Value"))
                .and_then(|entries| entries.find_by_str("Key", target))
                .is_some_and(|entry| entry.str("Value") == Some(id));
        }
        if id == format!("{base}#1") {
            return true;
        }
        let phase = character.field_i64("evolvePhase")
            .unwrap_or(0);
        let Some(entries) =
            dict_entry(root, "BuildinEvolveMap", base).and_then(|entry| entry.list("Value"))
        else {
            return false;
        };
        (0..entries.len()).any(|index| {
            entries.table(index).is_some_and(|entry| {
                entry.i64_or_zero("Key") <= phase && entry.str("Value") == Some(id)
            })
        })
    })
}

fn owns_item(state: &mut PlayerState, package: &Package, ty: &str, id: &str, now: i64) -> bool {
    let Some(record) = item_definition(package, ty, id) else {
        return false;
    };
    if !released(record, ty, now) {
        return false;
    }
    match ty {
        "HOME_THEME" => {
            state.get_i64_or_zero(&["homeTheme", "themes", id, "unlock"])
                > 0
        }
        "HOME_BACKGROUND" => {
            state.get_i64_or_zero(&["background", "bgs", id, "unlock"])
                > 0
        }
        "NAME_CARD_SKIN" => {
            state
                .get(&["nameCardStyle", "skin", "state", id, "unlock"])
                .as_ref()
                .and_then(flag)
                == Some(true)
        }
        "PLAYER_AVATAR" => state.get(&["avatar", "avatar_icon", id]).is_some(),
        "STICKER" => state
            .get_i64(&["gallery", "stickerMap", id])
            .is_some_and(|ts| ts >= 0),
        "CHAR_SKIN" => {
            state.get_i64_or_zero(&["skin", "characterSkins", id]) > 0
                || built_in_skin_owned(state, package, record, id)
        }
        _ => false,
    }
}

fn blocked(state: &mut PlayerState, package: &Package, ty: &str, id: &str) -> RuleResult<bool> {
    let blacklist = dict_entry(magazine_data(package)?, "BlackListInDiy", ty)
        .and_then(|entry| entry.list("Value"))
        .is_some_and(|entries| entries.find_by_str("Key", id).is_some());
    Ok(blacklist || state.get(&["gallery", "offlineList", ty, id]).is_some())
}

fn validate_sub(record: Record<'_>, ty: &str, sub: i64) -> RuleResult {
    let count = match ty {
        "HOME_THEME" | "HOME_BACKGROUND" => record
            .list("MultiFormList")
            .map(|v| v.len() as i64)
            .unwrap_or(1),
        "NAME_CARD_SKIN" => record.i64("SkinTmplCnt").unwrap_or(1),
        _ => 1,
    }
    .max(1);
    RuleError::reject_if(sub < 0 || sub >= count, "版面元素的子模板编号越界")?;
    Ok(())
}

fn validate_element(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    element: &Value,
    skin: bool,
) -> RuleResult<(Value, String)> {
    let id = string(element, "id")?;
    let ty = type_name(package, element.get("type").unwrap_or(&Value::Null))?;
    if (ty == "CHAR_SKIN") != skin {
        return Err(RuleError::bad_request(
            "干员服装只能放在 charSkin，装饰元素只能放在 decorList",
        ));
    }
    let definition = item_definition(package, &ty, id)
        .ok_or_else(|| RuleError::bad_request(format!("未知版面素材：{id}")))?;
    if !owns_item(state, package, &ty, id, now) || blocked(state, package, &ty, id)? {
        return Err(RuleError::bad_request(format!(
            "版面素材未拥有、未开放或已停用：{id}"
        )));
    }
    let sub = element.field_i64("sub")
        .filter(|v| i32::try_from(*v).is_ok()).or_bad_request("版面元素 sub 必须是整数")?;
    validate_sub(definition, &ty, sub)?;
    let pos = element
        .field_array("pos").filter(|v| v.len() == 2).or_bad_request("版面元素 pos 必须有两个坐标")?;
    for value in pos {
        if !value
            .as_f64()
            .is_some_and(|v| v.is_finite() && (v as f32).is_finite())
        {
            return Err(RuleError::bad_request("版面元素坐标必须是有限单精度数值"));
        }
    }
    let scale = element
        .get("scale")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && (*v as f32).is_finite() && *v > 0.0)
        .or_bad_request("版面元素缩放必须为正的有限数值")?;
    let limits = magazine_data(package)?.dict_record("LeafDecorTypeMap", &ty)
        .or_internal("内容包缺少版面素材缩放限制")?;
    let min = limits.f32("MinScale").map(f64::from).or_internal("版面素材最小缩放无效")?;
    let max = limits.f32("MaxScale").map(f64::from).or_internal("版面素材最大缩放无效")?;
    if !min.is_finite() || !max.is_finite() || min <= 0.0 || max < min {
        return Err(RuleError::internal("版面素材缩放配置无效"));
    }
    if scale + SCALE_EPSILON < min || scale - SCALE_EPSILON > max {
        return Err(RuleError::bad_request("版面元素缩放超出官方范围"));
    }
    Ok((
        json!({"id": id, "type": element["type"], "sub": sub, "pos": pos, "scale": scale}),
        ty,
    ))
}

fn reward_response(rewards: Vec<GrantedItem>) -> Value {
    json!({"rewards": rewards.iter().map(|item| json!({
        "id": item.id, "count": item.count, "type": item.ty,
    })).collect::<Vec<_>>()})
}

pub fn first_rewards(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Value> {
    if state
        .get(&["gallery", "firstRewards"])
        .as_ref()
        .and_then(flag)
        == Some(true)
    {
        return Ok(json!({"rewards": []}));
    }
    let list = magazine_data(package)?
        .table("ConstData")
        .and_then(|data| data.list("SysUnlockRewards")).or_internal("内容包缺少形艺系统首次奖励")?;
    let rewards = rewards_from_list(package, list)?;
    let granted = grant_bundles(state, package, now, &rewards)?;
    state.set_value(&["gallery", "firstRewards"], json!(true))?;
    Ok(reward_response(granted))
}

pub fn change_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: Option<&[Option<String>]>,
) -> RuleResult<Value> {
    let squad = squad.or_bad_request("squad 必须是数组")?;
    let maximum = magazine_data(package)?
        .table("ConstData")
        .and_then(|data| data.i64("LeafDisplayMaxNum"))
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0).or_internal("内容包缺少特辑展示数量上限")?;
    RuleError::reject_if(squad.len() > maximum, "展示特辑数量超过上限")?;
    let mut seen = BTreeSet::new();
    for value in squad {
        let id = value.as_deref().filter(|id| !id.is_empty()).or_bad_request("展示特辑 id 无效")?;
        RuleError::reject_if(!seen.insert(id), "展示特辑不能重复")?;
        owned_leaf(state, package, id, now)?;
    }
    state.set_value(&["gallery", "magazineSquad"], json!(squad))?;
    Ok(json!({}))
}

// 仅投影玩家主动选入展示区的封面；不返回整份 gallery、获得时间或缩略图版本。
pub fn public_magazine_board(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Vec<Value> {
    let Ok(data) = magazine_data(package) else {
        return Vec::new();
    };
    let Some(maximum) = data
        .table("ConstData")
        .and_then(|const_data| const_data.i64("LeafDisplayMaxNum"))
        .and_then(|value| usize::try_from(value).ok())
    else {
        return Vec::new();
    };
    let Some(Value::Array(squad)) = state.get(&["gallery", "magazineSquad"]) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    squad
        .iter()
        .take(maximum)
        .filter_map(|value| {
            let id = value.as_str()?;
            if !seen.insert(id) {
                return None;
            }
            let leaf = leaf_definition(package, id, now).ok()?;
            let layout = state.get(&["gallery", "leafMap", id])?;
            if layout.field_str("leafId") != Some(id) {
                return None;
            }
            let mut counts = BTreeMap::<String, i64>::new();
            let decor: Vec<_> = layout.field_array("decorList")
                .into_iter()
                .flatten()
                .filter_map(|element| {
                    let (element, ty) = validate_element(state, package, now, element, false).ok()?;
                    let limit = leaf_decor_limit(leaf, &ty)?;
                    let count = counts.entry(ty).or_default();
                    if *count >= limit {
                        return None;
                    }
                    *count += 1;
                    Some(element)
                })
                .collect();
            let skin = layout
                .get("charSkin")
                .and_then(|value| validate_element(state, package, now, value, true).ok())
                .map(|(element, _)| element);
            Some(json!({"leafId": id, "decorList": decor, "charSkin": skin}))
        })
        .collect()
}

fn leaf_decor_limit(leaf: Record<'_>, ty: &str) -> Option<i64> {
    dict_entry(leaf, "LeafDecorMaxNumMap", ty)
        .and_then(|entry| entry.i64("Value"))
        .filter(|value| *value >= 0)
}

pub fn save_magazine<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    magazine: &'a Value,
) -> RuleResult<&'a str> {
    RuleError::reject_if(!magazine.is_object(), "magazine 必须是对象")?;
    let id = string(magazine, "leafId")?;
    let current = owned_leaf(state, package, id, now)?;
    let leaf = leaf_definition(package, id, now)?;
    let decor = magazine.field_array("decorList").or_bad_request("decorList 必须是数组")?;
    let mut counts = BTreeMap::<String, i64>::new();
    let mut canonical = Vec::with_capacity(decor.len());
    for element in decor {
        let (element, ty) = validate_element(state, package, now, element, false)?;
        let limit = leaf_decor_limit(leaf, &ty).or_bad_request("该封面不支持此类型装饰")?;
        let count = counts.entry(ty).or_default();
        *count += 1;
        RuleError::reject_if(*count > limit, "版面装饰数量超过官方上限")?;
        canonical.push(element);
    }
    let skin = match magazine.get("charSkin") {
        Some(value) if !value.is_null() => validate_element(state, package, now, value, true)?.0,
        _ => Value::Null,
    };
    let version = current.field_i64("version")
        .unwrap_or(0)
        .checked_add(1)
        .filter(|value| *value > 0 && *value <= i32::MAX as i64)
        .or_internal("特辑缩略图版本已超出客户端范围")?;
    let get_ts = current.field_i64("getTs").unwrap_or(now);
    state.set_value(&["gallery", "leafMap", id], json!({
        "leafId": id, "decorList": canonical, "charSkin": skin, "getTs": get_ts, "version": version,
    }))?;
    Ok(id)
}

pub fn collection_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    set_id: Option<&str>,
    mission_id: Option<&str>,
) -> RuleResult<Value> {
    let set_id = nonempty(set_id, "setId")?;
    let mission_id = nonempty(mission_id, "missionId")?;
    let collection = meta(package)?.table("ArtGalleryCollectData").or_internal("内容包缺少形艺收藏套组")?;
    let set = collection.dict_record("CollectionSets", set_id).or_bad_request("未知形艺收藏套组")?;
    RuleError::reject_if(set.i64_or_zero("StartTime") > now, "形艺收藏套组尚未开放")?;
    // CompleteTime 尚无“领奖截止”的客户端/抓包证据；不据此清除既有领奖资格。
    let mission = set.dict_record("MissionList", mission_id)
        .or_bad_request("该任务不属于请求的形艺收藏套组")?;
    if state
        .get(&["gallery", "collectionRewards", mission_id])
        .as_ref()
        .and_then(flag)
        == Some(true)
    {
        return Ok(json!({"rewards": []}));
    }
    let required = mission
        .i64("RequireItemCount").filter(|value| *value > 0).or_internal("形艺收藏任务阈值无效")?;
    let items = set.list("Items").or_internal("收藏套组缺少物品清单")?;
    let mut seen = BTreeSet::new();
    let mut count = 0_i64;
    for index in 0..items.len() {
        let item = items.table(index).or_internal("收藏套组物品损坏")?;
        let id = item.nonempty_str("ItemId").or_internal("收藏套组物品 id 缺失")?;
        let ty = item
            .i64("ItemType")
            .and_then(|raw| package.enum_name(ITEM_TYPE_ENUM, raw)).or_internal("收藏套组物品类型缺失")?;
        if !matches!(
            ty,
            "CHAR_SKIN" | "PLAYER_AVATAR" | "HOME_BACKGROUND" | "HOME_THEME" | "NAME_CARD_SKIN"
        ) {
            return Err(RuleError::internal("收藏套组含尚未支持的所有权类型"));
        }
        RuleError::internal_if(!seen.insert((ty, id)), "收藏套组含重复物品")?;
        RuleError::internal_if(item_definition(package, ty, id).is_none(), "收藏套组引用未知物品")?;
        if owns_item(state, package, ty, id, now) {
            count += 1;
        }
    }
    RuleError::reject_if(count < required, "收藏套组拥有数量未达到领奖条件")?;
    let list = mission.list("RewardList").or_internal("形艺收藏任务缺少奖励")?;
    let rewards = rewards_from_list(package, list)?;
    let granted = grant_bundles(state, package, now, &rewards)?;
    state.set_value(&["gallery", "collectionRewards", mission_id], json!(true))?;
    Ok(reward_response(granted))
}

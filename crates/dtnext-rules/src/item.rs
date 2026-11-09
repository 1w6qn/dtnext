//! /user/useItem —— 使用物品（M0 模块 #1）。
//!
//! 语义对齐旧实现（D:\develop\DoctorateTs\app\game\kernel\inventory.ts）：
//! - 余额来源按 ItemType 三选一：status 字段 / inventory[itemId] / consumable[itemId][instId].count；
//!   未登记的类型不校验（旧实现 canConsume 返回 null 即不拦截）；
//! - 礼包（item_table.ItemPackInfos.content 非空）按「份数 × content.count」发放内容物；
//! - AP_SUPPLY 按 item_table.ApSupplies[itemId].ap 折算成 AP_GAMEPLAY（配置缺失则 fail-closed）。

use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;

/// 物品类型枚举名（item_table 里 ItemType 字段引用它）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

/// 使用物品请求（客户端 POST body）。
#[derive(Debug, Clone)]
pub struct UseItemRequest {
    pub item_id: String,
    pub inst_id: Option<String>,
    pub count: i64,
}

impl UseItemRequest {
    pub fn new(item_id: impl Into<String>, inst_id: Option<String>, count: i64) -> Self {
        Self {
            item_id: item_id.into(),
            inst_id,
            count,
        }
    }
}

/// 发放出去的物品（响应里的 items 元素，字段对齐客户端 ItemBundle）。
#[derive(Debug, Clone)]
pub struct GrantedItem {
    pub id: String,
    pub count: i64,
    pub ty: String,
}

impl GrantedItem {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "id": self.id, "count": self.count, "type": self.ty })
    }
}

#[derive(Debug, Clone, Default)]
pub struct UseItemOutcome {
    pub items: Vec<GrantedItem>,
}

/// status 分区的余额字段（与旧实现 STATUS_TYPES 逐条对齐）。
pub(crate) fn status_field(item_type: &str) -> Option<&'static str> {
    Some(match item_type {
        "GOLD" => "gold",
        "DIAMOND" => "androidDiamond",
        "DIAMOND_SHD" => "diamondShard",
        "HGG_SHD" => "hggShard",
        "LGG_SHD" => "lggShard",
        "CLASSIC_SHD" => "classicShard",
        "SOCIAL_PT" => "socialPoint",
        "TKT_TRY" => "practiceTicket",
        "TKT_RECRUIT" => "recruitLicense",
        "TKT_INST_FIN" => "instantFinishTicket",
        "TKT_GACHA" => "gachaTicket",
        "TKT_GACHA_10" => "tenGachaTicket",
        "CLASSIC_TKT_GACHA" => "classicGachaTicket",
        "CLASSIC_TKT_GACHA_10" => "classicTenGachaTicket",
        _ => return None,
    })
}

/// 余额在 inventory[itemId] 的类型（旧实现 INVENTORY_TYPES）。
fn is_inventory_type(item_type: &str) -> bool {
    matches!(
        item_type,
        "MATERIAL"
            | "CARD_EXP"
            | "ACTIVITY_COIN"
            | "ACTIVITY_ITEM"
            | "PLOT_ITEM"
            | "TKT_GACHA_PRSV"
            | "EPGS_COIN"
            | "REP_COIN"
            | "VOUCHER_FULL_POTENTIAL"
            | "SO_CHAR_EXP"
    )
}

/// 余额在 consumable[itemId][instId].count 的类型（旧实现 CONSUMABLE_TYPES）。
pub(crate) fn is_consumable_type(item_type: &str) -> bool {
    matches!(
        item_type,
        "AP_SUPPLY"
            | "RENAMING_CARD"
            | "RENAMING_CARD_2"
            | "VOUCHER_PICK"
            | "VOUCHER_CGACHA"
            | "VOUCHER_MGACHA"
            | "LMTGS_COIN"
            | "LIMITED_TKT_GACHA_10"
            | "LINKAGE_TKT_GACHA_10"
            | "VOUCHER_ELITE_II_4"
            | "VOUCHER_ELITE_II_5"
            | "VOUCHER_ELITE_II_6"
            | "VOUCHER_SKIN"
            | "EXTERMINATION_AGENT"
            | "OPTIONAL_VOUCHER_PICK"
            | "VOUCHER_LEVELMAX_4"
            | "VOUCHER_LEVELMAX_5"
            | "VOUCHER_LEVELMAX_6"
            | "VOUCHER_SKILL_SPECIALLEVELMAX_4"
            | "VOUCHER_SKILL_SPECIALLEVELMAX_5"
            | "VOUCHER_SKILL_SPECIALLEVELMAX_6"
            | "ACTIVITY_POTENTIAL"
            | "ITEM_PACK"
            | "MATERIAL_ISSUE_VOUCHER"
            | "EXCLUSIVE_TKT_GACHA"
            | "EXCLUSIVE_TKT_GACHA_10"
    )
}

fn insufficient(name: &str) -> RuleError {
    RuleError::bad_request(format!("物品不足：{name}"))
}

/// 使用物品：校验余额 → 扣本体 → 发放产出（礼包 / 理智）。
pub fn use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
) -> Result<UseItemOutcome, RuleError> {
    if req.count <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }

    let (item_type, item_name) = item_meta(pkg, &req.item_id)?;

    // 产出先全部算出来（配置缺失在扣减之前 fail-closed，不吞物品）
    let pack = pack_content(pkg, &req.item_id);
    let mut ap_grant = 0i64;
    if item_type == "AP_SUPPLY" {
        match ap_supply_value(pkg, &req.item_id) {
            Some(ap) if ap > 0 => ap_grant = ap.saturating_mul(req.count),
            _ => {
                return Err(RuleError::bad_request(format!(
                    "该物品无法使用（缺少理智配置）：{}",
                    req.item_id
                )))
            }
        }
    }

    deduct(
        state,
        &item_type,
        &item_name,
        &req.item_id,
        req.inst_id.as_deref(),
        req.count,
    )?;

    let mut out = UseItemOutcome::default();
    if !pack.is_empty() {
        for bundle in &pack {
            let qty = bundle.count.saturating_mul(req.count);
            if qty == 0 {
                continue;
            }
            grant(state, now, &bundle.id, &bundle.ty, qty)?;
            out.items.push(GrantedItem {
                id: bundle.id.clone(),
                count: qty,
                ty: bundle.ty.clone(),
            });
        }
    } else if ap_grant > 0 {
        grant(state, now, "", "AP_GAMEPLAY", ap_grant)?;
        out.items.push(GrantedItem {
            id: String::new(),
            count: ap_grant,
            ty: "AP_GAMEPLAY".to_string(),
        });
    }
    Ok(out)
}

/// 只读校验一批使用命令是否可执行（第一次使用 useItems 时整体预检，避免部分生效）。
///
/// 与 [`use_item`] 的执行前校验同口径：数量为正、物品存在、AP 补给配置齐备、余额足够。
pub fn check_use_item(pkg: &Package, state: &mut PlayerState, req: &UseItemRequest) -> Result<(), RuleError> {
    if req.count <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let (item_type, item_name) = item_meta(pkg, &req.item_id)?;
    if item_type == "AP_SUPPLY" {
        match ap_supply_value(pkg, &req.item_id) {
            Some(ap) if ap > 0 => {}
            _ => {
                return Err(RuleError::bad_request(format!(
                    "该物品无法使用（缺少理智配置）：{}",
                    req.item_id
                )))
            }
        }
    }
    check_balance(
        state,
        &item_type,
        &item_name,
        &req.item_id,
        req.inst_id.as_deref(),
        req.count,
    )
}

/// 物品类型名 + 显示名（item_table.Items 缺失 → 400）。
pub(crate) fn item_meta(pkg: &Package, item_id: &str) -> Result<(String, String), RuleError> {
    let rec = pkg
        .record("item_table", "Items", item_id)
        .ok_or_else(|| RuleError::bad_request(format!("物品不存在：{item_id}")))?;
    let ty = rec.i64("ItemType").unwrap_or(0);
    let name = rec.str("Name").unwrap_or(item_id).to_string();
    let ty = pkg
        .enum_name(ITEM_TYPE_ENUM, ty)
        .unwrap_or("NONE")
        .to_string();
    Ok((ty, name))
}

/// 余额校验：按类型选余额来源，不足直接报错（只读）。
fn check_balance(
    state: &mut PlayerState,
    item_type: &str,
    item_name: &str,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> Result<(), RuleError> {
    if let Some(field) = status_field(item_type) {
        let cur = state.get_i64(&["status", field]).unwrap_or(0);
        if cur < count {
            return Err(insufficient(item_name));
        }
        return Ok(());
    }
    if is_consumable_type(item_type) {
        let inst = inst_id.unwrap_or("");
        let path = ["consumable", item_id, inst, "count"];
        let cur = state.get_i64(&path).unwrap_or(0);
        if cur < count {
            return Err(insufficient(item_name));
        }
        return Ok(());
    }
    let cur = state.inventory_count(item_id);
    if cur < count {
        return Err(insufficient(item_name));
    }
    Ok(())
}

/// 扣减本体：先校验余额，再按同一来源扣减（不产生负库存）。
pub(crate) fn deduct(
    state: &mut PlayerState,
    item_type: &str,
    item_name: &str,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> Result<(), RuleError> {
    check_balance(state, item_type, item_name, item_id, inst_id, count)?;
    if let Some(field) = status_field(item_type) {
        let cur = state.get_i64(&["status", field]).unwrap_or(0);
        state.set_i64(&["status", field], cur - count)?;
        return Ok(());
    }
    if is_consumable_type(item_type) {
        let inst = inst_id.unwrap_or("");
        let path = ["consumable", item_id, inst, "count"];
        let cur = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, cur - count)?;
        return Ok(());
    }
    // inventory 类型与未登记类型：都落在 inventory[itemId]
    let _ = is_inventory_type(item_type);
    state.inventory_add(item_id, -count)?;
    Ok(())
}

/// 发放理智（AP_GAMEPLAY，与参考实现同口径）：
/// 先按 lastApAddTime 补自然恢复（上限 maxAp），再叠加数额（购买/补给可超过上限）。
pub fn grant_ap(state: &mut PlayerState, now: i64, qty: i64) -> Result<i64, RuleError> {
    let mut cur = state.get_i64(&["status", "ap"]).unwrap_or(0);
    let max = state.get_i64(&["status", "maxAp"]).unwrap_or(0);
    let last = state.get_i64(&["status", "lastApAddTime"]).unwrap_or(now);
    if max > 0 && cur < max {
        let natural = (now - last).div_euclid(360).max(0);
        cur = cur.saturating_add(natural).min(max);
    }
    let next = cur.saturating_add(qty);
    state.set_i64(&["status", "ap"], next)?;
    state.set_i64(&["status", "lastApAddTime"], now)?;
    Ok(next)
}

/// 发放物品：按类型落到 status / consumable / inventory；AP_GAMEPLAY 累加理智。
pub(crate) fn grant(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    item_type: &str,
    qty: i64,
) -> Result<(), RuleError> {
    if let Some(field) = status_field(item_type) {
        let cur = state.get_i64(&["status", field]).unwrap_or(0);
        state.set_i64(&["status", field], cur + qty)?;
        return Ok(());
    }
    match item_type {
        "AP_GAMEPLAY" => {
            grant_ap(state, now, qty)?;
            Ok(())
        }
        _ if is_consumable_type(item_type) => {
            let path = ["consumable", item_id, "", "count"];
            let cur = state.get_i64(&path).unwrap_or(0);
            state.set_i64(&path, cur + qty)?;
            Ok(())
        }
        _ => {
            state.inventory_add(item_id, qty)?;
            Ok(())
        }
    }
}

/// 礼包内容（item_table.ItemPackInfos[itemId].Content）。
fn pack_content(pkg: &Package, item_id: &str) -> Vec<GrantedItem> {
    let Some(pack) = pkg.record("item_table", "ItemPackInfos", item_id) else {
        return Vec::new();
    };
    let Some(list) = pack.list("Content") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(list.len());
    for i in 0..list.len() {
        let Some(bundle) = list.table(i) else { continue };
        let ty_num = bundle.i64("Type").unwrap_or(0);
        let ty = pkg
            .enum_name(ITEM_TYPE_ENUM, ty_num)
            .unwrap_or("NONE")
            .to_string();
        out.push(GrantedItem {
            id: bundle.str("Id").unwrap_or("").to_string(),
            count: bundle.i64("Count").unwrap_or(1),
            ty,
        });
    }
    out
}

/// AP_SUPPLY 对应理智数额（item_table.ApSupplies[itemId].ap）。
fn ap_supply_value(pkg: &Package, item_id: &str) -> Option<i64> {
    pkg.record("item_table", "ApSupplies", item_id)?.i64("Ap")
}

/// 内容包 → 物品类型名（诊断/测试用）。
pub fn item_type_name(pkg: &Package, item_id: &str) -> Option<String> {
    let rec = pkg.record("item_table", "Items", item_id)?;
    let ty = rec.i64("ItemType").unwrap_or(0);
    pkg.enum_name(ITEM_TYPE_ENUM, ty).map(|s| s.to_string())
}

/// 修正后的礼包内容（份数倍乘后），供响应/测试断言。
pub fn pack_rewards(pkg: &Package, item_id: &str, uses: i64) -> Vec<GrantedItem> {
    pack_content(pkg, item_id)
        .into_iter()
        .map(|mut it| {
            it.count = it.count.saturating_mul(uses);
            it
        })
        .collect()
}

#[allow(dead_code)]
type Map = HashMap<String, i64>;

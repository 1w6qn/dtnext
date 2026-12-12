//! 单项与批量使用物品。
//!
//! 直接使用仅允许理智补给与礼包；改名卡、凭证等由专用规则入口消费。
//! - 余额来源按 ItemType 三选一：status 字段 / inventory[itemId] / consumable[itemId][instId].count；
//! - 礼包按 ItemPackInfos.Content 发放，缺失/不支持的配置拒绝使用并保留本体；
//! - AP_SUPPLY 按 ApSupplies.Ap 折算理智，先计自然恢复，再校验 ApBuyThreshold；
//! - 公开入口成功后才提交隔离状态，失败不留下扣物品或部分发奖。


use dtnext_data::Package;
use dtnext_state::{PlayerState, WalletCurrency};

use crate::RuleError;

/// 物品类型枚举名（item_table 里 ItemType 字段引用它）。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

/// 使用物品请求（客户端 POST body）。
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GrantedItem {
    pub id: String,
    pub count: i64,
    #[serde(rename = "type")]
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
pub(crate) fn status_currency(item_type: &str) -> Option<dtnext_state::WalletCurrency> {
    use dtnext_state::WalletCurrency::*;
    Some(match item_type {
        "GOLD" => Gold,
        "DIAMOND" => AndroidDiamond,
        "DIAMOND_SHD" => DiamondShard,
        "HGG_SHD" => HggShard,
        "LGG_SHD" => LggShard,
        "CLASSIC_SHD" => ClassicShard,
        "SOCIAL_PT" => SocialPoint,
        "TKT_TRY" => PracticeTicket,
        "TKT_RECRUIT" => RecruitLicense,
        "TKT_INST_FIN" => InstantFinishTicket,
        "TKT_GACHA" => GachaTicket,
        "TKT_GACHA_10" => TenGachaTicket,
        "CLASSIC_TKT_GACHA" => ClassicGachaTicket,
        "CLASSIC_TKT_GACHA_10" => ClassicTenGachaTicket,
        _ => return None,
    })
}

pub(crate) fn status_field(item_type: &str) -> Option<&'static str> {
    status_currency(item_type).map(dtnext_state::WalletCurrency::status_field)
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
            | "VOUCHER_SKIN_V2"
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

/// 使用物品：在隔离状态中校验、扣减与发奖，成功后一次提交。
pub fn use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
) -> Result<UseItemOutcome, RuleError> {
    use_items(pkg, state, now, std::slice::from_ref(req))
}

/// 同一批中后续物品可以使用前项的产出；全部成功后才提交状态。
pub fn use_items(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    requests: &[UseItemRequest],
) -> Result<UseItemOutcome, RuleError> {
    let mut next = state.fork();
    let mut outcome = UseItemOutcome::default();
    for req in requests {
        apply_use_item(pkg, &mut next, now, req, &mut outcome)?;
    }
    *state = next;
    Ok(outcome)
}

fn apply_use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
    outcome: &mut UseItemOutcome,
) -> Result<(), RuleError> {
    let (item_type, item_name, pack, ap_grant) = use_item_plan(pkg, req)?;
    check_consumable_expiry(state, &req.item_id, req.inst_id.as_deref(), now)?;
    if ap_grant > 0 {
        let threshold = pkg
            .root_record("gamedata_const", "clz_Torappu_GameDataConsts")
            .and_then(|record| record.i64("ApBuyThreshold"))
            .filter(|threshold| *threshold > 0)
            .ok_or_else(|| RuleError::bad_request("该物品无法使用（缺少理智上限配置）"))?;
        let next = current_ap(state, now)
            .checked_add(ap_grant)
            .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
        if next > threshold {
            return Err(RuleError::bad_request("使用后理智将超过上限"));
        }
    }

    Resource::of(&item_type, &req.item_id, req.inst_id.as_deref())
        .debit(state, Some((pkg, now)), &item_name, req.count)?;

    for bundle in pack {
        grant(state, now, &bundle.id, &bundle.ty, bundle.count)?;
        outcome.items.push(bundle);
    }
    if ap_grant > 0 {
        // 理智恢复只写 status.ap：参考实现（DoctorateTs inventory.resolveUseItemRewards）
        // 的 items 只含礼包产出，理智条目不进回执，否则客户端会拿到 id 为空的物品条目。
        grant(state, now, "", "AP_GAMEPLAY", ap_grant)?;
    }
    Ok(())
}

/// 只读校验单条命令的类型、配置、数量与余额。
///
/// 无业务时间参数，不校验过期或自然恢复后的理智；完整校验由 [`use_item`] 执行。
/// 批量命令必须在同一个隔离状态上顺序执行，不能用逐条余额预检替代累计校验。
pub fn check_use_item(
    pkg: &Package,
    state: &mut PlayerState,
    req: &UseItemRequest,
) -> Result<(), RuleError> {
    let (item_type, item_name, _, _) = use_item_plan(pkg, req)?;
    Resource::of(&item_type, &req.item_id, req.inst_id.as_deref())
        .check(state, &item_name, req.count).map(|_| ())
}

fn use_item_plan(
    pkg: &Package,
    req: &UseItemRequest,
) -> Result<(String, String, Vec<GrantedItem>, i64), RuleError> {
    if req.count <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let (item_type, item_name) = item_meta(pkg, &req.item_id)?;
    let (pack, ap_grant) = match item_type.as_str() {
        "ITEM_PACK" => (pack_content(pkg, &req.item_id, req.count)?, 0),
        "AP_SUPPLY" => {
            let ap = ap_supply_value(pkg, &req.item_id)
                .filter(|ap| *ap > 0)
                .ok_or_else(|| {
                    RuleError::bad_request(format!(
                        "该物品无法使用（缺少理智配置）：{}",
                        req.item_id
                    ))
                })?;
            let ap = ap
                .checked_mul(req.count)
                .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
            (Vec::new(), ap)
        }
        _ => return Err(RuleError::bad_request("该物品不能直接使用")),
    };
    Ok((item_type, item_name, pack, ap_grant))
}

/// 正的 ts 是消耗品实例的有效期；缺失/非正值保留永久条目语义，边界 ts==now 仍有效。
pub(crate) fn check_consumable_expiry(
    state: &mut PlayerState,
    item_id: &str,
    inst_id: Option<&str>,
    now: i64,
) -> Result<(), RuleError> {
    let expiry = state
        .get_i64(&["consumable", item_id, inst_id.unwrap_or(""), "ts"])
        .unwrap_or(0);
    if expiry > 0 && expiry < now {
        return Err(RuleError::bad_request("物品已过期"));
    }
    Ok(())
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Resource<'a> {
    Wallet(WalletCurrency),
    Inventory(&'a str),
    Consumable(&'a str, &'a str),
}

impl<'a> Resource<'a> {
    pub(crate) fn of(ty: &str, id: &'a str, inst: Option<&'a str>) -> Self {
        if let Some(currency) = status_currency(ty) {
            Self::Wallet(currency)
        } else if is_consumable_type(ty) {
            Self::Consumable(id, inst.unwrap_or(""))
        } else {
            Self::Inventory(id)
        }
    }

    pub(crate) fn material(id: &'a str, gold: bool) -> Self {
        if gold { Self::Wallet(WalletCurrency::Gold) } else { Self::Inventory(id) }
    }

    pub(crate) fn totals(
        costs: impl Iterator<Item = (Self, i64)>,
    ) -> Option<std::collections::BTreeMap<Self, i64>> {
        let mut totals = std::collections::BTreeMap::new();
        for (resource, count) in costs.filter(|(_, n)| *n > 0) {
            let total = totals.entry(resource).or_insert(0i64);
            *total = total.checked_add(count)?;
        }
        Some(totals)
    }

    pub(crate) fn balance(self, state: &mut PlayerState) -> i64 {
        match self {
            Self::Wallet(currency) => state.wallet_balance(currency),
            Self::Inventory(id) => state.inventory_count(id),
            Self::Consumable(id, inst) => state.get_i64(&["consumable", id, inst, "count"]).unwrap_or(0),
        }
    }

    fn set(self, state: &mut PlayerState, count: i64) -> Result<(), RuleError> {
        match self {
            Self::Wallet(currency) => state.wallet_set(currency, count)?,
            Self::Inventory(id) => state.inventory_set(id, count)?,
            Self::Consumable(id, inst) => state.set_i64(&["consumable", id, inst, "count"], count)?,
        };
        Ok(())
    }

    pub(crate) fn credit(self, state: &mut PlayerState, count: i64) -> Result<i64, RuleError> {
        if count < 0 {
            return Err(RuleError::bad_request("到账数量不能为负"));
        }
        let next = self.balance(state).checked_add(count)
            .ok_or_else(|| RuleError::bad_request("物品数量溢出"))?;
        self.set(state, next)?;
        Ok(next)
    }

    fn check(self, state: &mut PlayerState, name: &str, count: i64) -> Result<i64, RuleError> {
        if count <= 0 {
            return Err(RuleError::bad_request("数量必须为正整数"));
        }
        let balance = self.balance(state);
        if balance < count {
            return Err(insufficient(name));
        }
        Ok(balance - count)
    }

    /// 预付制造成本在收货时统一记进度，预扣和退还均不发事件。
    pub(crate) fn debit(
        self,
        state: &mut PlayerState,
        event: Option<(&Package, i64)>,
        name: &str,
        count: i64,
    ) -> Result<(), RuleError> {
        let remaining = self.check(state, name, count)?;
        self.set(state, remaining)?;
        if let (Self::Wallet(WalletCurrency::Gold), Some((package, now))) = (self, event) {
            crate::mission::mission_only::record_gold(state, package, now, count)?;
        }
        Ok(())
    }
}

pub(crate) fn first_shortage<'a>(
    state: &mut PlayerState,
    costs: impl Iterator<Item = (&'a str, bool, i64)>,
) -> Option<(&'a str, i64, i64)> {
    let mut totals = std::collections::BTreeMap::new();
    for (id, gold, count) in costs.filter(|(_, _, n)| *n > 0) {
        let key = Resource::material(id, gold);
        let (total, have) = totals.entry(key).or_insert_with(|| {
            let balance = key.balance(state);
            (0i64, balance)
        });
        let Some(need) = total.checked_add(count) else {
            return Some((id, i64::MAX, *have));
        };
        if *have < need {
            return Some((id, need, *have));
        }
        *total = need;
    }
    None
}

pub(crate) fn pay_materials<'a>(
    state: &mut PlayerState,
    event: Option<(&Package, i64)>,
    costs: impl Iterator<Item = (&'a str, bool, i64)>,
) -> Result<(), RuleError> {
    let costs = costs.map(|(id, gold, count)| (Resource::material(id, gold), count));
    let totals = Resource::totals(costs).ok_or_else(|| RuleError::bad_request("材料消耗溢出"))?;
    for (&resource, &count) in &totals {
        resource.check(state, "材料", count)?;
    }
    for (resource, count) in totals {
        resource.debit(state, event, "材料", count)?;
    }
    Ok(())
}

pub(crate) fn debit_gold(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    amount: i64,
) -> Result<(), RuleError> {
    if amount <= 0 {
        return Ok(());
    }
    Resource::Wallet(WalletCurrency::Gold)
        .debit(state, Some((package, now)), "龙门币", amount)
}

/// 发放理智（AP_GAMEPLAY，与参考实现同口径）：
/// 先按 lastApAddTime 补自然恢复（上限 maxAp），再叠加数额（购买/补给可超过上限）。
pub fn grant_ap(state: &mut PlayerState, now: i64, qty: i64) -> Result<i64, RuleError> {
    let next = current_ap(state, now)
        .checked_add(qty)
        .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
    state.wallet_set(dtnext_state::WalletCurrency::Ap, next)?;
    state.set_i64(&["status", "lastApAddTime"], now)?;
    Ok(next)
}

/// 客户端仓库说明：有期限的药剂到期后自动使用，兑换理智不超过上限。
pub(crate) fn auto_use_expired_ap(state: &mut PlayerState, package: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(limit) = package.root_record("gamedata_const", "clz_Torappu_GameDataConsts")
        .and_then(|row| row.i64("ApBuyThreshold")).filter(|&limit| limit > 0) else { return Ok(false) };
    let mut used = false;
    let mut amount = 0i64;
    for id in state.object_keys(&["consumable"]).unwrap_or_default() {
        let Some(ap) = package.record("item_table", "ApSupplies", &id)
            .filter(|row| row.bool("HasTs") == Some(true))
            .and_then(|row| row.i64("Ap")).filter(|&ap| ap > 0) else { continue };
        for inst in state.object_keys(&["consumable", &id]).unwrap_or_default() {
            let path = ["consumable", &id, &inst];
            let expires = state.get_i64(&[path[0], path[1], path[2], "ts"]).unwrap_or(0);
            let count = state.get_i64(&[path[0], path[1], path[2], "count"]).unwrap_or(0);
            if count > 0 && expires > 0 && expires < now {
                state.remove_value_with_delta(&path)?;
                amount = amount.saturating_add(ap.saturating_mul(count));
                used = true;
            }
        }
    }
    let room = limit.saturating_sub(current_ap(state, now)).max(0);
    let gain = amount.min(room);
    if gain > 0 { grant_ap(state, now, gain)?; }
    Ok(used)
}

/// 只读计算自然恢复后的理智，购买/补给须按此值做同口径上限校验。
pub(crate) fn current_ap(state: &mut PlayerState, now: i64) -> i64 {
    let mut cur = state.get_i64(&["status", "ap"]).unwrap_or(0);
    let max = state.get_i64(&["status", "maxAp"]).unwrap_or(0);
    let last = state.get_i64(&["status", "lastApAddTime"]).unwrap_or(now);
    if max > 0 && cur < max {
        let natural = now.saturating_sub(last).div_euclid(360).max(0);
        cur = cur.saturating_add(natural).min(max);
    }
    cur
}

/// 延续自然恢复的余秒，满理智后再消费时从本次消费重新开始计算。
pub(crate) fn debit_ap(state: &mut PlayerState, now: i64, amount: i64) -> Result<bool, RuleError> {
    let balance = current_ap(state, now);
    if amount < 0 || balance < amount {
        return Ok(false);
    }
    let previous = state.get_i64(&["status", "ap"]).unwrap_or(0);
    let max = state.get_i64(&["status", "maxAp"]).unwrap_or(0);
    let clock = ["status", "lastApAddTime"];
    if amount > 0 && max > 0 && balance >= max {
        state.set_i64(&clock, now)?;
    } else if balance > previous {
        let last = state.get_i64(&clock).unwrap_or(now);
        let recovered = balance.saturating_sub(previous);
        state.set_i64(&clock, last.saturating_add(recovered.saturating_mul(360)))?;
    }
    if amount > 0 || balance != previous {
        state.wallet_set(dtnext_state::WalletCurrency::Ap, balance - amount)?;
    }
    Ok(true)
}

/// 作战返还不重置自然恢复的余秒；借用统一的自然恢复结算后再加回消耗。
pub(crate) fn refund_ap(state: &mut PlayerState, now: i64, amount: i64) -> Result<(), RuleError> {
    debit_ap(state, now, 0)?;
    let balance = state.wallet_balance(dtnext_state::WalletCurrency::Ap);
    let next = balance.checked_add(amount)
        .ok_or_else(|| RuleError::bad_request("理智返还溢出"))?;
    state.wallet_set(dtnext_state::WalletCurrency::Ap, next)?;
    Ok(())
}
/// 发放物品：按类型落到 status / consumable / inventory；AP_GAMEPLAY 累加理智。
pub(crate) fn grant(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    item_type: &str,
    qty: i64,
) -> Result<(), RuleError> {
    match item_type {
        "AP_GAMEPLAY" => {
            grant_ap(state, now, qty)?;
            Ok(())
        }
        "PLAYER_AVATAR" => {
            state.set_value(
                &["avatar", "avatar_icon", item_id],
                serde_json::json!({ "ts": now, "src": "other" }),
            )?;
            Ok(())
        }
        _ => Resource::of(item_type, item_id, None).credit(state, qty).map(|_| ()),
    }
}

/// 礼包内容（item_table.ItemPackInfos[itemId].Content），份数已倍乘。
fn pack_content(
    pkg: &Package,
    item_id: &str,
    uses: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let invalid = || RuleError::bad_request(format!("该物品无法使用（礼包配置缺失或无效）：{item_id}"));
    if uses <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let list = pkg
        .record("item_table", "ItemPackInfos", item_id)
        .and_then(|pack| pack.list("Content"))
        .filter(|list| !list.is_empty())
        .ok_or_else(invalid)?;
    let mut out = Vec::with_capacity(list.len());
    for i in 0..list.len() {
        let bundle = list.table(i).ok_or_else(invalid)?;
        let ty_num = bundle.i64("Type").ok_or_else(invalid)?;
        let ty = pkg
            .enum_name(ITEM_TYPE_ENUM, ty_num)
            .ok_or_else(invalid)?;
        if status_field(ty).is_none()
            && !is_inventory_type(ty)
            && !is_consumable_type(ty)
            && ty != "PLAYER_AVATAR"
        {
            return Err(RuleError::bad_request(format!(
                "该礼包包含尚不支持的奖励类型：{ty}"
            )));
        }
        let id = bundle.str("Id").filter(|id| !id.is_empty()).ok_or_else(invalid)?;
        let count = bundle
            .i64("Count")
            .filter(|count| *count > 0)
            .ok_or_else(invalid)?
            .checked_mul(uses)
            .ok_or_else(|| RuleError::bad_request("礼包产出数量溢出"))?;
        out.push(GrantedItem {
            id: id.to_string(),
            count,
            ty: ty.to_string(),
        });
    }
    Ok(out)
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
    pack_content(pkg, item_id, uses).unwrap_or_default()
}

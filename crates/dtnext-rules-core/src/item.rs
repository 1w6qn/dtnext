use crate::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::reward::GrantedItem;
use crate::tables::{FULL_POTENTIAL_CONTAINER, ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_data::Package;
use dtnext_state::{PlayerState, WalletCurrency};
use serde_json::Value;
use crate::RuleError;
pub use crate::reward::ITEM_TYPE_ENUM;

mod ap;
pub mod consumable;
pub use ap::{ap_regeneration_summary, current_ap, debit_ap, grant_ap, refresh_ap_clock, refund_ap};

/// 每日购买理智次数（仅在旧版内容包 BuyApTimeNoLimitFlag=false 时生效；参考实现 dailyRefresh 常量）。
pub fn buy_ap_daily_limit(package: &Package) -> Option<i64> {
    let unlimited = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .bool("BuyApTimeNoLimitFlag")?;
    (!unlimited).then_some(10)
}

/// status 分区的余额字段（与旧实现 STATUS_TYPES 逐条对齐）。
pub fn status_currency(item_type: &str) -> Option<dtnext_state::WalletCurrency> {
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

pub fn status_field(item_type: &str) -> Option<&'static str> {
    status_currency(item_type).map(dtnext_state::WalletCurrency::status_field)
}

/// 余额在 consumable[itemId][instId].count 的类型（旧实现 CONSUMABLE_TYPES）。
pub fn is_consumable_type(item_type: &str) -> bool {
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

/// 物品类型名 + 显示名（item_table.Items 缺失 → 400）。
pub fn item_meta(pkg: &Package, item_id: &str) -> Result<(String, String), RuleError> {
    let rec = pkg
        .record(ITEM_TABLE, ITEMS_CONTAINER, item_id)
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
pub enum Resource<'a> {
    Wallet(WalletCurrency),
    Inventory(&'a str),
    Consumable(&'a str, &'a str),
}

impl<'a> Resource<'a> {
    pub fn of(ty: &str, id: &'a str, inst: Option<&'a str>) -> Self {
        if let Some(currency) = status_currency(ty) {
            Self::Wallet(currency)
        } else if is_consumable_type(ty) {
            Self::Consumable(id, inst.unwrap_or(""))
        } else {
            Self::Inventory(id)
        }
    }

    pub fn material(id: &'a str, gold: bool) -> Self {
        if gold { Self::Wallet(WalletCurrency::Gold) } else { Self::Inventory(id) }
    }

    pub fn totals(
        costs: impl Iterator<Item = (Self, i64)>,
    ) -> Option<std::collections::BTreeMap<Self, i64>> {
        let mut totals = std::collections::BTreeMap::new();
        for (resource, count) in costs.filter(|(_, n)| *n > 0) {
            let total = totals.entry(resource).or_insert(0i64);
            *total = total.checked_add(count)?;
        }
        Some(totals)
    }

    pub fn balance(self, state: &mut PlayerState) -> i64 {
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

    pub fn credit(self, state: &mut PlayerState, count: i64) -> Result<i64, RuleError> {
        if count < 0 {
            return Err(RuleError::bad_request("到账数量不能为负"));
        }
        let next = self.balance(state).checked_add(count)
            .ok_or_else(|| RuleError::bad_request("物品数量溢出"))?;
        self.set(state, next)?;
        Ok(next)
    }

    pub fn check(self, state: &mut PlayerState, name: &str, count: i64) -> Result<i64, RuleError> {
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
    pub fn debit(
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

pub fn first_shortage<'a>(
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

pub fn pay_materials<'a>(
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

pub fn debit_gold(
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

pub fn item_type_name(pkg: &Package, item_id: &str) -> Option<String> {
    let rec = pkg.record(ITEM_TABLE, ITEMS_CONTAINER, item_id)?;
    let ty = rec.i64("ItemType").unwrap_or(0);
    pkg.enum_name(ITEM_TYPE_ENUM, ty).map(|s| s.to_string())
}

pub const GOLD_ID: &str = "4001";
pub const GOLD_TYPE: &str = "GOLD";

/// 满潜能凭证的道具类型名；仍必须按 FullPotentialCharacters 绑定干员。
pub const FULL_POTENTIAL_TYPE: &str = "VOUCHER_FULL_POTENTIAL";
pub const ARKODC_SUPPLY_PACK: &str = "randomMaterial_act53side";

pub fn full_potential_target(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> Option<i64> {
    let package = package?;
    if item_type_name(package, item_id).as_deref() != Some(FULL_POTENTIAL_TYPE) {
        return None;
    }
    if let Some(inst) = char_inst_id {
        let key = inst.to_string();
        let char_id = state
            .get(&["troop", "chars", &key])?
            .get("charId")?
            .as_str()?
            .to_string();
        return package
            .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
            .is_some_and(|row| row.str("ItemId") == Some(item_id))
            .then_some(inst);
    }
    let mut keys = state.object_keys(&["troop", "chars"])?;
    keys.sort();
    for key in keys {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        let Some(char_id) = state.get(&["troop", "chars", &key]).and_then(|row| {
            row.get("charId")
                .and_then(Value::as_str)
                .map(str::to_string)
        }) else {
            continue;
        };
        if package
            .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
            .is_some_and(|row| row.str("ItemId") == Some(item_id))
        {
            return Some(inst);
        }
    }
    None
}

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
            | FULL_POTENTIAL_TYPE
            | "SO_CHAR_EXP"
    )
}

/// 礼包内容（item_table.ItemPackInfos[itemId].Content），份数已倍乘。
pub fn pack_content(
    pkg: &Package,
    item_id: &str,
    uses: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let invalid = || RuleError::bad_request(format!("该物品无法使用（礼包配置缺失或无效）：{item_id}"));
    if uses <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let list = pkg
        .record(ITEM_TABLE, "ItemPackInfos", item_id)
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

/// 展开礼包用于奖励预览，配置无效时返回空列表。
pub fn pack_rewards(pkg: &Package, item_id: &str, uses: i64) -> Vec<GrantedItem> {
    pack_content(pkg, item_id, uses).unwrap_or_default()
}

/// 发放物品：按类型落到 status / consumable / inventory；AP_GAMEPLAY 累加理智。
pub fn grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    item_id: &str,
    item_type: &str,
    qty: i64,
) -> Result<(), RuleError> {
    match item_type {
        "AP_GAMEPLAY" => {
            grant_ap(state, package, now, qty)?;
            Ok(())
        }
        "PLAYER_AVATAR" => {
            state.set_value(
                &["avatar", "avatar_icon", item_id],
                serde_json::json!({ "ts": now, "src": "other" }),
            )?;
            Ok(())
        }
        _ if is_consumable_type(item_type) => {
            if qty == 0 {
                return Ok(());
            }
            // This fallback has no expiry payload; dated grants use the
            // existing source-specific entry points.
            consumable::grant(state, item_id, qty, -1, consumable::GrantSource::General)
        }
        _ => Resource::of(item_type, item_id, None).credit(state, qty).map(|_| ()),
    }
}

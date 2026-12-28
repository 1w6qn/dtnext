use crate::prelude::*;
use crate::reward::GrantedItem;
pub use crate::reward::ITEM_TYPE_ENUM;
use crate::tables::{FULL_POTENTIAL_CONTAINER, ITEM_TABLE};
use dtnext_state::WalletCurrency;

mod ap;
pub mod practice;
pub mod consumable;
pub use ap::{
    ap_regeneration_summary, current_ap, debit_ap, grant_ap, refresh_ap_clock, refund_ap,
};

pub fn buy_ap_unlimited(package: &Package) -> Option<bool> {
    crate::gamedata::feature_flag(package, "BuyApTimeNoLimitFlag")
}

macro_rules! wallet_items {
    ($($kind:literal => $currency:ident),+ $(,)?) => {
        pub fn wallet_currency(item_type: &str) -> Option<WalletCurrency> {
            match item_type {
                $($kind => Some(WalletCurrency::$currency),)+
                _ => None,
            }
        }

        pub fn wallet_item_type(currency: WalletCurrency) -> Option<&'static str> {
            match currency {
                $(WalletCurrency::$currency => Some($kind),)+
                WalletCurrency::IosDiamond => None,
            }
        }
    };
}

wallet_items! {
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
    "AP_GAMEPLAY" => Ap,
}

pub fn status_currency(item_type: &str) -> Option<WalletCurrency> {
    // 理智发放还需维护恢复时钟，不能走普通余额写入。
    wallet_currency(item_type).filter(|currency| *currency != WalletCurrency::Ap)
}

pub fn status_field(item_type: &str) -> Option<&'static str> {
    status_currency(item_type).map(dtnext_state::WalletCurrency::status_field)
}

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
            | "LINKAGE_TKT_GACHA"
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

pub fn item_meta(pkg: &Package, item_id: &str) -> RuleResult<(String, String)> {
    let rec = pkg
        .item(item_id)
        .ok_or_else(|| RuleError::bad_request(format!("物品不存在：{item_id}")))?;
    let name = rec.str("Name").unwrap_or(item_id).to_string();
    let ty = rec
        .enum_name("ItemType", ITEM_TYPE_ENUM)
        .ok_or_else(|| RuleError::internal(format!("物品类型缺失或无效 {item_id}")))?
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
        if gold {
            Self::Wallet(WalletCurrency::Gold)
        } else {
            Self::Inventory(id)
        }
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
            Self::Consumable(id, inst) => state.get_i64_or_zero(&["consumable", id, inst, "count"]),
        }
    }

    #[track_caller]
    fn set(self, state: &mut PlayerState, count: i64) -> RuleResult {
        match self {
            Self::Wallet(currency) => state.wallet_set(currency, count)?,
            Self::Inventory(id) => state.inventory_set(id, count)?,
            Self::Consumable(id, inst) => {
                state.set_i64(&["consumable", id, inst, "count"], count)?
            }
        };
        Ok(())
    }

    #[track_caller]
    pub fn credit(self, state: &mut PlayerState, count: i64) -> RuleResult<i64> {
        RuleError::reject_if(count < 0, "到账数量不能为负")?;
        let next = self
            .balance(state)
            .checked_add(count)
            .or_bad_request("物品数量溢出")?;
        self.set(state, next)?;
        Ok(next)
    }

    pub fn check(self, state: &mut PlayerState, name: &str, count: i64) -> RuleResult<i64> {
        RuleError::reject_if(count <= 0, "数量必须为正整数")?;
        let balance = self.balance(state);
        if balance < count {
            return Err(insufficient(name));
        }
        Ok(balance - count)
    }

    /// 预付制造成本在收货时统一记进度，预扣和退还均不发事件。
    #[track_caller]
    pub fn debit(
        self,
        state: &mut PlayerState,
        event: Option<(&Package, i64)>,
        name: &str,
        count: i64,
    ) -> RuleResult {
        let remaining = self.check(state, name, count)?;
        self.set(state, remaining)?;
        state.record_rule(match self {
            Self::Wallet(_) => "钱包余额足够，扣除费用",
            Self::Inventory(_) => "库存足够，扣除材料",
            Self::Consumable(_, _) => "消耗指定道具实例",
        });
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
        let need = some_or!(total.checked_add(count), return Some((id, i64::MAX, *have)));
        if *have < need {
            return Some((id, need, *have));
        }
        *total = need;
    }
    None
}

#[track_caller]
pub fn pay_materials<'a>(
    state: &mut PlayerState,
    event: Option<(&Package, i64)>,
    costs: impl Iterator<Item = (&'a str, bool, i64)>,
) -> RuleResult {
    let costs = costs.map(|(id, gold, count)| (Resource::material(id, gold), count));
    let totals = Resource::totals(costs).or_bad_request("材料消耗溢出")?;
    for (&resource, &count) in &totals {
        resource.check(state, "材料", count)?;
    }
    for (resource, count) in totals {
        resource.debit(state, event, "材料", count)?;
    }
    Ok(())
}

#[track_caller]
pub fn debit_gold(state: &mut PlayerState, package: &Package, now: i64, amount: i64) -> RuleResult {
    if amount <= 0 {
        return Ok(());
    }
    Resource::Wallet(WalletCurrency::Gold).debit(state, Some((package, now)), "龙门币", amount)
}

pub fn item_type_name(pkg: &Package, item_id: &str) -> Option<String> {
    let rec = pkg.item(item_id)?;
    rec.enum_name("ItemType", ITEM_TYPE_ENUM).map(str::to_owned)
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
        let Some(char_id) = state
            .get(&["troop", "chars", &key])
            .and_then(|row| row.field_str("charId").map(str::to_string))
        else {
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

fn is_pack_reward_type(ty: &str) -> bool {
    status_currency(ty).is_some()
        || is_inventory_type(ty)
        || is_consumable_type(ty)
        || ty == "PLAYER_AVATAR"
}

pub fn is_direct_reward_type(ty: &str) -> bool {
    is_pack_reward_type(ty)
        || matches!(ty, "AP_GAMEPLAY" | "FURN" | "CHAR_SKIN" | "HOME_BACKGROUND")
}

pub fn pack_content(pkg: &Package, item_id: &str, uses: i64) -> RuleResult<Vec<GrantedItem>> {
    let invalid =
        || RuleError::bad_request(format!("该物品无法使用（礼包配置缺失或无效）：{item_id}"));
    RuleError::reject_if(uses <= 0, "数量必须为正整数")?;
    let list = pkg
        .item_pack(item_id)
        .and_then(|pack| pack.list("Content"))
        .filter(|list| !list.is_empty())
        .ok_or_else(invalid)?;
    let mut out = Vec::with_capacity(list.len());
    for i in 0..list.len() {
        let bundle = list.table(i).ok_or_else(invalid)?;
        let ty = bundle.enum_name("Type", ITEM_TYPE_ENUM).ok_or_else(invalid)?;
        if !is_pack_reward_type(ty) {
            return Err(RuleError::bad_request(format!(
                "该礼包包含尚不支持的奖励类型：{ty}"
            )));
        }
        let id = bundle.nonempty_str("Id").ok_or_else(invalid)?;
        let count = bundle
            .i64("Count")
            .filter(|count| *count > 0)
            .ok_or_else(invalid)?
            .checked_mul(uses)
            .or_bad_request("礼包产出数量溢出")?;
        out.push(GrantedItem {
            id: id.to_string(),
            count,
            ty: ty.to_string(),
        });
    }
    Ok(out)
}

pub fn pack_rewards(pkg: &Package, item_id: &str, uses: i64) -> Vec<GrantedItem> {
    pack_content(pkg, item_id, uses).unwrap_or_default()
}

#[track_caller]
pub fn grant(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    item_id: &str,
    item_type: &str,
    qty: i64,
) -> RuleResult {
    let version = state.version();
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
            // 此路径不携带到期时间，限时物品由各来源单独发放。
            return consumable::grant(state, item_id, item_type, qty, -1, consumable::GrantSource::General);
        }
        _ => Resource::of(item_type, item_id, None)
            .credit(state, qty)
            .map(|_| ()),
    }?;
    if qty > 0 && state.version() != version {
        state.record_grant(item_id, item_type, qty);
    }
    Ok(())
}

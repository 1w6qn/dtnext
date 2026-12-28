use crate::prelude::*;
use crate::reward::RewardBundle;
pub use crate::reward::ITEM_TYPE_ENUM;
use crate::tables::{FULL_POTENTIAL_CONTAINER, ITEM_TABLE};
use dtnext_state::WalletCurrency;

mod ap;
pub mod practice;
pub mod consumable;
pub use ap::{
    ap_regeneration_summary, current_ap, debit_ap, grant_ap, record_edited_ap_cap, record_imported_ap_period,
    refresh_ap_clock, refund_ap,
};

pub fn merge_count(items: &mut Vec<(String, i64)>, id: &str, count: i64) {
    if let Some((_, total)) = items.iter_mut().find(|(key, _)| key == id) {
        *total += count;
    } else {
        items.push((id.to_owned(), count));
    }
}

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
    pub fn set(self, state: &mut PlayerState, count: i64) -> RuleResult {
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

pub fn reward_type_name(package: &Package, id: &str) -> Option<String> {
    item_type_name(package, id)
        .or_else(|| package.character(id).map(|_| "CHAR".to_owned()))
        .or_else(|| {
            package.root(crate::tables::BUILDING_TABLE)?
                .table("CustomData")?
                .dict_record("Furnitures", id)
                .map(|_| "FURN".to_owned())
        })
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
    let matches = |state: &mut PlayerState, key: &str| {
        let char_id = state.get_str(&["troop", "chars", key, "charId"])?;
        package.record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
            .filter(|row| row.str("ItemId") == Some(item_id))?;
        key.parse().ok()
    };
    match char_inst_id {
        Some(inst) => matches(state, &inst.to_string()),
        None => state.object_keys(&["troop", "chars"])?.into_iter()
            .find_map(|key| matches(state, &key)),
    }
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
        || matches!(ty, "PLAYER_AVATAR" | "STICKER" | "MAGAZINE_LEAF")
}

pub fn is_direct_reward_type(ty: &str) -> bool {
    is_pack_reward_type(ty)
        || matches!(ty, "AP_GAMEPLAY" | "FURN" | "CHAR_SKIN" | "HOME_BACKGROUND"
            | "HOME_THEME" | "NAME_CARD_SKIN" | "EMOTICON_SET" | "AUTOCHESS_SKIN")
}

pub fn pack_content(pkg: &Package, item_id: &str, uses: i64) -> RuleResult<Vec<RewardBundle>> {
    RuleError::reject_if(uses <= 0, "数量必须为正整数")?;
    let items = RewardBundle::new(item_id, uses, "ITEM_PACK").unpack(pkg)
        .map_err(|_| RuleError::bad_request(format!("该物品无法使用（礼包配置缺失或无效）：{item_id}")))?;
    if let Some(item) = items.iter().find(|item| !is_pack_reward_type(&item.item_type)) {
        return Err(RuleError::bad_request(format!(
            "该礼包包含尚不支持的奖励类型：{}", item.item_type
        )));
    }
    Ok(items)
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
            let path = ["avatar", "avatar_icon", item_id];
            if !state.contains(&path) {
                state.set_value(&path, json!({ "ts": now, "src": "other" }))?;
            }
            Ok(())
        }
        _ if is_consumable_type(item_type) => {
            if qty == 0 {
                return Ok(());
            }
            // 此路径不携带到期时间，限时物品由各来源单独发放。
            return consumable::grant(state, item_id, item_type, qty, -1);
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

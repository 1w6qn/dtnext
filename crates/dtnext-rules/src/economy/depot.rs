// 自选白名单只证明可选范围，不能据此推断随机池等权。

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::item::{
    full_potential_target, is_consumable_type, item_type_name, status_field, Resource,
};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{GrantOutcome, ITEM_TYPE_ENUM};
use std::collections::{BTreeMap, HashMap};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::grant::{grant_rewards_with_chars, MAX_CHAR_GRANTS_PER_BUNDLE};
use crate::random::fnv1a_add;

pub(crate) mod special_recruit;

mod material_vouchers {
    use std::collections::{HashMap, HashSet};

    use dtnext_data::Package;

    use super::{item_type_name, real_type, VoucherItem, ITEMS_CONTAINER, ITEM_TABLE};
    use dtnext_rules_core::reward::ITEM_TYPE_ENUM;

    pub(super) struct MaterialVoucherPools {
        pools: HashMap<String, Vec<VoucherItem>>,
    }

    impl MaterialVoucherPools {
        pub(super) fn compile(package: &Package) -> Self {
            let mut candidates: HashMap<String, Vec<(i64, VoucherItem)>> = HashMap::new();
            let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
            for item_id in package
                .keys(ITEM_TABLE, ITEMS_CONTAINER)
                .unwrap_or_default()
            {
                let Some(row) = package.record(ITEM_TABLE, ITEMS_CONTAINER, &item_id) else {
                    continue;
                };
                let Some(relations) = row.list("VoucherRelateList") else {
                    continue;
                };
                let Some(reward_type) = real_type(package, &item_id) else {
                    continue;
                };
                for relation in relations.records() {
                    let (Some(voucher_id), Some(voucher_type)) =
                        (relation.str("VoucherId"), relation.i64("VoucherItemType"))
                    else {
                        continue;
                    };
                    // VoucherItemType describes the source voucher, not the reward.
                    let Some(expected_type) = item_type_name(package, voucher_id) else {
                        continue;
                    };
                    if package.enum_name(ITEM_TYPE_ENUM, voucher_type)
                        != Some(expected_type.as_str())
                        || !seen
                            .entry(voucher_id.to_owned())
                            .or_default()
                            .insert(item_id.clone())
                    {
                        continue;
                    }
                    candidates.entry(voucher_id.to_owned()).or_default().push((
                        row.i64("SortId").unwrap_or(i64::MAX),
                        VoucherItem {
                            id: item_id.clone(),
                            count: 1,
                            ty: reward_type.clone(),
                        },
                    ));
                }
            }
            let pools = candidates
                .into_iter()
                .map(|(id, mut items)| {
                    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                    (id, items.into_iter().map(|(_, item)| item).collect())
                })
                .collect();
            Self { pools }
        }

        pub(super) fn items(&self, voucher_id: &str) -> &[VoucherItem] {
            self.pools.get(voucher_id).map_or(&[], Vec::as_slice)
        }
    }
}

pub use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoucherItem {
    pub id: String,
    pub count: i64,
    pub ty: String,
}

impl VoucherItem {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "count": self.count, "type": self.ty })
    }
}

#[derive(Debug, Clone)]
pub struct VoucherInfo {
    pub voucher_type: String,
    pub pick_num: i64,
    pub bg_desc: Option<String>,
    pub extra: Value,
    pub items: Vec<VoucherItem>,
    pub valid_time: Option<(i64, i64)>,
}

#[derive(Debug, Clone, Default)]
pub struct VoucherTable {
    map: HashMap<String, VoucherInfo>,
    raw: Map<String, Value>,
}

impl VoucherTable {
    pub fn native_shop_choices(bytes: &[u8]) -> RuleResult<Self> {
        let mut out = Self::from_json(bytes)?;
        out.map.retain(|id, voucher| {
            matches!(id.as_str(), "voucher_recruitR3_1" | "voucher_recruitR4_1")
                || (voucher.voucher_type == "CHAR_VOUCHER"
                    && voucher.pick_num == 1
                    && !voucher.items.is_empty()
                    && voucher.items.iter().all(|item| item.ty == "CHAR")
                    && voucher
                        .valid_time
                        .is_none_or(|(start, end)| start > 0 && end > start))
        });
        out.raw.retain(|id, _| out.map.contains_key(id));
        Ok(out)
    }
    pub fn from_json(bytes: &[u8]) -> RuleResult<Self> {
        let value: Value = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("凭证表解析失败：{err}")))?;
        let Value::Object(root) = value else {
            return Err(RuleError::internal("凭证表不是 JSON 对象"));
        };
        let mut map = HashMap::new();
        for (item_id, entry) in &root {
            let obj = some_or!(entry.as_object(), continue);
            let Some(voucher_type) = obj.field_str("voucherType").map(str::to_owned) else {
                continue;
            };
            let Some(pick_num) = obj.field_i64("pickNum").filter(|&n| n > 0) else {
                continue;
            };
            let bg_desc = obj.field_str("voucherBgDec").map(|text| text.to_string());
            let extra = obj
                .get("extraDataDic")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let Some(items) = obj.field_array("itemList").and_then(|rows| {
                rows.iter()
                    .map(|r| {
                        Some(VoucherItem {
                            id: r["id"].as_str()?.to_owned(),
                            count: r["count"].as_i64().filter(|&n| n > 0)?,
                            ty: r["type"].as_str()?.to_owned(),
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            }) else {
                continue;
            };
            let valid_time = obj.get("validTimeInfo").and_then(explicit_window);
            map.insert(
                item_id.to_string(),
                VoucherInfo {
                    voucher_type,
                    pick_num,
                    bg_desc,
                    extra,
                    items,
                    valid_time,
                },
            );
        }
        Ok(Self { map, raw: root })
    }

    /// 商店发券不能把解析时缺省的 -1 当作明确的永久期限。
    pub(super) fn permanent_char_pick(&self, package: &Package, id: &str) -> bool {
        let Some(raw) = self.raw.get(id) else {
            return false;
        };
        if raw["voucherType"] != "CHAR_VOUCHER"
            || raw["pickNum"] != 1
            || raw["validTimeInfo"]["startTs"] != -1
            || raw["validTimeInfo"]["endTs"] != -1
        {
            return false;
        }
        let Some(info) = voucher_info(Some(package), Some(self), id) else {
            return false;
        };
        info.valid_time == Some((-1, -1))
            && raw["itemList"].as_array().is_some_and(|rows| {
                rows.len() == info.items.len()
                    && rows
                        .iter()
                        .all(|row| row["type"] == "CHAR" && row["count"] == 1)
            })
            && info.items.iter().all(|item| item.ty == "CHAR")
    }

    pub fn get(&self, item_id: &str) -> Option<&VoucherInfo> {
        self.map.get(item_id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

pub fn voucher_seed(uid: &str, seq: u64, now: i64, item_id: &str, count: i64) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    fnv1a_add(&mut hash, uid.as_bytes());
    fnv1a_add(&mut hash, &seq.to_le_bytes());
    fnv1a_add(&mut hash, &now.to_le_bytes());
    fnv1a_add(&mut hash, item_id.as_bytes());
    fnv1a_add(&mut hash, &count.to_le_bytes());
    hash ^ 0x9E37_79B9_7F4A_7C15
}

/// 单次请求的资源上限，不推断游戏经济规则；库存检查发生在分配抽样数组之前。
const MAX_VOUCHER_BATCH: i64 = 10_000;

fn real_type(package: &Package, id: &str) -> Option<String> {
    item_type_name(package, id).or_else(|| {
        package
            .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
            .map(|_| "CHAR".to_string())
    })
}

pub(super) fn explicit_window(raw: &Value) -> Option<(i64, i64)> {
    let (s, e) = (raw.field_i64("startTs")?, raw.field_i64("endTs")?);
    ((s == -1 || s >= 0) && (e == -1 || e > 0) && (s == -1 || e == -1 || s < e)).then_some((s, e))
}

fn redeemable_at(info: &VoucherInfo, now: i64) -> RuleResult<bool> {
    let (start, end) = info
        .valid_time
        .or_bad_request("原包未列出该凭证确切兑换期限，仅能预览，未扣除凭证。")?;
    Ok(in_time(start, end, now))
}

fn in_time(start: i64, end: i64, now: i64) -> bool {
    (start <= 0 || now >= start) && (end <= 0 || now < end)
}

/// 原生请求的实例 0 对应默认实例；只兼容发奖器确实存在的空键，不回退到 inventory。
fn stock_instance(
    state: &mut PlayerState,
    id: &str,
    inst: Option<&str>,
    now: i64,
    count: i64,
) -> Option<String> {
    if !(1..=MAX_VOUCHER_BATCH).contains(&count) {
        return None;
    }
    let mut key = match inst.unwrap_or("") {
        "" => String::new(),
        raw if raw.bytes().all(|ch| ch.is_ascii_digit()) => raw.parse::<i64>().ok()?.to_string(),
        _ => return None,
    };
    if key == "0" && !state.contains(&["consumable", id, "0"]) {
        key.clear();
    }
    let owned = state.get_i64(&["consumable", id, &key, "count"])?;
    let ts = state.get_i64(&["consumable", id, &key, "ts"])?;
    (owned >= count && (ts == -1 || ts > now)).then_some(key)
}

fn redeem_voucher<T>(
    state: &mut PlayerState,
    id: &str,
    inst: Option<&str>,
    now: i64,
    count: i64,
    grant: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<Option<T>> {
    let inst = some_or!(stock_instance(state, id, inst, now, count), return Ok(None));
    state.try_update(|next| {
        Resource::Consumable(id, &inst).debit(next, None, id, count)?;
        let out = grant(next)?;
        Ok(Some(out))
    })
}

fn material_pool(package: &Package, voucher_id: &str) -> Vec<VoucherItem> {
    package
        .cached_projection(|| material_vouchers::MaterialVoucherPools::compile(package))
        .items(voucher_id)
        .to_vec()
}

// CharVoucherItems 仅含 Id 和 DisplayType，自选范围优先取 VoucherRelateList。
pub fn voucher_info(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<VoucherInfo> {
    let package = package?;
    let ty = item_type_name(package, id)?;
    if !matches!(
        ty.as_str(),
        "VOUCHER_PICK" | "OPTIONAL_VOUCHER_PICK" | "MATERIAL_ISSUE_VOUCHER"
    ) {
        return None;
    }
    pick_info(package, table, id, &ty)
}

// Some original CN descriptions enumerate all candidates by name. Only accept
// this closed sentence shape and resolve every name uniquely in this package.
fn named_char_choices(package: &Package, description: &str) -> Option<Option<Vec<VoucherItem>>> {
    let (names, count) = description
        .strip_prefix("可从")?
        .strip_suffix("名干员之中选择其一。")?
        .rsplit_once('，')?;
    let choices = || {
        let count = match count {
            "一" => 1,
            "二" | "两" => 2,
            "三" => 3,
            "四" => 4,
            "五" => 5,
            "六" => 6,
            "七" => 7,
            "八" => 8,
            "九" => 9,
            "十" => 10,
            other => other.parse::<usize>().ok()?,
        };
        let names: Vec<_> = names.split('、').collect();
        if names.len() != count
            || names.iter().any(|name| name.is_empty())
            || names
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != count
        {
            return None;
        }
        struct OperatorsByName(HashMap<String, Option<String>>);
        let by_name = package.cached_projection(|| {
            let mut map = HashMap::new();
            for id in package
                .keys(CHARACTER_TABLE, CHARS_CONTAINER)
                .unwrap_or_default()
            {
                if !id.starts_with("char_") {
                    continue;
                }
                let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else {
                    continue;
                };
                if record.bool("IsNotObtainable") == Some(true) {
                    continue;
                }
                let Some(name) = record.nonempty_str("Name") else {
                    continue;
                };
                map.entry(name.to_owned())
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(id));
            }
            OperatorsByName(map)
        });
        names
            .into_iter()
            .map(|name| {
                Some(VoucherItem {
                    id: by_name.0.get(name)?.clone()?,
                    count: 1,
                    ty: "CHAR".into(),
                })
            })
            .collect()
    };
    Some(choices())
}

pub(crate) fn supply_choice_unit(id: &str, ty: &str) -> Option<i64> {
    match (ty, id) {
        ("OPTIONAL_VOUCHER_PICK", "voucher_chipPackage") => Some(1),
        ("OPTIONAL_VOUCHER_PICK", "voucher_5chipPackage") => Some(5),
        (
            "MATERIAL_ISSUE_VOUCHER",
            "premium_material_issue_voucher"
            | "advanced_material_issue_voucher"
            | "premium_material_voucher_perm"
            | "advanced_material_voucher_perm",
        ) => Some(1),
        _ => None,
    }
}
fn pick_info(
    package: &Package,
    table: Option<&VoucherTable>,
    id: &str,
    ty: &str,
) -> Option<VoucherInfo> {
    // Only explicitly bound inputs may supplement a missing window. A choice
    // list or an instance already in inventory does not prove a redemption period.
    let supplied = package.release.as_ref().and(table).and_then(|t| t.get(id));
    let item = package.record(ITEM_TABLE, ITEMS_CONTAINER, id)?;
    let native = if ty == "VOUCHER_PICK" {
        let row = package.record(ITEM_TABLE, "CharVoucherItems", id)?;
        if row.str("Id") != Some(id) {
            return None;
        }
        named_char_choices(package, item.str("Description")?)
            .map(|choices| choices.map(|items| ("CHAR_VOUCHER", items)))
    } else {
        // VoucherRelateList proves membership, not quantity. These two closed
        // original descriptions explicitly grant one piece or one portion.
        let usage = item.str("Usage").unwrap_or_default();
        let unit = usage.ends_with("一块。")
            || usage.contains("凭此券可领取一份")
            || usage.contains("凭此券可限时领取一份");
        let mut items = material_pool(package, id);
        let quantity = supply_choice_unit(id, ty);
        if let Some(quantity) = quantity {
            for item in &mut items {
                item.count = quantity
            }
        }
        ((unit || quantity.is_some()) && !items.is_empty())
            .then_some(Some(("MATERIAL_VOUCHER", items)))
    };
    if let Some(native) = native {
        let (kind, items) = native?;
        let linked = supplied.filter(|info| {
            info.voucher_type == kind
                && info.pick_num == 1
                && info.items.len() == items.len()
                && items.iter().all(|item| info.items.contains(item))
        });
        return Some(VoucherInfo {
            voucher_type: kind.into(),
            pick_num: 1,
            bg_desc: linked.and_then(|info| info.bg_desc.clone()),
            extra: linked
                .map(|info| info.extra.clone())
                .unwrap_or_else(|| json!({})),
            items,
            // These supply items have no global redemption deadline. For an old monthly edition
            // stock_instance still enforces the expiry of that particular issued instance.
            valid_time: linked
                .and_then(|info| info.valid_time)
                .or_else(|| supply_choice_unit(id, ty).map(|_| (-1, -1))),
        });
    }
    let info = supplied?.clone();
    if info.items.is_empty() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    for item in &info.items {
        if item.count <= 0 || !seen.insert(item.id.as_str()) {
            return None;
        }
        if real_type(package, &item.id)?.as_str() != item.ty {
            return None;
        }
    }
    Some(info)
}

pub fn detail_json(info: &VoucherInfo) -> Value {
    let mut preview = json!({
        "voucherType": info.voucher_type, "pickNum": info.pick_num,
        "voucherBgDec": info.bg_desc, "extraDataDic": info.extra,
        "itemList": info.items.iter().map(VoucherItem::to_json).collect::<Vec<_>>(),
        "voucherDescDetail": "",
    });
    if let Some((start, end)) = info.valid_time {
        preview["validTimeInfo"] = json!({"startTs":start,"endTs":end});
    }
    preview
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GachaKind {
    Character,
    Material,
}

impl GachaKind {
    fn item_type(self) -> &'static str {
        match self {
            Self::Character => "VOUCHER_CGACHA",
            Self::Material => "VOUCHER_MGACHA",
        }
    }
}

fn voucher_detail<'a>(info: &'a Value, id: &str) -> Option<&'a Value> {
    (info.get("voucherId")?.as_str()? == id && !info.get("pool")?.as_array()?.is_empty())
        .then_some(info)
}

fn random_info<'a>(
    package: &Package,
    table: Option<&'a VoucherTable>,
    id: &str,
    kind: GachaKind,
) -> Option<&'a Value> {
    package.release.as_ref()?;
    let field = match kind {
        GachaKind::Character => "charGacha",
        GachaKind::Material => "materialGacha",
    };
    (item_type_name(package, id).as_deref() == Some(kind.item_type())).then_some(())?;
    voucher_detail(table?.raw.get(id)?.get(field)?, id)
}

pub fn char_info_json(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<Value> {
    let pkg = package?;
    special_recruit::detail(pkg, id)
        .or_else(|| random_info(pkg, table, id, GachaKind::Character).cloned())
}

pub fn material_info_json_with_table(
    package: Option<&Package>,
    table: Option<&VoucherTable>,
    id: &str,
) -> Option<Value> {
    let package = package?;
    // VoucherRelateList links candidates, but does not encode the group/order,
    // quantity or odds of an unrelated random-material preview.
    let mut info = if let Some(info) = random_info(package, table, id, GachaKind::Material) {
        info.clone()
    } else {
        let rolls = observed_material_pool(package, id)?;
        let pool:Vec<_>=rolls.items.iter().map(|(entry,_)| json!({"itemId":entry.id,"itemType":entry.ty,
            "itemNum":entry.count,"groupId":"1","sortId":package.record(ITEM_TABLE, ITEMS_CONTAINER, &entry.id)
                .and_then(|r|r.i64("SortId")).unwrap_or(0)})).collect();
        json!({"voucherId":id,"pickNum":1,"pool":pool})
    };
    for row in info.get_mut("pool")?.as_array_mut()? {
        if let Some(row) = row.as_object_mut() {
            row.remove("weight");
        }
    }
    Some(info)
}

fn expand_reward(
    package: &Package,
    item: &VoucherItem,
    depth: usize,
    out: &mut Vec<VoucherItem>,
) -> RuleResult {
    RuleError::reject_if(
        depth > 8 || out.len() >= MAX_VOUCHER_BATCH as usize,
        "凭证奖励配置过大或非法",
    )?;
    let (container, content_field) = match item.ty.as_str() {
        "UNI_COLLECTION" => ("UniCollectionInfo", "UniqueItem"),
        "ITEM_PACK" => ("ItemPackInfos", "Content"),
        _ => {
            out.push(item.clone());
            return Ok(());
        }
    };
    let pack = package
        .record(ITEM_TABLE, container, &item.id)
        .or_bad_request("凭证奖励包配置缺失")?;
    RuleError::reject_if(
        item.ty == "ITEM_PACK" && pack.str("PackId") != Some(item.id.as_str()),
        "凭证奖励包标识不匹配",
    )?;
    let list = pack
        .list(content_field)
        .or_bad_request("凭证奖励包内容配置缺失")?;
    RuleError::reject_if(
        list.is_empty() || list.len() > MAX_VOUCHER_BATCH as usize,
        "凭证奖励包内容为空或过大",
    )?;
    for index in 0..list.len() {
        let row = list.table(index).or_bad_request("收藏包内容非法")?;
        let id = row.str("Id").or_bad_request("收藏包物品不存在")?;
        let count = row
            .i64("Count")
            .unwrap_or(1)
            .checked_mul(item.count)
            .filter(|count| *count > 0)
            .or_bad_request("收藏包数量溢出或非法")?;
        let ty = real_type(package, id).or_bad_request("收藏包物品不存在")?;
        let declared_type = row
            .i64("Type")
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
        RuleError::reject_if(
            declared_type != Some(ty.as_str()),
            "凭证奖励包内容类型不匹配",
        )?;
        expand_reward(
            package,
            &VoucherItem {
                id: id.to_string(),
                count,
                ty,
            },
            depth + 1,
            out,
        )?;
    }
    Ok(())
}

/// 凭证已按候选池核对类型与数量。干员分批发放，避免超过单条奖励上限。
fn grant_voucher_rewards<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    picks: impl IntoIterator<Item = &'a VoucherItem>,
) -> RuleResult<GrantOutcome> {
    let mut rewards = Vec::new();
    let mut char_count = 0i64;
    let mut totals: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut expanded = Vec::new();
    for item in picks {
        expand_reward(package, item, 0, &mut expanded)?;
    }
    for item in expanded {
        let total = totals.entry((item.id, item.ty)).or_default();
        *total = total
            .checked_add(item.count)
            .or_bad_request("凭证奖励数量溢出")?;
    }
    for ((id, ty), count) in totals {
        let current = if let Some(field) = status_field(&ty) {
            Some(state.get_i64_or_zero(&["status", field]))
        } else if is_consumable_type(&ty) {
            Some(dtnext_rules_core::item::consumable::permanent_count(
                state, &id,
            ))
        } else if ty == "FURN" {
            Some(state.get_i64_or_zero(&["building", "furniture", &id, "count"]))
        } else if !matches!(
            ty.as_str(),
            "CHAR" | "CHAR_SKIN" | "PLAYER_AVATAR" | "HOME_BACKGROUND" | "AP_GAMEPLAY"
        ) {
            Some(state.inventory_count(&id))
        } else {
            None
        };
        RuleError::reject_if(
            current.is_some_and(|current| current.checked_add(count).is_none()),
            "凭证奖励库存溢出",
        )?;
        if ty == "CHAR" {
            char_count = char_count
                .checked_add(count)
                .or_bad_request("干员数量溢出")?;
            RuleError::reject_if(char_count > MAX_VOUCHER_BATCH, "单次凭证请求过大")?;
            let mut remain = count;
            while remain > 0 {
                let batch = remain.min(MAX_CHAR_GRANTS_PER_BUNDLE);
                rewards.push(RewardBundle::new(&id, batch, &ty));
                remain -= batch;
            }
        } else {
            rewards.push(RewardBundle::new(id, count, ty));
        }
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    RuleError::internal_if(granted.items.is_empty(), "凭证没有发出有效奖励")?;
    Ok(granted)
}

pub fn voucher_gacha_with_items(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    char_id: &str,
) -> RuleResult<Option<GrantOutcome>> {
    if item_type_name(package, item_id).as_deref() != Some("VOUCHER_PICK") {
        return Ok(None);
    }
    let info = some_or!(
        pick_info(package, table, item_id, "VOUCHER_PICK"),
        return Ok(None)
    );
    if info.pick_num != 1 || !redeemable_at(&info, now)? {
        return Ok(None);
    }
    let pick = some_or!(
        info.items
            .iter()
            .find(|item| item.id == char_id && item.ty == "CHAR"),
        return Ok(None)
    );
    redeem_voucher(state, item_id, inst_id, now, 1, |next| {
        let duplicate = next.contains(&["dexNav", "character", &pick.id]);
        if duplicate {
            // CharVoucherItems.Id/DisplayType and the original choice sentence
            // do not state whether a duplicate upgrades potential or gives a token.
            return Err(RuleError::internal(format!(
                "原包缺少自选凭证重复获得干员的结算规则：{item_id}"
            )));
        }
        grant_voucher_rewards(next, package, now, std::iter::once(pick))
    })
}

struct WeightedPool {
    items: Vec<(VoucherItem, u64)>,
    total: u64,
}

fn observed_material_pool(pkg: &Package, id: &str) -> Option<WeightedPool> {
    if item_type_name(pkg, id).as_deref() != Some("VOUCHER_MGACHA") {
        return None;
    }
    let rows = crate::battle::drop_patterns::mode_pool(pkg, "voucher.singleMaterial", id)?;
    let mut items = Vec::with_capacity(rows.len());
    let mut total = 0u64;
    let mut ids = std::collections::BTreeSet::new();
    for (weight, item, qty) in rows {
        let item = item.as_ref()?;
        let ty = real_type(pkg, item)?;
        if *qty != 1 || ty != "MATERIAL" || !ids.insert(item.as_str()) {
            return None;
        }
        total = total.checked_add(*weight)?;
        items.push((
            VoucherItem {
                id: item.clone(),
                ty,
                count: *qty,
            },
            total,
        ));
    }
    (!items.is_empty()).then_some(WeightedPool { items, total })
}

fn redemption_pool(
    package: &Package,
    table: Option<&VoucherTable>,
    id: &str,
    kind: GachaKind,
    now: i64,
) -> RuleResult<Option<WeightedPool>> {
    const MISSING_RULES: &str = "当前发行缺少此凭证已核实的完整抽取规则，暂不能使用。未扣除凭证。";
    let observed = || {
        (kind == GachaKind::Material)
            .then(|| observed_material_pool(package, id))
            .flatten()
    };
    let Some(info) = random_info(package, table, id, kind) else {
        if let Some(pool) = observed() {
            // An empirical observation window is not an item expiry. Existing instance expiry and stock
            // are always checked in redeem_voucher. Never ignore an explicit item/voucher restriction.
            let limits = package
                .keys(ITEM_TABLE, "ItemTimeLimit")
                .or_bad_request(MISSING_RULES)?;
            if limits.iter().any(|k| k == id) {
                return Err(RuleError::bad_request(MISSING_RULES));
            }
            if let Some(row) = table.and_then(|t| t.raw.get(id)) {
                let limit = row
                    .get("validTimeInfo")
                    .and_then(explicit_window)
                    .or_bad_request(MISSING_RULES)?;
                if !in_time(limit.0, limit.1, now) {
                    return Ok(None);
                }
                if row.get("materialGacha").is_some() {
                    return Err(RuleError::bad_request(MISSING_RULES));
                }
            }
            return Ok(Some(pool));
        }
        return if item_type_name(package, id).as_deref() == Some(kind.item_type()) {
            Err(RuleError::bad_request(MISSING_RULES))
        } else {
            Ok(None)
        };
    };
    let (start, end) = info
        .field_i64("startTime")
        .zip(info.field_i64("endTime"))
        .or_bad_request(MISSING_RULES)?;
    if !in_time(start, end, now) {
        return Ok(None);
    }
    if let Some(pool) = weighted_pool(package, info, kind) {
        return Ok(Some(pool));
    }
    let pool = observed().or_bad_request(MISSING_RULES)?;
    let offered = info.field_array("pool").or_bad_request(MISSING_RULES)?;
    if info.field_i64("pickNum") != Some(1)
        || offered.len() != pool.items.len()
        || !pool.items.iter().all(|(candidate, _)| {
            offered.iter().any(|row| {
                row.field_str("itemId") == Some(candidate.id.as_str())
                    && row.field_i64("itemNum") == Some(candidate.count)
                    && row.field_str("itemType") == Some(candidate.ty.as_str())
            })
        })
    {
        return Err(RuleError::bad_request(MISSING_RULES));
    }
    Ok(Some(pool))
}

/// 只从可兑换配置读正权重。发布内的独立预览数据不会参与兑换。
fn weighted_pool(package: &Package, info: &Value, kind: GachaKind) -> Option<WeightedPool> {
    let char_pool = kind == GachaKind::Character;
    if info.get("pickNum")?.as_i64()? != 1 {
        return None;
    }
    if char_pool {
        if info.get("hasSecurity")?.as_bool()? {
            return None;
        }
        if !matches!(
            info.get("voucherType")?.as_str()?,
            "PickUpVoucherWith6" | "PickUpVoucherWith56" | "AdvancedVoucher"
        ) {
            return None;
        }
    }
    let list = info.get("pool")?.as_array()?;
    if list.len() > MAX_VOUCHER_BATCH as usize {
        return None;
    }
    let mut items = Vec::new();
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for row in list {
        let id = row
            .get(if char_pool { "charId" } else { "itemId" })?
            .as_str()?;
        if !seen.insert(id) {
            return None;
        }
        let count = if char_pool {
            1
        } else {
            row.get("itemNum")?.as_i64()?
        };
        let ty = real_type(package, id)?;
        if count <= 0 || (char_pool && ty != "CHAR") {
            return None;
        }
        if !char_pool && row.get("itemType")?.as_str()? != ty {
            return None;
        }
        let weight = row.get("weight")?.as_u64()?;
        if weight == 0 {
            return None;
        }
        total = total.checked_add(weight)?;
        if total > i64::MAX as u64 {
            return None;
        }
        items.push((
            VoucherItem {
                id: id.to_string(),
                count,
                ty,
            },
            total,
        ));
    }
    Some(WeightedPool { items, total })
}

impl WeightedPool {
    fn draw(&self, seed: &mut u64) -> &VoucherItem {
        let value = crate::random::next_u64(seed) % self.total;
        let index = self.items.partition_point(|(_, end)| *end <= value);
        &self.items[index].0
    }
}

pub fn use_material_voucher(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    count: i64,
    mut seed: u64,
) -> RuleResult<Option<GrantOutcome>> {
    let pool = some_or!(
        redemption_pool(package, table, id, GachaKind::Material, now)?,
        return Ok(None)
    );
    redeem_voucher(state, id, inst, now, count, |next| {
        let picks = (0..count).map(|_| pool.draw(&mut seed));
        grant_voucher_rewards(next, package, now, picks)
    })
}

pub fn use_char_voucher(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    mut seed: u64,
) -> RuleResult<Option<Vec<CharGetOutcome>>> {
    if let Some(catalog) = special_recruit::catalog(package).vouchers.get(id) {
        return redeem_voucher(state, id, inst, now, 1, |next| {
            let mut rows = Vec::with_capacity(10);
            for ch in catalog.draw(&mut seed) {
                rows.push(grant_char(next, package, now, ch, "NORMAL")?);
            }
            Ok(rows)
        });
    }
    let pool = some_or!(
        redemption_pool(package, table, id, GachaKind::Character, now)?,
        return Ok(None)
    );
    redeem_voucher(state, id, inst, now, 1, |next| {
        Ok(vec![grant_char(
            next,
            package,
            now,
            &pool.draw(&mut seed).id,
            "NORMAL",
        )?])
    })
}

fn parse_choices(choices: &Value) -> Option<BTreeMap<String, i64>> {
    let list = choices.as_array()?;
    if list.is_empty() || list.len() > MAX_VOUCHER_BATCH as usize {
        return None;
    }
    let mut out = BTreeMap::new();
    for raw in list {
        let id = raw.get("id")?.as_str()?;
        let count = raw.get("count")?.as_i64()?;
        if id.is_empty() || count <= 0 {
            return None;
        }
        let total: &mut i64 = out.entry(id.to_string()).or_default();
        *total = total.checked_add(count)?;
    }
    Some(out)
}

/// choices.count 是实发量；按每次产出的池条目 count 折算选择次数，重复 id 聚合校验。
pub fn use_option_voucher_with_items(
    state: &mut PlayerState,
    package: &Package,
    table: Option<&VoucherTable>,
    now: i64,
    id: &str,
    inst: Option<&str>,
    voucher_count: Option<i64>,
    choices: &Value,
) -> RuleResult<Option<GrantOutcome>> {
    let consume = voucher_count.unwrap_or(1);
    if !(1..=MAX_VOUCHER_BATCH).contains(&consume) {
        return Ok(None);
    }
    let choices = some_or!(parse_choices(choices), return Ok(None));
    let ty = some_or!(item_type_name(package, id), return Ok(None));
    if !matches!(
        ty.as_str(),
        "OPTIONAL_VOUCHER_PICK" | "MATERIAL_ISSUE_VOUCHER"
    ) {
        return Ok(None);
    }
    let info = some_or!(pick_info(package, table, id, &ty), return Ok(None));
    if !redeemable_at(&info, now)? {
        return Ok(None);
    }
    let Some(required) = info
        .pick_num
        .checked_mul(consume)
        .filter(|value| *value <= MAX_VOUCHER_BATCH)
    else {
        return Ok(None);
    };
    let mut actual = 0i64;
    let mut rewards = Vec::new();
    for (choice, count) in choices {
        let pool = some_or!(
            info.items.iter().find(|item| item.id == choice),
            return Ok(None)
        );
        if count % pool.count != 0 {
            return Ok(None);
        }
        let picks = count / pool.count;
        let total = some_or!(actual.checked_add(picks), return Ok(None));
        actual = total;
        // 客户端以当前选择次数直接比较 limitPick；不臆造随 voucherCount 倍增。
        if let Some(limit) = info
            .extra
            .get(&choice)
            .and_then(|entry| entry.get("limitPick"))
            .and_then(Value::as_i64)
            .filter(|limit| *limit >= 0)
        {
            if picks > limit {
                return Ok(None);
            }
        }
        rewards.push(VoucherItem {
            id: choice,
            count,
            ty: pool.ty.clone(),
        });
    }
    if actual != required {
        return Ok(None);
    }
    redeem_voucher(state, id, inst, now, consume, |next| {
        grant_voucher_rewards(next, package, now, &rewards)
    })
}

pub fn use_full_potential(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    item_id: &str,
    char_inst_id: Option<i64>,
) -> RuleResult<bool> {
    let inst = some_or!(
        full_potential_target(state, Some(package), item_id, char_inst_id),
        return Ok(false)
    );
    let key = inst.to_string();
    let Some(char_id) = state
        .get(&["troop", "chars", &key])
        .and_then(|row| row.field_str("charId").map(str::to_string))
    else {
        return Ok(false);
    };
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id) else {
        return Ok(false);
    };
    let max =
        crate::char_ops::max_potential_rank(&record).or_internal("内容包缺少该干员的潜能配置")?;
    let out = crate::char_ops::boost_potential(state, Some(package), now, inst, item_id, max)?;
    Ok(out.changed)
}

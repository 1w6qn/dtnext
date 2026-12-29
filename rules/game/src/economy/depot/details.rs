use super::pool::observed_material_pool;
use super::*;

fn material_pool(package: &Package, voucher_id: &str) -> Option<Vec<RewardBundle>> {
    let pools = package.cached_projection(|| material_vouchers::MaterialVoucherPools::compile(package));
    Some(pools.as_ref().as_ref()?.items(voucher_id).to_vec())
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
fn named_char_choices(package: &Package, description: &str) -> Option<Option<Vec<RewardBundle>>> {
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
            for (id, record) in package.records(CHARACTER_TABLE, CHARS_CONTAINER) {
                if !record.is_obtainable_operator(id) {
                    continue;
                }
                let Some(name) = record.nonempty_str("Name") else {
                    continue;
                };
                map.entry(name.to_owned())
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(id.to_owned()));
            }
            OperatorsByName(map)
        });
        names
            .into_iter()
            .map(|name| {
                Some(RewardBundle::new(by_name.0.get(name)?.clone()?, 1, "CHAR"))
            })
            .collect()
    };
    Some(choices())
}

pub(crate) fn supply_choice_unit(id: &str, ty: &str) -> Option<i64> {
    match (ty, id) {
        ("OPTIONAL_VOUCHER_PICK", "voucher_chip" | "voucher_chipPack" | "voucher_chipPackage") => Some(1),
        ("OPTIONAL_VOUCHER_PICK", "voucher_5chipPackage") => Some(5),
        (
            "MATERIAL_ISSUE_VOUCHER",
            "premium_material_issue_voucher"
            | "advanced_material_issue_voucher"
            | "precious_material_voucher_perm"
            | "premium_material_voucher_perm"
            | "advanced_material_voucher_perm",
        ) => Some(1),
        _ => None,
    }
}

pub(super) fn pick_info(
    package: &Package,
    table: Option<&VoucherTable>,
    id: &str,
    ty: &str,
) -> Option<VoucherInfo> {
    // Only explicitly bound inputs may supplement a missing window. A choice
    // list or an instance already in inventory does not prove a redemption period.
    let supplied = package.release.as_ref().and(table).and_then(|t| t.get(id));
    let item = package.item(id)?;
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
        let usage = item.str("Usage")?;
        let unit = usage.ends_with("一块。")
            || usage.contains("凭此券可领取一份")
            || usage.contains("凭此券可限时领取一份");
        let mut items = material_pool(package, id)?;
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
            description: linked.map(|info| info.description.clone()).unwrap_or_default(),
            extra: linked
                .map(|info| info.extra.clone())
                .unwrap_or_else(|| json!({})),
            items,
            // 回望泰拉、夏日赠券和自选物资没有独立的全服截止日，实例期限仍由扣券时校验。
            valid_time: linked.and_then(|info| info.valid_time).or_else(|| {
                (supply_choice_unit(id, ty).is_some()
                    || matches!(id, "voucher_recruitR6_pick7201" | "voucher_recruitR6_pick7601"))
                .then_some((-1, -1))
            }),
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
        if reward_type_name(package, &item.id)?.as_str() != item.item_type {
            return None;
        }
    }
    Some(info)
}

pub fn detail_json(info: &VoucherInfo) -> Value {
    let mut preview = json!({
        "voucherType": info.voucher_type, "pickNum": info.pick_num,
        "voucherBgDec": info.bg_desc, "extraDataDic": info.extra,
        "itemList": info.items,
        "voucherDescDetail": info.description,
    });
    if let Some((start, end)) = info.valid_time {
        preview["validTimeInfo"] = json!({"startTs":start,"endTs":end});
    }
    preview
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GachaKind {
    Character,
    Material,
}

impl GachaKind {
    pub(super) fn item_type(self) -> &'static str {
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

pub(super) fn random_info<'a>(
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
        let pool = rolls.items.iter().map(|(entry, _)| {
            let sort = package.item(&entry.id)?.i64("SortId")?;
            Some(json!({"itemId":entry.id,"itemType":entry.item_type,"itemNum":entry.count,
                "groupId":"1","sortId":sort}))
        }).collect::<Option<Vec<_>>>()?;
        json!({"voucherId":id,"pickNum":1,"pool":pool})
    };
    for row in info.get_mut("pool")?.as_array_mut()? {
        if let Some(row) = row.as_object_mut() {
            row.remove("weight");
        }
    }
    Some(info)
}

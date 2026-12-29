use super::pool::{WeightedPool, observed_material_pool};
use super::*;

// PRTS 各补给箱「货物列表」按道具 ID 归并。第七、八代的组内顺序以及
// act53side、7d5 的 21 项候选沿用 getMaterialVoucherDetail 实测。
const BLUE: [&str; 21] = [
    "30013", "30023", "30033", "30043", "30053", "30063", "30073", "30083", "30093",
    "30103", "31013", "31023", "31033", "31043", "31053", "31063", "31073", "31083",
    "31093", "31103", "31113",
];
const GREEN: [&str; 6] = ["30062", "30052", "30042", "30032", "30022", "30012"];
const WHITE: [&str; 6] = ["30061", "30051", "30041", "30031", "30021", "30011"];

pub(super) fn envelope(id: &str) -> bool {
    matches!(id, "randomDiamondShd_1" | "randomDiamondShd_2")
}

pub(super) fn native(pkg: &Package, id: &str) -> bool {
    pkg.release.is_some()
        && pkg.custom_content_summary().is_none()
        && item_type_name(pkg, id).as_deref() == Some("VOUCHER_MGACHA")
}

struct Contents {
    items: Vec<RewardBundle>,
    // 仅影响估算。无关券的物品、数量与有效期均不继承。
    sample: Option<&'static str>,
}

fn contents(pkg: &Package, id: &str) -> Option<Contents> {
    if !native(pkg, id) {
        return None;
    }
    let mut items = Vec::new();
    let mut sample = None;
    match id {
        "randomMaterial_message1" | "randomMaterial_message2" | "randomMaterial_message3"
        | "randomMaterial_message4" | "randomMaterial_message5" => {
            items.push(RewardBundle::new("4001", 30_000, "GOLD"));
        }
        "randomDiamondShd_1" | "randomDiamondShd_2" => {
            items.extend([200, 300, 500, 800].map(|n| RewardBundle::new("4003", n, "DIAMOND_SHD")));
        }
        _ => {
            let (blue, green, white) = match id {
                "randomMaterial_1" | "randomMaterial_2" => (12, true, true),
                "randomMaterial_3" => (12, true, false),
                "randomMaterial_4" => (13, true, false),
                "randomMaterial_5" | "randomMaterial_6" => (15, true, false),
                "randomMaterial_7" | "randomMaterial_8" => (16, true, false),
                "randomMaterial_9" | "randomMaterial_10" => (18, true, false),
                "randomMaterial_11" | "randomMaterial_12" => (19, true, false),
                "randomMaterial_13" => (21, true, false),
                "randomMaterialRune_0" | "randomMaterialRune_1" | "randomMaterialRune_2"
                | "randomMaterialRune_3" | "randomMaterialRune_4" | "randomMaterialRune_5" => (12, false, false),
                "randomMaterialRune_6" => (13, false, false),
                "randomMaterialRune_7" | "randomMaterialRune_8" | "randomMaterialRune_9"
                | "randomMaterialRune_10" => (15, false, false),
                "randomMaterialRune_11" | "randomMaterialRune_12"
                | "randomMaterial_rhine2" | "randomMaterial_siesta2" => (16, false, false),
                "randomMaterial_leith2" | "randomMaterial_5d5" | "randomMaterial_act38side" => (18, false, false),
                "randomMaterial_act42side" | "randomMaterial_6d5" | "randomMaterial_act46side"
                | "randomMaterial_amiya" => (19, false, false),
                // PRTS「时间啊，向前！」组版目标给一个 T3 蓝材；当期共 21 种。
                "randomMaterial_act53side" | "randomMaterial_act55side" | "randomMaterial_7d5" => (21, false, false),
                _ => return None,
            };
            sample = match blue {
                18 => Some("randomMaterial_9"),
                19 | 21 => Some("randomMaterial_12"),
                _ => None,
            };
            items.extend(BLUE[..blue].iter().map(|&item| RewardBundle::new(item, 1, "MATERIAL")));
            if green || blue < 18 {
                items.reverse();
            }
            if green {
                items.extend(GREEN.map(|item| RewardBundle::new(item, 1, "MATERIAL")));
            }
            if white {
                items.extend(WHITE.map(|item| RewardBundle::new(item, 1, "MATERIAL")));
            }
        }
    }
    for item in &items {
        if item_type_name(pkg, &item.id)? != item.item_type {
            return None;
        }
    }
    Some(Contents { items, sample })
}

pub(super) fn preview(pkg: &Package, id: &str) -> Option<Value> {
    let contents = contents(pkg, id)?;
    let mut order = [0; 3];
    let mut pool = Vec::with_capacity(contents.items.len());
    for item in contents.items {
        let group = if GREEN.contains(&item.id.as_str()) {
            1
        } else if WHITE.contains(&item.id.as_str()) {
            2
        } else {
            0
        };
        order[group] += 1;
        pool.push(json!({
            "itemId": item.id, "itemType": item.item_type, "itemNum": item.count,
            "groupId": (group + 1).to_string(), "sortId": order[group],
        }));
    }
    let pic = pkg.item(id)?.nonempty_str("IconId")?;
    Some(json!({"voucherId": id, "pickNum": 1, "picId": pic, "pool": pool}))
}

pub(super) fn fallback_pool(pkg: &Package, id: &str) -> Option<WeightedPool> {
    let contents = contents(pkg, id)?;
    if contents.items.len() > 1 && !dtnext_rules_drops::allow_estimates(pkg) {
        return None;
    }
    let samples = contents.sample.and_then(|source| observed_material_pool(pkg, source));
    let weights = samples.as_ref().and_then(|sample| tier_weights(&contents.items, sample));
    let weights = weights.unwrap_or_else(|| vec![1; contents.items.len()]);
    WeightedPool::new(contents.items.into_iter().zip(weights))
}

fn tier_weights(items: &[RewardBundle], sample: &WeightedPool) -> Option<Vec<u64>> {
    let blue = |item: &RewardBundle| BLUE.contains(&item.id.as_str());
    let mut known = 0u64;
    let mut total = 0u64;
    let mut mass = 0u64;
    for item in items.iter().filter(|item| blue(item)) {
        total += 1;
        if let Some(weight) = sample.weight(item) {
            known += 1;
            mass = mass.checked_add(weight)?;
        }
    }
    if known == 0 {
        return None;
    }
    // 新蓝材取同品阶均值。按扩池前后种数缩放，保留绿、蓝两档的实测总占比。
    items.iter().map(|item| {
        match (blue(item), sample.weight(item)) {
            (true, Some(weight)) => weight.checked_mul(known),
            (true, None) => Some(mass),
            (false, weight) => weight?.checked_mul(total),
        }
    }).collect()
}

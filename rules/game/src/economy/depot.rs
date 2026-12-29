mod details;
mod material_gacha;
mod material_vouchers;
mod pool;
mod redemption;
pub(crate) mod special_recruit;

pub use details::{char_info_json, detail_json, material_info_json_with_table, voucher_info};
pub(crate) use details::supply_choice_unit;
pub use redemption::{
    use_char_voucher, use_material_voucher, use_option_voucher_with_items,
    voucher_gacha_with_items,
};

// 自选白名单只证明可选范围，不能据此推断随机池等权。

use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::item::{
    consumable, full_potential_target, is_consumable_type, item_type_name, reward_type_name,
};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::GrantOutcome;
use std::collections::{BTreeMap, HashMap};

use crate::char_grant::{grant_char, CharGetOutcome};
use crate::grant::{grant_rewards_with_chars, MAX_CHAR_GRANTS_PER_BUNDLE};

pub use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

#[derive(Debug, Clone)]
pub struct VoucherInfo {
    pub voucher_type: String,
    pub pick_num: i64,
    pub bg_desc: Option<String>,
    pub description: String,
    pub extra: Value,
    pub items: Vec<RewardBundle>,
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
        out.map.retain(|_, voucher| {
            voucher.voucher_type == "CHAR_VOUCHER"
                && voucher.pick_num == 1
                && !voucher.items.is_empty()
                && voucher.items.iter().all(|item| item.item_type == "CHAR")
                && voucher.valid_time.is_none_or(|(start, end)| {
                    (start, end) == (-1, -1) || start > 0 && end > start
                })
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
                        Some(RewardBundle::new(r["id"].as_str()?, r["count"].as_i64().filter(|&n| n > 0)?, r["type"].as_str()?))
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
                    description: obj.field_str("voucherDescDetail").unwrap_or_default().to_owned(),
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
            && info.items.iter().all(|item| item.item_type == "CHAR")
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
    crate::random::batch_seed(uid, seq, now, item_id, count) ^ 0x9E37_79B9_7F4A_7C15
}

/// 单次请求的资源上限，不推断游戏经济规则；库存检查发生在分配抽样数组之前。
const MAX_VOUCHER_BATCH: i64 = MAX_CHAR_GRANTS_PER_BUNDLE;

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

pub(super) fn in_time(start: i64, end: i64, now: i64) -> bool {
    (start <= 0 || now >= start) && (end <= 0 || now < end)
}

fn redeem_voucher<T>(
    state: &mut PlayerState,
    id: &str,
    inst: Option<&str>,
    now: i64,
    count: i64,
    grant: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<Option<T>> {
    if !(1..=MAX_VOUCHER_BATCH).contains(&count) {
        return Ok(None);
    }
    let Some(payment) = consumable::selected_payment(state, now, id, inst, count)? else {
        return Ok(None);
    };
    state.try_update(|next| {
        payment.apply(next)?;
        grant(next).map(Some)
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
    let Some(record) = package.character(&char_id) else {
        return Ok(false);
    };
    let max =
        crate::char_ops::max_potential_rank(&record).or_internal("内容包缺少该干员的潜能配置")?;
    let out = crate::char_ops::boost_potential(state, Some(package), now, inst, item_id, max)?;
    Ok(out.changed)
}

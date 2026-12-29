use super::details::{GachaKind, pick_info};
use super::pool::redemption_pool;
use super::*;

fn expand_reward(
    package: &Package,
    item: &RewardBundle,
    depth: usize,
    out: &mut Vec<RewardBundle>,
) -> RuleResult {
    RuleError::reject_if(
        depth > 8 || out.len() >= MAX_VOUCHER_BATCH as usize,
        "凭证奖励配置过大或非法",
    )?;
    if !item.opens_on_grant(Some(package))? {
        out.push(item.clone());
        return Ok(());
    }
    let contents = item.unpack(package).map_err(|_| RuleError::bad_request("凭证奖励包配置无效"))?;
    RuleError::reject_if(contents.len() > MAX_VOUCHER_BATCH as usize, "凭证奖励包内容过大")?;
    for nested in contents {
        let ty = reward_type_name(package, &nested.id).or_bad_request("收藏包物品不存在")?;
        RuleError::reject_if(nested.item_type != ty, "凭证奖励包内容类型不匹配")?;
        expand_reward(package, &nested, depth + 1, out)?;
    }
    Ok(())
}

/// 凭证已按候选池核对类型与数量。干员分批发放，避免超过单条奖励上限。
fn grant_voucher_rewards<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    picks: impl IntoIterator<Item = &'a RewardBundle>,
) -> RuleResult<GrantOutcome> {
    let mut rewards = Vec::new();
    let mut char_count = 0i64;
    let mut expanded = Vec::new();
    for item in picks {
        expand_reward(package, item, 0, &mut expanded)?;
    }
    let totals = crate::grant::checked_totals(state, &expanded).or_bad_request("凭证奖励数量或库存溢出")?;
    for ((id, ty), count) in totals {
        if is_consumable_type(ty) {
            consumable::permanent_count(state, id)?
                .checked_add(count).or_bad_request("凭证奖励库存溢出")?;
        }
        if ty == "CHAR" {
            char_count = char_count
                .checked_add(count)
                .or_bad_request("干员数量溢出")?;
            RuleError::reject_if(char_count > MAX_VOUCHER_BATCH, "单次凭证请求过大")?;
        }
        rewards.push(RewardBundle::new(id, count, ty));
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
            .find(|item| item.id == char_id && item.item_type == "CHAR"),
        return Ok(None)
    );
    redeem_voucher(state, item_id, inst_id, now, 1, |next| {
        grant_voucher_rewards(next, package, now, std::iter::once(pick))
    })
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
    // PRTS「罗德岛迎春红包」「庆典礼盒」各自首次固定 800，批量使用只保底第一份。
    let opened = ["dnExt", "depot", "openedEnvelopes", id];
    let first = material_gacha::envelope(id)
        && material_gacha::native(package, id)
        && table.is_none_or(|table| !table.raw.contains_key(id))
        && package.contains_key(ITEM_TABLE, "ItemTimeLimit", id) == Some(false)
        && item_type_name(package, "4003").as_deref() == Some("DIAMOND_SHD")
        && state.get_i64_or_zero(&opened) == 0;
    let pool = if first && count == 1 {
        None
    } else {
        Some(some_or!(
            redemption_pool(package, table, id, GachaKind::Material, now)?,
            return Ok(None)
        ))
    };
    redeem_voucher(state, id, inst, now, count, |next| {
        let guaranteed = first.then(|| RewardBundle::new("4003", 800, "DIAMOND_SHD"));
        let mut picks = Vec::with_capacity(count as usize);
        if let Some(item) = &guaranteed {
            picks.push(item);
            next.set_i64(&opened, 1)?;
        }
        if let Some(pool) = &pool {
            picks.extend((picks.len()..count as usize).map(|_| pool.draw(&mut seed)));
        }
        grant_voucher_rewards(next, package, now, picks.into_iter())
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
        rewards.push(RewardBundle::new(choice, count, pool.item_type.clone()));
    }
    if actual != required {
        return Ok(None);
    }
    redeem_voucher(state, id, inst, now, consume, |next| {
        grant_voucher_rewards(next, package, now, &rewards)
    })
}

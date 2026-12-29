use super::*;

struct LevelDrop {
    item_id: String,
    count: i64,
}

fn level_drops(package: Option<&Package>, level_id: &str) -> RuleResult<Vec<LevelDrop>> {
    let package = some_or!(package, return Ok(Vec::new()));
    let level = some_or!(package.record(TOWER_TABLE, LEVELS, level_id), return Ok(Vec::new()));
    let drop_info = some_or!(level.table("DropInfo"), return Ok(Vec::new()));
    let list = some_or!(drop_info.list("DisplayDropInfo"), return Ok(Vec::new()));
    let mut out = Vec::new();
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("保全掉落条目无效")?;
        let value = entry.table("Value").or_internal("保全掉落内容缺失")?;
        let item_id = value.nonempty_str("ItemId").or_internal("保全掉落物品编号无效")?.to_owned();
        let count = value.require_i64("MinCount")?;
        RuleError::internal_if(count<0 || Some(count)!=value.i64("MaxCount"),
            "保全奖励只列数量区间，不能由上下限推断分布")?;
        out.push(LevelDrop { item_id, count });
    }
    Ok(out)
}

/// 任务酬劳统计保存在 dnExt，旧的客户端分区值只用于一次性迁入。
pub(super) fn current_tally(state: &mut PlayerState, root: &Value) -> (i64, i64) {
    if let Some(tally) = state.object_row(&["dnExt", "tower", CURRENT_REWARD]) {
        return (tally.get_i64_or_zero("low").max(0), tally.get_i64_or_zero("high").max(0));
    }
    let tally = &root["current"]["reward"];
    (at_i64(tally, "low").max(0), at_i64(tally, "high").max(0))
}

struct RewardQuota<'a> {
    id: &'a str,
    used: i64,
    room: i64,
    pending: i64,
}

struct PeriodTally<'a> {
    low: RewardQuota<'a>,
    high: RewardQuota<'a>,
}

impl<'a> PeriodTally<'a> {
    pub(super) fn new(detail: DetailConst<'a>, root: &Value, (low, high): (i64, i64)) -> RuleResult<Self> {
        let items = &root["season"]["period"]["items"];
        let quota = |id: &'a str, limit: i64, pending| {
            let used = at_i64(items, id).max(0);
            RewardQuota {
                id,
                used,
                room: limit.saturating_sub(used).max(0),
                pending,
            }
        };
        let configured = |id_key, limit_key, pending| -> RuleResult<RewardQuota<'a>> {
            let id = detail.text(id_key)?;
            let limit = detail.number(limit_key).filter(|&n| n >= 0)
                .ok_or_else(|| RuleError::internal(format!("保全派驻 DetailConst.{limit_key} 缺失或无效")))?;
            RuleError::internal_if(id.is_empty(), "保全派驻酬劳物品配置为空")?;
            Ok(quota(id, limit, pending))
        };
        let low = configured("LowerItemId", "LowerItemLimit", low)?;
        let high = configured("HigherItemId", "HigherItemLimit", high)?;
        RuleError::internal_if(low.id == high.id, "保全派驻两档酬劳物品相同")?;
        Ok(Self { low, high })
    }

    fn add_drop(&mut self, entry: LevelDrop) -> Option<TallyDrop> {
        let quota = if entry.item_id == self.low.id {
            &mut self.low
        } else if entry.item_id == self.high.id {
            &mut self.high
        } else {
            return None;
        };
        let before = quota.pending;
        quota.pending = before.saturating_add(entry.count).min(quota.room);
        Some(TallyDrop {
            item_id: entry.item_id,
            before,
            after: quota.pending,
            max: quota.pending >= quota.room,
        })
    }

    fn deposit(self, root: &mut Value) -> Vec<RewardBundle> {
        let items = &mut root["season"]["period"]["items"];
        let mut granted = Vec::new();
        for quota in [self.low, self.high] {
            let count = quota.pending.min(quota.room);
            items[quota.id] = json!(quota.used + count);
            if count > 0 {
                granted.push(RewardBundle::new(quota.id, count, "MATERIAL"));
            }
        }
        granted
    }
}

pub(super) fn accumulate_level_drops(
    state: &mut PlayerState,
    root: &Value,
    package: Option<&Package>,
    level_id: &str,
    before: (i64, i64),
) -> RuleResult<(Vec<TallyDrop>, SweepReward)> {
    let detail = detail_const(package);
    let mut tally = PeriodTally::new(detail, root, before)?;
    let out = level_drops(package, level_id)?
        .into_iter()
        .filter_map(|entry| tally.add_drop(entry))
        .collect();
    ext_set(
        state,
        &["tower", CURRENT_REWARD],
        json!({ "low": tally.low.pending, "high": tally.high.pending }),
    )?;
    let after = (tally.low.pending, tally.high.pending);
    Ok((out, SweepReward::between(before, after)))
}

pub(super) fn settle_tally(
    state: &mut PlayerState,
    package: Option<&Package>,
    root: &mut Value,
    now: i64,
) -> RuleResult<Vec<RewardBundle>> {
    let detail = detail_const(package);
    let (low, high) = current_tally(state, root);
    if low == 0 && high == 0 {
        return Ok(Vec::new());
    }
    let granted = PeriodTally::new(detail, root, (low, high))?.deposit(root);
    rewards::grant_rewards(state, package, now, &granted)?;
    Ok(granted)
}

pub(super) fn sweep_tally(
    package: Option<&Package>,
    detail: DetailConst<'_>,
    root: &mut Value,
    levels: &[String],
) -> RuleResult<Vec<RewardBundle>> {
    let mut tally = PeriodTally::new(detail, root, (0, 0))?;
    for level_id in levels {
        for entry in level_drops(package, level_id)? {
            let _ = tally.add_drop(entry);
        }
    }
    if tally.low.pending == 0 && tally.high.pending == 0 {
        return Ok(Vec::new());
    }
    Ok(tally.deposit(root))
}

use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use crate::RuleError;
use crate::grant::RewardBundle;

pub use dtnext_rules_core::activity::act42side::{ORIGINAL, RERUN, TYPE};
pub(crate) use dtnext_rules_core::activity::act42side::{edition_at, schedule, Schedule};

pub(super) struct Activity {
    pub schedule: Schedule,
    pub entry: String,
    pub daily_coffee: i64,
    pub coffee_limit: i64,
    pub customers: Vec<Customer>,
    pub tasks: BTreeMap<String, Task>,
    pub files: Vec<String>,
    pub daily_rewards: Vec<(usize, RewardBundle)>,
}

pub(super) struct Customer {
    pub gun: String,
    pub tasks: Vec<String>,
}

pub(super) struct Task {
    pub previous: Option<String>,
    pub stage: String,
    pub rewards: Vec<RewardBundle>,
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let schedule = schedule(package, id)
        .filter(|_| [ORIGINAL, RERUN].contains(&id))
        .ok_or_else(|| RuleError::bad_request("未知的制铳师之夜活动"))?;
    crate::activities::shared::tables::detail_entries(package, "TypeAct42SideData")
        .find_map(|(key, row)| (key == id).then_some(row))
        .and_then(|row| read(package, schedule, row))
        .ok_or_else(|| RuleError::internal(format!("制铳师之夜内容配置无效：{id}")))
}

fn read(package: &Package, schedule: Schedule, row: Record<'_>) -> Option<Activity> {
    let constants = row.table("ConstData")?;
    let tasks = tables(row.list("TaskData")?)
        .map(|entry| {
            let entry = entry?;
            let task = entry.table("Value")?;
            Some((
                entry.str("Key")?.to_owned(),
                Task {
                    previous: task
                        .str("PreposedTaskId")
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned),
                    stage: task.str("StageId")?.to_owned(),
                    rewards: tables(task.list("Rewards")?)
                        .map(|reward| read_reward(package, reward?))
                        .collect::<Option<_>>()?,
                },
            ))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    let mut customers = tables(row.list("TrustorData")?)
        .map(|entry| {
            let value = entry?.table("Value")?;
            let list = value.list("TaskList")?;
            let assigned = (0..list.len())
                .map(|i| list.str(i).map(str::to_owned))
                .collect::<Option<Vec<_>>>()?;
            if assigned.is_empty() {
                return None;
            }
            for (i, id) in assigned.iter().enumerate() {
                let expected = i.checked_sub(1).map(|i| assigned[i].as_str());
                if tasks.get(id)?.previous.as_deref() != expected {
                    return None;
                }
            }
            Some((
                value.i64("SortId")?,
                Customer {
                    gun: value.str("GunId")?.to_owned(),
                    tasks: assigned,
                },
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    customers.sort_by_key(|(sort, _)| *sort);
    let mut files = tables(row.list("FileData")?)
        .map(|entry| {
            let entry = entry?;
            Some((
                entry.table("Value")?.i64("SortId")?,
                entry.str("Key")?.to_owned(),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    files.sort_unstable();
    let mut daily_rewards = tables(row.list("DailyRewardList")?)
        .map(|entry| {
            let entry = entry?;
            Some((
                usize::try_from(entry.i64("CompletedCnt").unwrap_or(0)).ok()?,
                read_reward(package, entry.table("Reward")?)?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    daily_rewards.sort_by_key(|(count, _)| *count);
    let daily_coffee = constants.i64("DailyCoffee")?;
    let coffee_limit = constants.i64("CoffeeLimit")?;
    if customers.is_empty()
        || daily_rewards.first()?.0 != 0
        || daily_coffee <= 0
        || coffee_limit < daily_coffee
    {
        return None;
    }
    Some(Activity {
        schedule,
        entry: constants.str("UnlockStageId")?.to_owned(),
        daily_coffee,
        coffee_limit,
        customers: customers
            .into_iter()
            .map(|(_, customer)| customer)
            .collect(),
        tasks,
        files: files.into_iter().map(|(_, id)| id).collect(),
        daily_rewards,
    })
}

fn read_reward(package: &Package, row: Record<'_>) -> Option<RewardBundle> {
    let id = row.str("Id")?.trim();
    let count = row.i64("Count")?;
    let item_type = package.enum_name(ITEM_TYPE_ENUM, row.i64("Type")?)?;
    (!id.is_empty() && count > 0).then(|| RewardBundle::new(id, count, item_type))
}

fn tables(list: List<'_>) -> impl Iterator<Item = Option<Record<'_>>> {
    (0..list.len()).map(move |index| list.table(index))
}

use std::collections::HashMap;
use std::sync::Arc;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

use super::{
    counter_value, param_num, str_list, Derived, MedalDef, MEDAL_CONTAINER, MEDAL_TABLE,
};
use crate::activity::{act9d0, window::ActivityPeriod};
use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

#[derive(Default)]
pub struct Targets {
    policies: HashMap<String, Policy>,
}

struct Edition {
    id: String,
    shop: String,
    target: i64,
    baseline: String,
    counter: String,
}

pub struct Policy {
    editions: Vec<Edition>,
}

impl Edition {
    fn from_row(id: &str, row: Record<'_>, target: i64) -> Option<Self> {
        Some(Self {
            id: id.to_owned(),
            shop: row.nonempty_str("TemplateShopId")?.to_owned(),
            target,
            baseline: format!("ActivityCoinCost|{id}"),
            counter: format!("ActivityCoinCost|{}", row.nonempty_str("TemplateShopId")?),
        })
    }

    fn active(&self, package: &Package, now: i64) -> bool {
        package
            .activity_info(&self.id)
            .is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
    }
}

impl Targets {
    pub fn for_package(package: &Package) -> Arc<Self> {
        package.cached_projection(|| {
            let activity_ids = package
                .keys(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO)
                .unwrap_or_default();
            let policies = package
                .keys(MEDAL_TABLE, MEDAL_CONTAINER)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| {
                    let medal = package.medal(&id)?;
                    if medal.str("Template") != Some("ActivityCoinCost") {
                        return None;
                    }
                    Policy::resolve(package, &activity_ids, medal).map(|policy| (id, policy))
                })
                .collect();
            Self { policies }
        })
    }

    pub fn get(&self, def: &MedalDef) -> Option<&Policy> {
        self.policies.get(&def.id)
    }
}

fn unique_row<'a>(
    package: &'a Package,
    ids: &[String],
    group: &str,
    token: &str,
    is_rerun: bool,
) -> Option<Record<'a>> {
    let mut matching = ids.iter().filter_map(|id| {
        let row = package.activity_info(id)?;
        (row.str("MedalGroupId") == Some(group)
            && (row.bool("IsReplicate") == Some(true)) == is_rerun
            && row.str("Id") == Some(id)
            && act9d0::token(package, id).is_none_or(|authored| authored == token))
        .then_some(row)
    });
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

// 复刻会覆盖原章的数值和获取说明。首开取对应期的存档目标和光荣之路历史记录。
pub(super) fn original_target(activity: &str) -> Option<i64> {
    match activity {
        "act12side" => Some(10_000),
        "act11d0" | "act12d0" | "act13d5" | "act15d0" | "act16d5" | "act18d0" | "act18d3"
        | "act13side" | "act14side" | "act15side" | "act16side" | "act17side" | "act18side"
        | "act19side" | "act20side" | "act21side" | "act22side" | "act23side" | "act25side"
        | "act26side" | "act27side" | "act28side" | "act29side" | "act30side" | "act31side"
        | "act33side" | "act34side" | "act35side" | "act37side" | "act38side" | "act39side"
        | "act40side" | "act41side" | "act42side" | "act43side" | "act44side" | "act46side"
        | "act47side" => Some(4_000),
        _ => None,
    }
}

impl Policy {
    fn resolve(package: &Package, ids: &[String], medal: Record<'_>) -> Option<Self> {
        let params = str_list(&medal, "UnlockParam");
        let authored_id = params.first()?;
        let authored_coin = params.get(1)?;
        let target = param_num(&params, 2, 0);
        if target <= 0 {
            return None;
        }
        let authored = package.activity_info(authored_id)?;
        if authored.str("Id") != Some(authored_id.as_str()) {
            return None;
        }
        let mut editions = Vec::new();
        if let Some((coin, _)) = authored_coin.rsplit_once("_rep_").filter(|(_, edition)| {
            !edition.is_empty() && edition.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            let group = authored.nonempty_str("MedalGroupId");
            let rerun = if authored.bool("IsReplicate") == Some(true)
                && act9d0::token(package, authored_id)
                    .is_none_or(|token| token == authored_coin)
            {
                authored
            } else {
                // 活动参数指向首开而代币参数指向复刻。只在同组唯一复刻、
                // 包内真实存在两个代币且没有反证时解析混合记录。
                package.item(coin)?;
                package.item(authored_coin)?;
                unique_row(package, ids, group?, authored_coin, true)?
            };
            let rerun_id = rerun.nonempty_str("Id")?;
            let original = group
                .and_then(|group| unique_row(package, ids, group, coin, false))
                .filter(|row| {
                    row.i64("RewardEndTime")
                        .zip(rerun.i64("StartTime"))
                        .is_some_and(|(end, start)| end <= start)
                });
            let original_id = original.and_then(|row| row.nonempty_str("Id"));
            if authored_id != rerun_id && original_id != Some(authored_id.as_str()) {
                return None;
            }
            let rerun = Edition::from_row(rerun_id, rerun, target)?;
            if let Some((original, original_id)) = original.zip(original_id) {
                if let Some(edition) = original_target(original_id)
                    .and_then(|target| Edition::from_row(original_id, original, target))
                    .filter(|edition| edition.shop != rerun.shop)
                {
                    editions.push(edition);
                }
            }
            editions.push(rerun);
        } else {
            if act9d0::token(package, authored_id).is_some_and(|token| token != authored_coin) {
                return None;
            }
            editions.push(Edition::from_row(authored_id, authored, target)?);
        }
        Some(Self { editions })
    }

    pub fn matches_shop(&self, shop: &str) -> bool {
        self.editions.iter().any(|edition| edition.shop == shop)
    }

    pub fn baseline_keys(&self) -> impl Iterator<Item = &str> {
        self.editions
            .iter()
            .map(|edition| edition.baseline.as_str())
    }

    pub fn baseline_key_for_target(&self, target: Option<i64>) -> Option<&str> {
        let target = target?;
        let mut matched = self
            .editions
            .iter()
            .filter(|edition| edition.target == target);
        let edition = matched.next()?;
        matched
            .next()
            .is_none()
            .then_some(edition.baseline.as_str())
    }

    pub fn evaluate(
        &self,
        package: &Package,
        state: &mut PlayerState,
        baselines: &HashMap<&str, i64>,
        now: i64,
    ) -> Option<Derived> {
        // 复刻沿用首开累计消费。导入的复刻进度已经包含当时的首开余额。
        let mut progress = 0i64;
        for edition in &self.editions {
            let base = baselines.get(edition.baseline.as_str()).copied().unwrap_or(0);
            progress = progress.max(base).saturating_add(counter_value(state, &edition.counter));
            if edition.active(package, now) {
                return Some(Derived::Progress { progress, target: edition.target });
            }
        }
        None
    }
}

//! 活动消费勋章：当前期从原生勋章表读取，历史版门槛仅由勘误数据补齐。

use std::collections::HashMap;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;

use super::{
    activity_template_shop, counter_value, param_num, str_list, Derived, MedalDef,
    MEDAL_CONTAINER, MEDAL_TABLE,
};

const DATA_KEY: &str = "medal-activity-consumption-editions";
const DEFAULT_DATA: &[u8] =
    include_bytes!("../../../../../data/rule-data/medal-activity-consumption-editions.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalTargets {
    medals: Vec<HistoricalTarget>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalTarget {
    id: String,
    original_target: i64,
    sources: Vec<String>,
}

#[derive(Default)]
pub(super) struct Targets {
    policies: HashMap<String, HistoricalPolicy>,
}

pub(super) struct HistoricalPolicy {
    original_activity: String,
    original_shop: String,
    original_target: i64,
    rerun_activity: String,
    baseline_key: String,
    shop_counter_key: String,
}

impl Targets {
    fn load(package: &Package) -> anyhow::Result<Self> {
        let bytes = package.rule_data(DATA_KEY).unwrap_or(DEFAULT_DATA);
        let data: HistoricalTargets = dtnext_json::from_slice(bytes)?;
        let mut original = HashMap::with_capacity(data.medals.len());
        for entry in data.medals {
            anyhow::ensure!(
                !entry.id.trim().is_empty() && entry.original_target > 0,
                "缺少活动消费勋章 ID 或首开门槛无效"
            );
            anyhow::ensure!(
                !entry.sources.is_empty()
                    && entry.sources.iter().all(|source| source.starts_with("https://")),
                "活动消费勋章 {} 缺少有效历史资料来源",
                entry.id
            );
            let id = entry.id.clone();
            anyhow::ensure!(
                original.insert(id.clone(), entry).is_none(),
                "重复配置活动消费勋章 {id}"
            );
        }
        let policies = original
            .into_iter()
            .filter_map(|(id, entry)| {
                let medal = package.record(MEDAL_TABLE, MEDAL_CONTAINER, &id)?;
                if medal.str("Template") != Some("ActivityCoinCost") {
                    return None;
                }
                let params = str_list(&medal, "UnlockParam");
                HistoricalPolicy::resolve(package, &params, entry.original_target)
                    .map(|policy| (id, policy))
            })
            .collect();
        Ok(Self { policies })
    }

    pub(super) fn for_package(package: &Package) -> Arc<Self> {
        package.cached_projection(|| {
            Self::load(package).unwrap_or_else(|error| {
                tracing::error!(config = DATA_KEY, %error, "跳过无效的消费勋章历史配置");
                Self::default()
            })
        })
    }

    pub(super) fn get(&self, def: &MedalDef) -> Option<&HistoricalPolicy> {
        self.policies.get(&def.id)
    }
}

impl HistoricalPolicy {
    fn resolve(package: &Package, params: &[String], original_target: i64) -> Option<Self> {
        let rerun_activity = params.first()?.as_str();
        let rerun_token = params.get(1)?.as_str();
        let (original_token, replicate) = rerun_token.rsplit_once("_rep_")?;
        if replicate.is_empty() || !replicate.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let table = "activity_table";
        let basics = "BasicInfo";
        let rerun = package.record(table, basics, rerun_activity)?;
        if rerun.bool("IsReplicate") != Some(true)
            || crate::act9d0::token(package, rerun_activity) != Some(rerun_token)
            || param_num(params, 2, 0) <= 0
        {
            return None;
        }
        let rerun_start = rerun.i64("StartTime")?;
        let medal_group = rerun.str("MedalGroupId").filter(|group| !group.is_empty())?;
        // 只接受明确来自同一代币的唯一首开活动；不按命名相似度猜测期次。
        let mut originals = package
            .keys(table, basics)?
            .into_iter()
            .filter_map(|id| {
                let row = package.record(table, basics, &id)?;
                (row.bool("IsReplicate") != Some(true)
                    && row.i64("RewardEndTime")? < rerun_start
                    && row.str("MedalGroupId") == Some(medal_group)
                    && crate::act9d0::token(package, &id) == Some(original_token))
                .then(|| row.str("Id"))?
            });
        let original_activity = originals.next()?;
        if originals.next().is_some() {
            return None;
        }
        let original_shop = activity_template_shop(package, original_activity)?;
        if original_shop == activity_template_shop(package, rerun_activity)? {
            return None;
        }
        Some(HistoricalPolicy {
            original_activity: original_activity.to_owned(),
            original_shop: original_shop.to_owned(),
            original_target,
            rerun_activity: rerun_activity.to_owned(),
            baseline_key: format!("ActivityCoinCost|{original_activity}"),
            shop_counter_key: format!("ActivityCoinCost|{original_shop}"),
        })
    }

    pub(super) fn has_original_shop(&self, shop: &str) -> bool {
        shop == self.original_shop
    }

    pub(super) fn baseline_key(&self) -> &str {
        &self.baseline_key
    }

    pub(super) fn baseline_key_for_target(&self, target: Option<i64>) -> Option<&str> {
        (target == Some(self.original_target)).then(|| self.baseline_key())
    }

    pub(super) fn evaluate(
        &self,
        package: &Package,
        state: &mut PlayerState,
        original_baseline: i64,
        now: i64,
        rerun: impl FnOnce(&mut PlayerState) -> Option<Derived>,
    ) -> Option<Derived> {
        if !crate::act9d0::entered(state, package, &self.original_activity) {
            return None;
        }
        let original_window = crate::act9d0::rewarding(package, &self.original_activity, now);
        let rerun_window = crate::act9d0::rewarding(package, &self.rerun_activity, now);
        if !original_window && !rerun_window {
            return None;
        }
        let original_spend = original_baseline
            .saturating_add(counter_value(state, &self.shop_counter_key));
        if original_window {
            Some(Derived::Progress {
                progress: original_spend,
                target: self.original_target,
            })
        } else {
            // 复刻重新评估首开记录，但两期代币分账，不能拼接两个未达标消费额。
            rerun(state).map(|value| match value {
                Derived::Progress { progress, target } => Derived::Progress {
                    progress: original_spend.max(progress),
                    target,
                },
                other => other,
            })
        }
    }
}

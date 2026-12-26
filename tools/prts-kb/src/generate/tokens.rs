use super::{
    corpus::Corpus,
    native::{Edition, Native},
    shops::source,
    stage_scope, Report,
};
use anyhow::{Context, Result};
use dtnext_data::Package;
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod table;

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct DropKey {
    edition: String,
    item: String,
    stage: String,
    first: bool,
}

type Offers = BTreeMap<DropKey, i64>;
type StageAmounts = BTreeMap<String, [Option<i64>; 2]>;
type EventTokens = BTreeMap<String, BTreeMap<String, StageAmounts>>;

impl DropKey {
    fn fixed(row: &Value) -> Option<Self> {
        if row["rank"] != 3 {
            return None;
        }
        Some(Self {
            edition: row["edition"].as_str()?.to_owned(),
            item: row["item"].as_str()?.to_owned(),
            stage: row["stage"].as_str()?.to_owned(),
            first: row["first"].as_bool()?,
        })
    }

    fn in_scope(&self, package: &Package) -> bool {
        stage_scope(package, &self.edition, &self.stage, &self.item)
    }

    fn granted_by_stage(&self, package: &Package, amount: i64) -> bool {
        self.first
            && package
                .record("stage_table", "Stages", &self.stage)
                .and_then(|r| r.table("StageDropInfo"))
                .is_some_and(|info| {
                    ["FirstCompleteRewards", "FirstPassRewards"]
                        .iter()
                        .any(|key| {
                            info.records(key).any(|reward| {
                                reward.str("Id") == Some(&self.item)
                                    && reward.i64("Count") == Some(amount)
                            })
                        })
                })
    }
}

pub(super) fn generate(
    native: &Native,
    package: &Package,
    wiki: &Corpus,
    old: &Value,
    report: &mut Report,
) -> Result<Value> {
    let mut offers = table::collect(native, wiki, report);
    let mut result = old.clone();
    let mut facts: EventTokens = old
        .get("eventTokens")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();

    let fixed = old["fixed"].as_array().context("离线掉落缺少 fixed")?;
    let (untouched, matches) = reconcile_fixed(package, fixed, &mut offers, report);
    let count = offers.len();
    let add = merge_offers(package, offers, &mut facts, report);
    result["eventTokens"] = json!(facts);
    result["fixed"] = json!(untouched);
    report.count("掉落", "逐栏识别原包实体", count);
    report.count("掉落", "同值迁出旧版清单", matches);
    report.count("掉落", "核对后进入活动定额范围", add);
    Ok(result)
}

fn reconcile_fixed<'a>(
    package: &Package,
    rows: &'a [Value],
    offers: &mut Offers,
    report: &mut Report,
) -> (Vec<&'a Value>, usize) {
    let mut matches = 0;
    let mut untouched = Vec::new();
    for row in rows {
        let Some((key, amount)) = DropKey::fixed(row)
            .and_then(|key| offers.get(&key).copied().map(|amount| (key, amount)))
        else {
            untouched.push(row);
            continue;
        };
        if row["count"] != amount {
            report.skip(
                "公开定额与已验证值冲突",
                format!("{}/{}/{:?}", key.edition, key.stage, key.first),
            );
        } else {
            matches += 1;
            if key.in_scope(package) {
                continue;
            }
        }
        offers.remove(&key);
        untouched.push(row);
    }
    (untouched, matches)
}

fn merge_offers(
    package: &Package,
    offers: Offers,
    facts: &mut EventTokens,
    report: &mut Report,
) -> usize {
    let mut added = 0;
    for (key, value) in offers {
        if !key.in_scope(package) {
            report.skip(
                "定额与原包活动/关卡无法关联",
                format!("{}/{}", key.edition, key.stage),
            );
            continue;
        }
        if key.granted_by_stage(package, value) {
            report.count("掉落", "已由原包直接给定", 1);
            continue;
        }

        let slot = &mut facts
            .entry(key.edition)
            .or_default()
            .entry(key.item)
            .or_default()
            .entry(key.stage)
            .or_default()[usize::from(!key.first)];
        if slot.is_some_and(|prior| prior != value) {
            report.skip("新来源与原有活动定额矛盾", "保留已核对值");
            continue;
        }
        if slot.is_none() {
            added += 1;
        }
        *slot = Some(value);
    }

    added
}

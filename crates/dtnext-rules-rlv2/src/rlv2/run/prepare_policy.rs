use crate::rlv2::content::RogueTables;
use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use super::super::{opening::find_init_row};

const NAME: &str = "rlv2-prepare-abandon";
// 随源码维护资格上限，不作为运行配置，也不能由规则目录放宽。
const AUDITED: &[u8] = include_bytes!("prepare_abandon_audit.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    policies: Vec<Policy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    content_hashes: Vec<String>,
    cancel_normal_themes: Vec<String>,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

#[derive(Default)]
struct NormalPreparationPolicy {
    audited: BTreeSet<String>,
    allow: Option<BTreeSet<String>>,
}

fn select(package: &Package, data: &[u8]) -> Result<Option<BTreeSet<String>>, String> {
    let config = dtnext_json::from_slice::<Config>(data).map_err(|err| err.to_string())?;
    let mut policies = config.policies.into_iter().filter(|policy| {
        policy.content_hashes.iter().any(|hash| hash == &package.content_hash)
    });
    let policy = some_or!(policies.next(), return Ok(None));
    if policies.next().is_some() {
        return Err("multiple preparation cancellation policies match this package".into());
    }
    let mut themes = BTreeSet::new();
    for theme in policy.cancel_normal_themes {
        if !package.rogue_detail(&theme)
            .is_some_and(|detail| find_init_row(&detail, "NORMAL", 0, None).is_some())
        {
            return Err(format!("unknown normal-mode preparation theme: {theme}"));
        }
        if !themes.insert(theme) {
            return Err("duplicate normal-mode preparation theme".into());
        }
    }
    Ok(Some(themes))
}

fn load(package: &Package) -> NormalPreparationPolicy {
    let audited = match select(package, AUDITED) {
        Ok(Some(themes)) => themes,
        Ok(None) => return NormalPreparationPolicy::default(),
        Err(error) => {
            tracing::warn!(%error, "invalid roguelike preparation cancellation eligibility");
            return NormalPreparationPolicy::default();
        }
    };
    let allow = package.rule_data(NAME).map_or_else(
        || Some(BTreeSet::new()),
        |bytes| match select(package, bytes) {
            Ok(None) => Some(BTreeSet::new()),
            Ok(Some(themes)) if themes.is_subset(&audited) => Some(themes),
            Ok(Some(_)) => {
                tracing::warn!("roguelike preparation override extends beyond audited themes");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "invalid roguelike preparation cancellation override");
                None
            }
        },
    );
    NormalPreparationPolicy { audited, allow }
}

pub(super) fn can_cancel_normal(package: &Package, theme: &str) -> RuleResult<bool> {
    let policy = package.cached_projection(|| load(package));
    if !policy.audited.contains(theme) {
        return Ok(false);
    }
    let allow = policy.allow.as_ref().ok_or_else(|| {
        RuleError::bad_request("集成战略准备阶段取消配置无效，已保留当前对局")
    })?;
    Ok(allow.contains(theme))
}

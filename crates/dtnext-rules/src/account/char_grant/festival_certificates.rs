//! Supplement for the native-validated festival recruitment contracts only.
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_rules_core::tables::RARITY_ENUM as RARITY;
use serde::Deserialize;

use crate::RuleError;

const NAME: &str = "festival-contract-certificates";
const BUNDLED: &[u8] =
    include_bytes!("../../../../../data/rule-data/festival-contract-certificates.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    duplicate_token_count: i32,
    standard: Channel,
    classic: Channel,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Channel {
    first_certificate_count: i32,
    repeat_tiers: Vec<Tier>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tier {
    from_copy: i64,
    five_star: i32,
    six_star: i32,
}

#[derive(Clone, Copy)]
enum Rarity {
    Five,
    Six,
}

pub(super) struct Receipt {
    rules: Arc<Rules>,
    classic: bool,
    rarity: Rarity,
}

impl Receipt {
    pub(super) fn token_count(&self) -> i64 {
        i64::from(self.rules.duplicate_token_count)
    }

    pub(super) fn certificate_count(&self, channel_copies: i64) -> i64 {
        let channel = if self.classic {
            &self.rules.classic
        } else {
            &self.rules.standard
        };
        if channel_copies == 1 {
            return i64::from(channel.first_certificate_count);
        }
        channel
            .repeat_tiers
            .iter()
            .rev()
            .find(|tier| channel_copies >= tier.from_copy)
            .map_or(0, |tier| match self.rarity {
                Rarity::Five => i64::from(tier.five_star),
                Rarity::Six => i64::from(tier.six_star),
            })
    }
}

impl Channel {
    fn valid(&self) -> bool {
        // The first acquisition is separate. Repeat tiers must describe strictly
        // increasing copy counts, and amounts fit the signed native reward field.
        self.first_certificate_count >= 0
            && self
                .repeat_tiers
                .first()
                .is_some_and(|tier| tier.from_copy == 2)
            && self
                .repeat_tiers
                .iter()
                .all(|tier| tier.from_copy > 1 && tier.five_star >= 0 && tier.six_star >= 0)
            && self
                .repeat_tiers
                .windows(2)
                .all(|pair| pair[0].from_copy < pair[1].from_copy)
    }
}

fn parse(bytes: &[u8]) -> Result<Rules, String> {
    let rules = dtnext_json::from_slice::<Rules>(bytes).map_err(|err| err.to_string())?;
    if rules.duplicate_token_count < 0 || !rules.standard.valid() || !rules.classic.valid() {
        return Err("invalid festival recruitment reward amounts or repeat tiers".into());
    }
    Ok(rules)
}

pub(super) fn receipt(package: &Package, classic: bool, rarity: i64) -> Result<Receipt, RuleError> {
    let rarity = match package.enum_name(RARITY, rarity).as_deref() {
        Some("TIER_5") => Rarity::Five,
        Some("TIER_6") => Rarity::Six,
        _ => return Err(RuleError::bad_request("中坚甄选招聘合同的干员稀有度无效")),
    };
    let projected = package.cached_projection(|| {
        if let Some(bytes) = package.rule_data(NAME) {
            match parse(bytes) {
                Ok(rules) => return Some(Arc::new(rules)),
                Err(error) => {
                    tracing::warn!(%error, "invalid festival contract certificates override")
                }
            }
        }
        match parse(BUNDLED) {
            Ok(rules) => Some(Arc::new(rules)),
            Err(error) => {
                tracing::error!(%error, "invalid bundled festival contract certificates rules");
                None
            }
        }
    });
    let rules = projected
        .as_ref()
        .clone()
        .ok_or_else(|| RuleError::internal("中坚甄选招聘合同缺少有效的凭证规则"))?;
    Ok(Receipt {
        rules,
        classic,
        rarity,
    })
}

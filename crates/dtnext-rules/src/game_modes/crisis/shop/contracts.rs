use std::sync::Arc;

use dtnext_rules_core::character::{char_row, CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::prelude::*;

use super::ShopVersion;
use crate::template_shop::act38side;

const TIERS: usize = 6;
const CHARACTERS: [(&str, &str); 4] = [
    ("OLD1", "char_252_bibeak"),
    ("OLD2", "char_336_folivo"),
    ("OLD3", "char_402_tuye"),
    (act38side::ERATO_CERT_PROGRESS, act38side::ERATO),
];

impl ShopVersion {
    pub(super) fn tier_prices(self) -> &'static [i64; TIERS] {
        match self {
            Self::V1 => &[300, 100, 120, 140, 160, 200],
            Self::V2 => &[980, 60, 80, 100, 120, 130],
        }
    }
}

#[derive(Clone)]
pub(super) struct Contract {
    cert: &'static str,
    character: &'static str,
    token: String,
    pub(super) progress_id: String,
}

impl Contract {
    fn all(package: &Package) -> Arc<Vec<Self>> {
        package.cached_projection(|| {
            CHARACTERS
                .into_iter()
                .filter_map(|(cert, character)| {
                    let token = package
                        .record(CHARACTER_TABLE, CHARS_CONTAINER, character)?
                        .nonempty_str("PotentialItemId")?;
                    Some(Self {
                        cert,
                        character,
                        token: token.to_owned(),
                        progress_id: format!("char_{}_progress", character.rsplit('_').next()?),
                    })
                })
                .collect()
        })
    }

    pub(super) fn for_character(package: &Package, id: &str) -> Option<Self> {
        Self::all(package)
            .iter()
            .find(|contract| contract.character == id)
            .cloned()
    }

    fn paths(&self) -> [[&str; 4]; 4] {
        [
            ["shop", "HS", "progressInfo", self.cert],
            ["shop", "CLASSIC", "progressInfo", self.cert],
            ShopVersion::V1.progress_path(&self.progress_id),
            ShopVersion::V2.progress_path(&self.progress_id),
        ]
    }

    pub(super) fn reward(&self, order: i64) -> (&str, &'static str) {
        if order == 1 {
            (self.character, "CHAR")
        } else {
            (&self.token, "MATERIAL")
        }
    }

    pub(super) fn tiers(&self, version: ShopVersion) -> Value {
        let tiers = version
            .tier_prices()
            .iter()
            .enumerate()
            .map(|(index, price)| {
                let order = index as i64 + 1;
                let (id, kind) = self.reward(order);
                json!({
                    "item": {"id": id, "type": kind, "count": 1},
                    "displayName": null, "order": order, "price": price,
                })
            })
            .collect();
        Value::Array(tiers)
    }

    pub(super) fn order(&self, state: &mut PlayerState) -> i64 {
        let potential = state
            .get_i64(&["dexNav", "character", self.character, "charInstId"])
            .and_then(|id| char_row(state, id))
            .filter(|row| row.get_str("charId").as_deref() == Some(self.character))
            .map(|row| row.get_i64_or_zero("potentialRank"));
        let mut order = potential.map_or(1, |rank| {
            2 + (rank + state.inventory_count(&self.token)).clamp(0, TIERS as i64 - 1)
        });
        for path in self.paths() {
            let Some(row) = state.object_row(&path) else {
                continue;
            };
            let recorded = if row.get_i64_or_zero("count") > 0 {
                TIERS as i64 + 1
            } else {
                row.get_i64_or_zero("order").clamp(1, TIERS as i64)
            };
            order = order.max(recorded);
        }
        if self.cert == act38side::ERATO_CERT_PROGRESS {
            order = order.max(act38side::erato_order(state));
        }
        order
    }
}

pub(crate) fn shared_contract_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    cert: &str,
    tiers: &[Value],
) -> Option<i64> {
    let contracts = Contract::all(package?);
    let contract = contracts.iter().find(|contract| {
        contract.cert == cert
            && tiers.len() == TIERS
            && tiers[0]["item"]["id"] == contract.character
            && tiers[1..]
                .iter()
                .all(|row| row["item"]["id"] == contract.token)
    })?;
    Some(contract.order(state))
}

// 买完最后一档后客户端仍显示该档，用 count 标记整条阶梯已兑完。
pub(super) struct Progress {
    order: i64,
    count: i64,
}

impl Progress {
    pub(super) fn from_order(order: i64) -> Self {
        Self {
            order: order.min(TIERS as i64),
            count: i64::from(order > TIERS as i64),
        }
    }

    pub(super) fn value(&self) -> Value {
        json!({"order": self.order, "count": self.count})
    }
}

pub fn refresh_contracts(state: &mut PlayerState, package: Option<&Package>) -> RuleResult {
    let Some(package) = package else {
        return Ok(());
    };
    for contract in Contract::all(package).iter() {
        let order = contract.order(state);
        if order <= 1 {
            continue;
        }
        let progress = Progress::from_order(order);
        let mut value = None;
        for path in contract.paths() {
            if state.object_row(&path).is_some_and(|row| {
                row.field_count() == Some(2)
                    && row.get_i64("order") == Some(progress.order)
                    && row.get_i64("count") == Some(progress.count)
            }) {
                continue;
            }
            state.set_value(&path, &*value.get_or_insert_with(|| progress.value()))?;
        }
    }
    crate::template_shop::refresh_firework_exchange(state)?;
    Ok(())
}

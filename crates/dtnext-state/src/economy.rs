//! Typed ownership boundary for the player's wallet and root inventory.
//! Wire paths remain native client paths; only commands own their mutations.

use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::{slots::Val, PlayerState};

/// Currency balances carried by the native status partition.
/// Recovery timestamps, limits and account progression are not balances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalletCurrency {
    Gold,
    AndroidDiamond,
    IosDiamond,
    DiamondShard,
    HggShard,
    LggShard,
    ClassicShard,
    SocialPoint,
    PracticeTicket,
    RecruitLicense,
    InstantFinishTicket,
    GachaTicket,
    TenGachaTicket,
    ClassicGachaTicket,
    ClassicTenGachaTicket,
    Ap,
}

impl WalletCurrency {
    pub const ALL: [Self; 16] = [
        Self::Gold,
        Self::AndroidDiamond,
        Self::IosDiamond,
        Self::DiamondShard,
        Self::HggShard,
        Self::LggShard,
        Self::ClassicShard,
        Self::SocialPoint,
        Self::PracticeTicket,
        Self::RecruitLicense,
        Self::InstantFinishTicket,
        Self::GachaTicket,
        Self::TenGachaTicket,
        Self::ClassicGachaTicket,
        Self::ClassicTenGachaTicket,
        Self::Ap,
    ];

    pub const fn status_field(self) -> &'static str {
        match self {
            Self::Gold => "gold",
            Self::AndroidDiamond => "androidDiamond",
            Self::IosDiamond => "iosDiamond",
            Self::DiamondShard => "diamondShard",
            Self::HggShard => "hggShard",
            Self::LggShard => "lggShard",
            Self::ClassicShard => "classicShard",
            Self::SocialPoint => "socialPoint",
            Self::PracticeTicket => "practiceTicket",
            Self::RecruitLicense => "recruitLicense",
            Self::InstantFinishTicket => "instantFinishTicket",
            Self::GachaTicket => "gachaTicket",
            Self::TenGachaTicket => "tenGachaTicket",
            Self::ClassicGachaTicket => "classicGachaTicket",
            Self::ClassicTenGachaTicket => "classicTenGachaTicket",
            Self::Ap => "ap",
        }
    }

    pub fn from_status_field(field: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|currency| currency.status_field() == field)
    }
}

pub(crate) fn ensure_unowned_write(path: &[&str]) -> Result<()> {
    match path {
        ["inventory", ..] | ["status"] => Err(anyhow!(
            "owned economy state requires typed commands or explicit snapshot restoration"
        )),
        ["status", field, ..] if WalletCurrency::from_status_field(field).is_some() => {
            Err(anyhow!("wallet balance requires a typed currency command"))
        }
        _ => Ok(()),
    }
}

impl PlayerState {
    pub fn wallet_balance(&mut self, currency: WalletCurrency) -> i64 {
        self.get_i64(&["status", currency.status_field()])
            .unwrap_or(0)
    }

    /// Replace a computed balance. The rule remains responsible for limits,
    /// checked arithmetic and sufficient-funds validation before this command.
    pub fn wallet_set(&mut self, currency: WalletCurrency, balance: i64) -> Result<bool> {
        self.set_leaf(
            &["status", currency.status_field()],
            Val::from_json(&Value::from(balance)),
        )
    }

    pub fn inventory_count(&mut self, item_id: &str) -> i64 {
        self.get_i64(&["inventory", item_id]).unwrap_or(0)
    }

    pub fn inventory_set(&mut self, item_id: &str, count: i64) -> Result<bool> {
        self.set_leaf(&["inventory", item_id], Val::from_json(&Value::from(count)))
    }

    /// Preserve saturating addition used by reward rules. Rules with checked
    /// reward/cost arithmetic validate that arithmetic before calling this.
    pub fn inventory_add(&mut self, item_id: &str, delta: i64) -> Result<i64> {
        let next = self.inventory_count(item_id).saturating_add(delta);
        self.inventory_set(item_id, next)?;
        Ok(next)
    }

    /// Initialization-only cleanup that does not project a client deletion.
    pub fn inventory_remove(&mut self, item_id: &str) -> Result<bool> {
        self.remove_value_inner(&["inventory", item_id], false)
    }

    pub fn inventory_remove_with_delta(&mut self, item_id: &str) -> Result<bool> {
        self.remove_value_inner(&["inventory", item_id], true)
    }

    /// Authoritative recovery/seed/import boundary, never a business command.
    /// Whole partitions must use this rather than bypass currency ownership
    /// through a generic status/inventory replacement.
    pub fn restore_partition(&mut self, key: &str, value: Value) -> Result<bool> {
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err(anyhow!("invalid restored partition key"));
        }
        match key {
            "inventory" => {
                let items = value
                    .as_object()
                    .ok_or_else(|| anyhow!("restored inventory must be an object"))?;
                if items.values().any(|count| count.as_i64().is_none()) {
                    return Err(anyhow!("restored inventory counts must be signed integers"));
                }
            }
            "status" => {
                let profile = value
                    .as_object()
                    .ok_or_else(|| anyhow!("restored status must be an object"))?;
                for currency in WalletCurrency::ALL {
                    if profile
                        .get(currency.status_field())
                        .is_some_and(|balance| balance.as_i64().is_none())
                    {
                        return Err(anyhow!("restored wallet balance must be a signed integer"));
                    }
                }
            }
            _ => {}
        }
        self.replace_partition(key, serde_json::to_vec(&value)?)
    }
}

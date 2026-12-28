use anyhow::{Context as _, Result};
use serde_json::{json, Value};

use super::{add_count, add_unique};

#[derive(Clone, Copy)]
pub(super) enum BagSlot {
    Coin,
    Material,
    Trap,
    Recipe,
    Relic,
}

impl BagSlot {
    pub(super) fn for_label(label: &str) -> Option<Self> {
        Some(match label {
            "TACTICAL" | "BUILDING" | "ANIMAL" | "TOOLKIT" => Self::Trap,
            "BUILDINGMAT" | "FOODMAT" | "SPECIALMAT" | "PRODUCT" => Self::Material,
            "COIN" => Self::Coin,
            "RELIC" => Self::Relic,
            "RECIPE" => Self::Recipe,
            _ => return None,
        })
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Coin => "coin",
            Self::Material => "material",
            Self::Trap => "trap",
            Self::Recipe => "recipe",
            Self::Relic => "relic",
        }
    }

    pub(super) fn is_collection(self) -> bool {
        matches!(self, Self::Recipe | Self::Relic)
    }
}

pub(super) fn empty() -> Value {
    use BagSlot::*;
    let mut bag = json!({});
    for slot in [Coin, Material, Recipe, Relic, Trap] {
        bag[slot.key()] = if slot.is_collection() { json!([]) } else { json!({}) };
    }
    bag
}

pub(super) fn add(bag: &mut Value, kind: &str, id: &str, count: i64) -> Result<()> {
    let slot = BagSlot::for_label(kind).with_context(|| format!("建设物资类型无效 {kind}"))?;
    let contents = &mut bag[slot.key()];
    if slot.is_collection() {
        add_unique(contents, json!(id))?;
    } else {
        add_count(contents, id, count, i32::MAX.into())?;
    }
    Ok(())
}

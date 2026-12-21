use serde_json::{json, Value};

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
    json!({"coin": {}, "material": {}, "recipe": [], "relic": [], "trap": {}})
}

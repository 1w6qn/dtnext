use dtnext_data::Package;
use serde_json::{json, Value};

pub(super) use dtnext_rules_core::tables::SANDBOX_ITEM_TYPE as ITEM_TYPE_ENUM;

#[derive(Clone, Copy)]
pub(super) enum BagSlot {
    Coin,
    Material,
    Trap,
    Recipe,
    Relic,
}

const ITEM_SLOTS: &[(&str, i64, BagSlot)] = &[
    ("TACTICAL", 1, BagSlot::Trap),
    ("BUILDING", 2, BagSlot::Trap),
    ("BUILDINGMAT", 3, BagSlot::Material),
    ("FOODMAT", 5, BagSlot::Material),
    ("SPECIALMAT", 6, BagSlot::Material),
    ("COIN", 9, BagSlot::Coin),
    ("ANIMAL", 13, BagSlot::Trap),
    ("RELIC", 16, BagSlot::Relic),
    ("RECIPE", 17, BagSlot::Recipe),
    ("PRODUCT", 18, BagSlot::Material),
    ("TOOLKIT", 19, BagSlot::Trap),
];

impl BagSlot {
    pub(super) fn for_label(label: &str) -> Option<Self> {
        ITEM_SLOTS
            .iter()
            .find_map(|&(name, _, slot)| (name == label).then_some(slot))
    }

    pub(super) fn for_shop(package: &Package, value: i64) -> Self {
        if let Some(label) = package.enum_name(ITEM_TYPE_ENUM, value) {
            return Self::for_label(label).unwrap_or(Self::Material);
        }
        ITEM_SLOTS
            .iter()
            .find_map(|&(_, number, slot)| (number == value).then_some(slot))
            .unwrap_or(Self::Material)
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

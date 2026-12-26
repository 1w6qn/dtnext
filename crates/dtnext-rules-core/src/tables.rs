pub use dtnext_data::tables::{
    ACTIVITY_TABLE, BUILDING_TABLE, CLUE_TABLE, DISPLAY_META_TABLE,
    GACHA_TABLE, HANDBOOK_TABLE, ITEM_TABLE, MEDAL_TABLE,
    OPEN_SERVER_TABLE, RETRO_TABLE, RLV2_TABLE, SANDBOX_TABLE,
    SHOP_CLIENT_TABLE, SPECIAL_OPERATOR_TABLE, STORY_REVIEW_META_TABLE, TOWER_TABLE,
    UNIEQUIP_TABLE,
};
pub use dtnext_data::enums::ACTIVITY_TYPE as ACTIVITY_ENUM;
pub const ACTIVITY_BASIC_INFO: &str = "BasicInfo";
pub const SANDBOX_ITEM_TYPE: &str = "enum__Torappu_SandboxPermItemType";
pub const RETRO_STAGE_LIST: &str = "StageList";
pub const RETRO_ACT_LIST: &str = "RetroActList";

pub const DATA_UNLOCK_TYPE_ENUM: &str = "enum__Torappu_DataUnlockType";
pub const RARITY_ENUM: &str = "enum__Torappu_RarityRank";
pub const HANDBOOK_STAGE_CONTAINER: &str = "HandbookStageData";
pub const MEDAL_CONTAINER: &str = "MedalList";

pub const FULL_POTENTIAL_CONTAINER: &str = "FullPotentialCharacters";
pub const ITEMS_CONTAINER: &str = "Items";

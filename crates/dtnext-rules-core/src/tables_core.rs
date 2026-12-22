pub mod gamedata {
    use crate::character::{GAME_DATA_CLASS, GAME_DATA_TABLE, PLAYER_AP_MAP, PLAYER_EXP_MAP};
    use dtnext_data::{Package, Record};
    use std::sync::Arc;

    pub fn root(package: &Package) -> Option<Record<'_>> {
        package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
    }

    pub fn feature_flag(package: &Package, field: &str) -> Option<bool> {
        root(package)?.native_bool(field)
    }

    pub struct PlayerLevels {
        max: i64,
        ap: Vec<i64>,
        next_exp: Option<Vec<i64>>,
        terminal_exp: Option<i64>,
    }

    impl PlayerLevels {
        pub fn max(&self) -> i64 {
            self.max
        }

        pub fn ap(&self, level: i64) -> Option<i64> {
            if !(1..=self.max).contains(&level) {
                return None;
            }
            self.ap.get(usize::try_from(level - 1).ok()?).copied()
        }

        pub fn exp_to_next(&self, level: i64) -> Option<i64> {
            if !(1..self.max).contains(&level) {
                return None;
            }
            self.next_exp
                .as_ref()?
                .get(usize::try_from(level - 1).ok()?)
                .copied()
        }

        pub fn terminal_exp(&self) -> Option<i64> {
            self.terminal_exp
        }
    }

    pub fn player_levels(package: &Package) -> Arc<Option<PlayerLevels>> {
        package.cached_projection(|| {
            let data = root(package)?;
            let max = data.i64("MaxPlayerLevel").filter(|&level| level > 0)?;
            let count = usize::try_from(max).ok()?;
            let ap = data.list(PLAYER_AP_MAP)?;
            if ap.len() < count {
                return None;
            }
            let ap = (0..count)
                .map(|i| ap.i64(i).filter(|&value| value > 0))
                .collect::<Option<Vec<_>>>()?;
            let exp = data.list(PLAYER_EXP_MAP);
            let next_exp = exp.as_ref().and_then(|values| {
                ((count - 1) <= values.len()).then_some(())?;
                (0..count - 1)
                    .map(|i| values.i64(i).filter(|&value| value > 0))
                    .collect()
            });
            let terminal_exp = exp
                .and_then(|values| values.i64(count - 1))
                .filter(|&value| value > 0);
            Some(PlayerLevels {
                max,
                ap,
                next_exp,
                terminal_exp,
            })
        })
    }
}

pub mod tables {
    pub const ACTIVITY_TABLE: &str = "activity_table";
    pub const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
    pub use dtnext_data::enums::ACTIVITY_TYPE as ACTIVITY_ENUM;
    pub const ACTIVITY_BASIC_INFO: &str = "BasicInfo";
    pub const RLV2_TABLE: &str = "roguelike_topic_table";
    pub const TOWER_TABLE: &str = "climb_tower_table";
    pub const SANDBOX_TABLE: &str = "sandbox_perm_table";
    pub const SANDBOX_ITEM_TYPE: &str = "enum__Torappu_SandboxPermItemType";
    pub const SPECIAL_OPERATOR_TABLE: &str = "special_operator_table";
    pub const OPEN_SERVER_TABLE: &str = "open_server_table";
    pub const OPEN_SERVER_ROOT_CLASS: &str = "clz_Torappu_OpenServerSchedule";
    pub const RETRO_TABLE: &str = "retro_table";
    pub const RETRO_STAGE_LIST: &str = "StageList";
    pub const RETRO_ACT_LIST: &str = "RetroActList";
    pub const RETRO_ROOT_CLASS: &str = "clz_Torappu_RetroStageTable";

    pub const DATA_UNLOCK_TYPE_ENUM: &str = "enum__Torappu_DataUnlockType";
    pub const RARITY_ENUM: &str = "enum__Torappu_RarityRank";
    pub const CLUE_TABLE: &str = "clue_data";
    pub const CLUE_ROOT_CLASS: &str = "clz_Torappu_MeetingClueData";
    pub const BUILDING_TABLE: &str = "building_data";
    pub const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
    pub const DISPLAY_META_TABLE: &str = "display_meta_table";
    pub const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";
    pub const HANDBOOK_TABLE: &str = "handbook_info_table";
    pub const HANDBOOK_CLASS: &str = "clz_Torappu_HandbookInfoTable";
    pub const HANDBOOK_STAGE_CONTAINER: &str = "HandbookStageData";
    pub const MEDAL_TABLE: &str = "medal_table";
    pub const MEDAL_CLASS: &str = "clz_Torappu_MedalData";
    pub const MEDAL_CONTAINER: &str = "MedalList";
    pub const STORY_REVIEW_META_TABLE: &str = "story_review_meta_table";
    pub const STORY_REVIEW_META_ROOT_CLASS: &str = "clz_Torappu_StoryReviewMetaTable";

    pub const ITEM_TABLE: &str = "item_table";
    pub const FULL_POTENTIAL_CONTAINER: &str = "FullPotentialCharacters";
    pub const ITEM_CLASS: &str = "clz_Torappu_InventoryData";
    pub const ITEMS_CONTAINER: &str = "Items";
    pub const GACHA_TABLE: &str = "gacha_table";
    pub const GACHA_CLASS: &str = "clz_Torappu_GachaData";
    pub const SHOP_CLIENT_TABLE: &str = "shop_client_table";
    pub const SHOP_CLIENT_CLASS: &str = "clz_Torappu_ShopClientData";
    pub const UNIEQUIP_TABLE: &str = "uniequip_table";
}

//! 发布清单只列出表文件和顶层索引。根类型由客户端表定义指定，不能从文件名拼出。

pub(crate) mod reader;

macro_rules! catalog {
    ($($id:ident: $name:literal $(=> $root:literal)?,)*) => {
        $(pub const $id: &str = $name;)*
        pub const TABLE_NAMES: &[&str] = &[$($id,)*];

        pub fn root_class(name: &str) -> Option<&'static str> {
            match name {
                $($($id => Some($root),)?)*
                _ => None,
            }
        }
    };
}

catalog! {
    ACTIVITY_TABLE: "activity_table" => "clz_Torappu_ActivityTable",
    ARKVENT_TABLE: "arkvent_table" => "clz_Torappu_ArkOdcTable",
    AUDIO_DATA: "audio_data" => "clz_Torappu_Audio_Middleware_Data_TorappuAudioData",
    BATTLE_EQUIP_TABLE: "battle_equip_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_BattleEquipPack",
    BUILDING_TABLE: "building_data" => "clz_Torappu_BuildingData",
    BUILDING_LOCAL_DATA: "building_local_data" => "clz_Torappu_BuildingData_BuildingLocalData",
    CAMPAIGN_TABLE: "campaign_table" => "clz_Torappu_CampaignTable",
    CHAPTER_TABLE: "chapter_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_ChapterData",
    CHAR_MASTER_TABLE: "char_master_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_CharacterData_MasterDataBundle",
    CHAR_META_TABLE: "char_meta_table" => "clz_Torappu_CharMetaTable",
    CHAR_PATCH_TABLE: "char_patch_table" => "clz_Torappu_CharPatchData",
    CHARACTER_TABLE: "character_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_CharacterData",
    CHARM_TABLE: "charm_table" => "clz_Torappu_CharmData",
    CHARWORD_TABLE: "charword_table" => "clz_Torappu_CharWordTable",
    CHECKIN_TABLE: "checkin_table" => "clz_Torappu_CheckInTable",
    TOWER_TABLE: "climb_tower_table" => "clz_Torappu_ClimbTowerTable",
    CLUE_TABLE: "clue_data" => "clz_Torappu_MeetingClueData",
    COOPERATE_BATTLE_TABLE: "cooperate_battle_table" => "clz_Torappu_Battle_Cooperate_CooperateModeBattleData",
    CRISIS_TABLE: "crisis_table" => "clz_Torappu_CrisisClientData",
    CRISIS_V2_TABLE: "crisis_v2_table" => "clz_Torappu_CrisisV2SharedData",
    DISPLAY_META_TABLE: "display_meta_table" => "clz_Torappu_DisplayMetaData",
    ENEMY_DATABASE: "enemy_database" => "clz_Torappu_EnemyDatabase",
    ENEMY_HANDBOOK_TABLE: "enemy_handbook_table" => "clz_Torappu_EnemyHandBookDataGroup",
    EP_BREAKBUFF_TABLE: "ep_breakbuff_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_EPBreakBuffData",
    EXTRA_BATTLELOG_TABLE: "extra_battlelog_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_ExtraBattleLogData",
    FAVOR_TABLE: "favor_table" => "clz_Torappu_FavorTable",
    GACHA_TABLE: "gacha_table" => "clz_Torappu_GachaData",
    GAME_DATA_TABLE: "gamedata_const" => "clz_Torappu_GameDataConsts",
    HANDBOOK_TABLE: "handbook_info_table" => "clz_Torappu_HandbookInfoTable",
    LEGACY_HANDBOOK_TABLE: "handbook_table",
    HANDBOOK_TEAM_TABLE: "handbook_team_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_HandbookTeamData",
    HOTUPDATE_META_TABLE: "hotupdate_meta_table" => "clz_Torappu_HotUpdateMetaTable",
    INIT_TEXT: "init_text" => "clz_Torappu_LanguageData",
    ITEM_TABLE: "item_table" => "clz_Torappu_InventoryData",
    LEGION_MODE_BUFF_TABLE: "legion_mode_buff_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_Battle_Legion_LegionModeBuffData",
    LEVEL_SCRIPT_TABLE: "level_script_table" => "clz_Torappu_Battle_LevelScriptDataMap",
    MAIN_TEXT: "main_text" => "clz_Torappu_LanguageData",
    MEDAL_TABLE: "medal_table" => "clz_Torappu_MedalData",
    META_UI_TABLE: "meta_ui_table" => "clz_Torappu_MetaUIDisplayTable",
    MISSION_TABLE: "mission_table" => "clz_Torappu_MissionTable",
    OPEN_SERVER_TABLE: "open_server_table" => "clz_Torappu_OpenServerSchedule",
    PLAYER_AVATAR_TABLE: "player_avatar_table",
    RANGE_TABLE: "range_table",
    REPLICATE_TABLE: "replicate_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_ReplicateTable",
    RETRO_TABLE: "retro_table" => "clz_Torappu_RetroStageTable",
    ROGUELIKE_TABLE: "roguelike_table",
    RLV2_TABLE: "roguelike_topic_table" => "clz_Torappu_RoguelikeTopicTable",
    SANDBOX_TABLE: "sandbox_perm_table" => "clz_Torappu_SandboxPermTable",
    LEGACY_SANDBOX_TABLE: "sandbox_table",
    SHOP_CLIENT_TABLE: "shop_client_table" => "clz_Torappu_ShopClientData",
    SKILL_TABLE: "skill_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_SkillDataBundle",
    SKIN_TABLE: "skin_table" => "clz_Torappu_SkinTable",
    SPECIAL_OPERATOR_TABLE: "special_operator_table" => "clz_Torappu_SpecialOperatorTable",
    STAGE_TABLE: "stage_table" => "clz_Torappu_StageTable",
    STORY_REVIEW_META_TABLE: "story_review_meta_table" => "clz_Torappu_StoryReviewMetaTable",
    STORY_REVIEW_TABLE: "story_review_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_StoryReviewGroupClientData",
    STORY_TABLE: "story_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_StoryData",
    TECH_BUFF_TABLE: "tech_buff_table",
    TIP_TABLE: "tip_table" => "clz_Torappu_TipTable",
    TOKEN_TABLE: "token_table" => "clz_Torappu_SimpleKVTable_clz_Torappu_CharacterData",
    UNIEQUIP_DATA: "uniequip_data",
    UNIEQUIP_TABLE: "uniequip_table" => "clz_Torappu_UniEquipTable",
    ZONE_TABLE: "zone_table" => "clz_Torappu_ZoneTable",
}

macro_rules! record_accessors {
    ($($method:ident($table:ident, $($field:ident = )? $name:literal);)+) => {
        $($(pub const $field: &str = $name;)?)+

        impl crate::Package {
            $(
                pub fn $method(&self, id: &str) -> Option<crate::Record<'_>> {
                    self.record($table, $name, id)
                }
            )+
        }
    };
}

record_accessors! {
    activity_info(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO = "BasicInfo");
    building_room(BUILDING_TABLE, ROOMS_CONTAINER = "Rooms");
    building_layout(BUILDING_TABLE, "Layouts");
    character(CHARACTER_TABLE, CHARS_CONTAINER = "Characters");
    character_patch(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER = "PatchChars");
    patch_info(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER = "Infos");
    enemy_data(ENEMY_HANDBOOK_TABLE, "EnemyData");
    gacha_pool(GACHA_TABLE, "GachaPoolClient");
    item(ITEM_TABLE, ITEMS_CONTAINER = "Items");
    exp_item(ITEM_TABLE, EXP_ITEMS_CONTAINER = "ExpItems");
    ap_supply(ITEM_TABLE, "ApSupplies");
    item_pack(ITEM_TABLE, "ItemPackInfos");
    collection_info(ITEM_TABLE, "UniCollectionInfo");
    medal(MEDAL_TABLE, MEDAL_CONTAINER = "MedalList");
    mission(MISSION_TABLE, "Missions");
    replication(REPLICATE_TABLE, "Replications");
    retro_activity(RETRO_TABLE, RETRO_ACT_LIST = "RetroActList");
    retro_stage(RETRO_TABLE, RETRO_STAGE_LIST = "StageList");
    rogue_detail(RLV2_TABLE, "Details");
    rogue_module(RLV2_TABLE, "Modules");
    rogue_topic(RLV2_TABLE, "Topics");
    skill(SKILL_TABLE, "Skills");
    skin(SKIN_TABLE, SKINS_CONTAINER = "CharSkins");
    stage(STAGE_TABLE, STAGES_CONTAINER = "Stages");
    stage_valid_info(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER = "StageValidInfo");
    story_review(STORY_REVIEW_TABLE, REVIEWS_CONTAINER = "StoryReviews");
    story(STORY_TABLE, STORIES_CONTAINER = "Stories");
    equipment(UNIEQUIP_TABLE, "EquipDict");
    zone_valid_info(ZONE_TABLE, "ZoneValidInfo");
}

impl crate::Record<'_> {
    pub fn is_obtainable_operator(&self, id: &str) -> bool {
        id.starts_with("char_") && self.bool("IsNotObtainable") == Some(false)
    }
}

impl crate::Package {
    pub fn character_or_patch(&self, id: &str) -> Option<crate::Record<'_>> {
        self.character(id).or_else(|| self.character_patch(id))
    }

    pub fn rogue_root(&self) -> Option<crate::Record<'_>> {
        self.root(RLV2_TABLE)
    }

    pub fn activity_data(&self) -> Option<crate::Record<'_>> {
        self.root(ACTIVITY_TABLE)?.table("Activity")
    }
}

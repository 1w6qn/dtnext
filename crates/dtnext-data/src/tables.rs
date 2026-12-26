//! 发布清单只列出表文件和顶层索引。根类型由客户端表定义指定，不能从文件名拼出。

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

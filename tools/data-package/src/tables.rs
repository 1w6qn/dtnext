pub(crate) const TABLE_NAMES: &[&str] = &[
    "activity_table",
    "arkvent_table",
    "audio_data",
    "battle_equip_table",
    "building_data",
    "building_local_data",
    "campaign_table",
    "chapter_table",
    "char_master_table",
    "char_meta_table",
    "char_patch_table",
    "character_table",
    "charm_table",
    "charword_table",
    "checkin_table",
    "climb_tower_table",
    "clue_data",
    "cooperate_battle_table",
    "crisis_table",
    "crisis_v2_table",
    "display_meta_table",
    "enemy_database",
    "enemy_handbook_table",
    "ep_breakbuff_table",
    "extra_battlelog_table",
    "favor_table",
    "gacha_table",
    "gamedata_const",
    "handbook_info_table",
    "handbook_table",
    "handbook_team_table",
    "hotupdate_meta_table",
    "init_text",
    "item_table",
    "legion_mode_buff_table",
    "level_script_table",
    "main_text",
    "medal_table",
    "meta_ui_table",
    "mission_table",
    "open_server_table",
    "player_avatar_table",
    "range_table",
    "replicate_table",
    "retro_table",
    "roguelike_table",
    "roguelike_topic_table",
    "sandbox_perm_table",
    "sandbox_table",
    "shop_client_table",
    "skill_table",
    "skin_table",
    "special_operator_table",
    "stage_table",
    "story_review_meta_table",
    "story_review_table",
    "story_table",
    "tech_buff_table",
    "tip_table",
    "token_table",
    "uniequip_data",
    "uniequip_table",
    "zone_table",
];

/// 归一化：TextAsset 名可能是「表名 + 6 位 hex」；命中白名单返回表名。
pub(crate) fn canonical_table(name: &str) -> Option<&'static str> {
    let base = if name.len() > 6 {
        let tail = &name[name.len() - 6..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_hexdigit()) {
            &name[..name.len() - 6]
        } else {
            name
        }
    } else {
        name
    };
    TABLE_NAMES.iter().find(|t| **t == base).copied()
}

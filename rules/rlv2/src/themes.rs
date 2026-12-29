pub(crate) mod rogue_1;
pub(crate) mod rogue_2;
pub(crate) mod rogue_3;
pub(crate) mod rogue_4;
pub(crate) mod rogue_5;
pub(crate) mod rogue_6;

pub(super) use rogue_1::{
    battle as rogue_1_battle,
    endings as rogue_1_endings,
    opening as rogue_1_opening,
};
pub(super) use rogue_2::{
    archive as rogue_2_archive,
    battle as rogue_2_battle,
    commission as rogue_2_commission,
    difficulty as rogue_2_difficulty,
    events as rogue_2_events,
    modes as rogue_2_modes,
    progress as rogue_2_progress,
    story as rogue_2_story,
};
pub(super) use rogue_3::{
    chaos as rogue_3_chaos,
    exchange as rogue_3_exchange,
    modes as rogue_3_modes,
    progress as rogue_3_progress,
    story as rogue_3_story,
    totem as rogue_3_totem,
};
pub(super) use rogue_4::{
    challenge as rogue_4_challenge,
    era as rogue_4_era,
    mechanics as rogue_4_mechanics,
    progress as rogue_4_progress,
    refresh as rogue_4_refresh,
    relics as rogue_4_relics,
    rescue as rogue_4_rescue,
    story as rogue_4_story,
    upgrade as rogue_4_upgrade,
    weights as rogue_4_weights,
    wish as rogue_4_wish,
};
pub(super) use rogue_5::{
    battle as rogue_5_battle,
    copper as rogue_5_copper,
    mechanics as rogue_5_mechanics,
    progress as rogue_5_progress,
};
pub(super) use rogue_6::{
    bands as rogue_6_bands,
    battle as rogue_6_battle,
    difficulty as rogue_6_difficulty,
    effects as rogue_6_effects,
    mechanics as rogue_6_mechanics,
    opening as rogue_6_opening,
    progress as rogue_6_progress,
    relics::{
        self as rogue_6_relics, archive as rogue_6_relic_archive, exchange as rogue_6_relic_exchange,
    },
    scrap,
    story as rogue_6_story,
};

use super::{OriginalDefense, OriginalMilestone, OriginalOffense, OriginalSeason, OriginalStage, TABLE};
use dtnext_data::Package;
use dtnext_rules_core::activity::tables::verified_basic;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use std::sync::OnceLock;

pub(super) const ID: &str = "act1vecb";
const OFFENSE_COUNT: usize = 8;
const MILESTONE_COUNT: usize = 65;

fn stage_ids() -> &'static [String; 16] {
    static IDS: OnceLock<[String; 16]> = OnceLock::new();
    IDS.get_or_init(|| std::array::from_fn(|i| {
        if i < OFFENSE_COUNT { format!("{ID}_{:02}", i + 1) }
        else { format!("{ID}_sp{:02}", i + 1 - OFFENSE_COUNT) }
    }))
}

#[derive(PartialEq, Eq)]
struct Schedule {
    start: i64,
    end: i64,
    reward_end: i64,
    point_item: String,
    stages: Vec<OriginalStage>,
}

impl Schedule {
    // 国服 2.3.61 首开 (a6ef2955)。后续包删去了活动专表，有些包还裁掉了通用表。
    fn first_edition() -> Self {
        let start = 1_727_424_000;
        let second_wave = 1_727_899_200;
        let ids = stage_ids();
        let stages = ids.iter().enumerate().map(|(i, id)| OriginalStage {
            id,
            start: if i < 5 || (8..12).contains(&i) { start } else { second_wave },
            prerequisite: match i {
                0 => "main_03-08",
                1..OFFENSE_COUNT => &ids[i - 1],
                _ => &ids[0],
            }.to_owned(),
        }).collect();
        Self { start, end: 1_728_590_399, reward_end: 1_728_849_599,
            point_item: format!("{ID}_milestone_point"), stages }
    }

    fn from_tables(package: &Package) -> Option<Self> {
        let basic = verified_basic(package, ID, "VEC_BREAK")?;
        let items = package.record_string_list(TABLE, "ActivityItems", ID)?;
        if items.len() != 1 { return None; }
        let end = basic.i64("EndTime")?;
        let stages = stage_ids().iter().map(|id| {
            let row = package.record(STAGE_TABLE, STAGES_CONTAINER, id)?;
            let window = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, id)?;
            let unlock = row.list("UnlockCondition")?;
            if row.str("StageId")? != id || window.i64("EndTs")? != end || unlock.len() != 1 {
                return None;
            }
            let condition = unlock.table(0)?;
            if package.enum_name(dtnext_data::enums::PLAYER_BATTLE_RANK, condition.i64("CompleteState")?) != Some("PASS") {
                return None;
            }
            Some(OriginalStage { id, start: window.i64("StartTs")?,
                prerequisite: condition.str("StageId")?.to_owned() })
        }).collect::<Option<_>>()?;
        Some(Self { start: basic.i64("StartTime")?, end, reward_end: basic.i64("RewardEndTime")?,
            point_item: items.str(0)?.to_owned(), stages })
    }
}

// 仅保留初代专表独有的奖品分配。同一种奖品只定义一次，档位编号、积分和开放日由规则推导。
fn milestone_reward(tier: usize) -> RewardBundle {
    let (id, count, kind) = match tier {
        1 | 6 | 11 | 18 | 23 | 29 | 34 | 41 | 47 => ("4001", 10_000, "GOLD"),
        2 | 12 | 17 | 26 | 33 | 39 | 45 | 51 => ("30063", 2, "MATERIAL"),
        3 | 8 | 13 | 19 | 24 | 31 | 36 | 44 | 52 => ("2003", 10, "CARD_EXP"),
        4 | 9 | 16 | 21 | 27 | 32 | 38 | 46 => ("3302", 10, "MATERIAL"),
        5 | 25 | 40 | 50 => ("30115", 1, "MATERIAL"),
        7 | 14 | 22 | 28 | 37 | 42 | 48 | 53 => ("31013", 2, "MATERIAL"),
        10 | 43 => ("30044", 1, "MATERIAL"),
        15 => ("mod_unlock_token", 1, "MATERIAL"),
        20 | 49 => ("31024", 1, "MATERIAL"),
        30 | 54 => ("31054", 1, "MATERIAL"),
        35 => ("char_240_wyvern@game#4", 1, "CHAR_SKIN"),
        55 => ("avatar_activity_VEC1", 1, "PLAYER_AVATAR"),
        56..=MILESTONE_COUNT => ("4001", 5_000, "GOLD"),
        _ => unreachable!("unknown first-edition milestone"),
    };
    RewardBundle::new(id, count, kind)
}

pub(super) fn load(package: &Package) -> OriginalSeason {
    let first_edition = Schedule::first_edition();
    // 整组核对后才与固定首开奖励配套；不把其他版本、自定义关卡或残缺表混入历史赛季。
    let schedule = Schedule::from_tables(package).filter(|table| table == &first_edition)
        .unwrap_or(first_edition);
    let second_wave = schedule.stages[5].start;
    let mut stages = schedule.stages.into_iter();
    let offense = stages.by_ref().take(OFFENSE_COUNT).enumerate().map(|(i, stage)| {
        let (first, repeat) = match i { 0..=2 => (180, 50), 3..=4 => (200, 60),
            5..=6 => (220, 70), _ => (250, 80) };
        OriginalOffense { stage, level: i as i64 + 1, first, repeat }
    }).collect();
    let defense = stages.zip([(1, 1), (1, 5), (2, 8), (3, 3), (2, 2), (1, 6), (2, 4), (3, 7)])
        .map(|(stage, (limit, rune))| OriginalDefense { stage, limit,
            buff: format!("{ID}_rune{rune:02}") }).collect();
    let milestones = (1..=MILESTONE_COUNT).map(|tier| OriginalMilestone {
        id: format!("mileStone_{tier}"), points: 40 * tier as i64,
        available: if tier <= 40 { schedule.start } else { second_wave },
        reward: milestone_reward(tier),
    }).collect();
    OriginalSeason { start: schedule.start, end: schedule.end, reward_end: schedule.reward_end,
        point_item: schedule.point_item, offense, defense, milestones }
}

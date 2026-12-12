use dtnext_data::Package;

use super::{COIN, STAGE_PREFIX, stage_open};
use crate::activities::shared::sidestory::battle as side_battle;
use crate::battle::{COMPLETE_STATE, StandardBattleStage, seeded_stage_drop};
use crate::grant::RewardBundle;

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    battle_id: &str,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix(STAGE_PREFIX) else {
        return;
    };
    side_battle::clear_currency(first, normal, |id| id == COIN);
    if !stage_open(package, &stage.stage_id, started_at) {
        return;
    }
    // 首通旧磁带的件数见 PRTS r440192，关卡表只提供种类。
    let first_count = match suffix {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" | "ex05" | "ex06" => 60,
        "06" | "07" | "08" | "ex07" | "ex08" => 80,
        _ => return,
    };
    first.push(RewardBundle::new(COIN, first_count, "ACTIVITY_ITEM"));
    if suffix.len() != 2 {
        return;
    }
    // 二星旧磁带数量缺少样本，按常规活动结算为理智的一半。
    let count = if rank == COMPLETE_STATE {
        stage.ap_cost
    } else {
        stage.ap_cost / 2
    };
    normal.push(RewardBundle::new(COIN, count, "ACTIVITY_ITEM"));
    if rank == COMPLETE_STATE {
        roll_materials(suffix, &stage.stage_id, battle_id, normal);
    }
}

fn roll_materials(suffix: &str, stage: &str, battle_id: &str, normal: &mut Vec<RewardBundle>) {
    // 企鹅物流国服单场样本。SR-3 保留两种素材的联合数量分布。
    if suffix == "03" {
        const SR3: [(i64, i64, u64); 9] = [
            (1, 0, 436),
            (1, 1, 584),
            (2, 0, 69),
            (2, 1, 81),
            (2, 2, 9),
            (3, 0, 2),
            (3, 1, 3),
            (3, 2, 4),
            (3, 3, 1),
        ];
        normal.retain(|reward| !matches!(reward.id.as_str(), "30032" | "30022"));
        let mut roll = seeded_stage_drop(battle_id, stage, 1000) % 1189;
        for (sugar, polyester, weight) in SR3 {
            if roll < weight {
                normal.push(RewardBundle::new("30032", sugar, "MATERIAL"));
                if polyester > 0 {
                    normal.push(RewardBundle::new("30022", polyester, "MATERIAL"));
                }
                break;
            }
            roll -= weight;
        }
        return;
    }
    // 其余关卡的普通素材按国服矩阵每万次掉落率取样。
    let entries: &[(&str, u64)] = match suffix {
        "01" => &[
            ("30011", 6293),
            ("30021", 4199),
            ("30031", 4176),
            ("30041", 3342),
            ("30051", 3349),
            ("30061", 2528),
        ],
        "02" => &[
            ("30011", 6252),
            ("30021", 4143),
            ("30031", 4140),
            ("30041", 3335),
            ("30051", 3296),
            ("30061", 2516),
        ],
        "04" => &[("30032", 5584), ("30042", 8907)],
        "05" => &[("30022", 5562), ("30062", 6712)],
        "06" => &[("31073", 6480)],
        "07" => &[("31053", 7018)],
        "08" => &[("30043", 7780)],
        _ => return,
    };
    normal.retain(|reward| !entries.iter().any(|&(id, _)| id == reward.id));
    for (index, &(id, rate)) in entries.iter().enumerate() {
        if seeded_stage_drop(battle_id, stage, 1000 + index) % 10_000 < rate {
            normal.push(RewardBundle::new(id, 1, "MATERIAL"));
        }
    }
}

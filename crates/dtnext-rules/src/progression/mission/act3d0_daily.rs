use dtnext_data::Package;
use dtnext_state::PlayerState;

use super::{
    game_day_key, last_refresh_ts, meta_of, param_at, progress_of, state_of, target_of, write_node,
    GroupDef, MissionDef, PeriodRewardDef, RewardBundle, RuleError, MISSION_STATE_ACTIVE,
};
use crate::ext::{ext_get_i64, ext_remove, ext_set_i64};

pub(super) const GROUP: &str = "daily_g_3";
pub(super) const REWARD_GROUP: &str = "reward_daily_g_3";
const DAILY: &str = "DAILY";
const START: i64 = 1_566_936_000;
const END: i64 = 1_568_059_199;
const COUNTERS: &[&str] = &["mission", "act3d0Daily"];
const STAGES: &str = "a003_01^a003_02^a003_03^a003_04^a003_05^a003_06^a003_07^a003_08^a003_f01^a003_f02^a003_f03^a003_f04^a003_ex01^a003_ex02^a003_ex03^a003_ex04^a003_ex05^a003_ex06";

struct MissionChain {
    first: usize,
    template: &'static str,
    branch: &'static str,
    condition: Option<&'static str>,
    tiers: &'static [(i64, i64)],
}

// Official CN mission_table 19-08-28-13-20-50-3eda8c, archive 7dfa6b30e6c258275b99dea7e5c78ca635aec098.
// Tier pairs are the cumulative target and the daily mission points awarded on confirmation.
const CHAINS: &[MissionChain] = &[
    MissionChain {
        first: 301,
        template: "CompleteStageAct",
        branch: "0",
        condition: Some(STAGES),
        tiers: &[(1, 1), (3, 1), (8, 2)],
    },
    MissionChain {
        first: 304,
        template: "Act3d0GainPoint",
        branch: "0",
        condition: None,
        tiers: &[(50, 1), (100, 1), (200, 2)],
    },
    MissionChain {
        first: 307,
        template: "CostETStageItem",
        branch: "0",
        condition: Some("et_ObsidianPass"),
        tiers: &[(5, 1), (10, 1), (20, 2)],
    },
    MissionChain {
        first: 310,
        template: "Act3d0Gacha",
        branch: "0",
        condition: None,
        tiers: &[(10, 1), (20, 1), (40, 2)],
    },
    MissionChain {
        first: 313,
        template: "StageWithEnemyKill",
        branch: "1",
        condition: None,
        tiers: &[(200, 1), (400, 1), (600, 2)],
    },
    MissionChain {
        first: 316,
        template: "ReceiveSocialPoint",
        branch: "1",
        condition: None,
        tiers: &[(1, 1)],
    },
    MissionChain {
        first: 317,
        template: "BuyShopItem",
        branch: "1",
        condition: None,
        tiers: &[(1, 1)],
    },
    MissionChain {
        first: 318,
        template: "NormalGacha",
        branch: "0",
        condition: Some("-1"),
        tiers: &[(1, 1), (3, 2)],
    },
    MissionChain {
        first: 320,
        template: "GainIntimacy",
        branch: "0",
        condition: None,
        tiers: &[(5, 1)],
    },
    MissionChain {
        first: 321,
        template: "ManufactureItem",
        branch: "1",
        condition: None,
        tiers: &[(1, 1)],
    },
    MissionChain {
        first: 322,
        template: "DeliveryOrder",
        branch: "1",
        condition: None,
        tiers: &[(1, 1)],
    },
    MissionChain {
        first: 323,
        template: "RecoverCharBaseAp",
        branch: "0",
        condition: None,
        tiers: &[(3, 1)],
    },
];

const OBSIDIAN: &str = "ACTIVITY_ITEM";
const TICKET: &str = "ET_STAGE";
const RECRUIT: (&str, &str, i64) = ("TKT_RECRUIT", "7001", 1);
const REWARD_ROWS: &[(i64, &[(&str, &str, i64)])] = &[
    (1, &[(OBSIDIAN, "token_Obsidian", 10)]),
    (2, &[(TICKET, "et_ObsidianPass", 10)]),
    (2, &[(OBSIDIAN, "token_Obsidian", 20)]),
    (2, &[(TICKET, "et_ObsidianPass", 20)]),
    (2, &[(OBSIDIAN, "token_Obsidian", 20), RECRUIT]),
    (
        2,
        &[
            (TICKET, "et_ObsidianPass", 20),
            ("DIAMOND_SHD", "4003", 100),
        ],
    ),
    (3, &[(OBSIDIAN, "token_Obsidian", 30), RECRUIT]),
    (
        3,
        &[(TICKET, "et_ObsidianPass", 30), ("MATERIAL", "3401", 60)],
    ),
    (
        3,
        &[(OBSIDIAN, "token_Obsidian", 40), ("MATERIAL", "4006", 5)],
    ),
];

pub(super) fn in_period(now: i64) -> bool {
    (START..=END).contains(&now)
}

pub(super) fn mission(id: &str) -> Option<MissionDef> {
    let number = id.strip_prefix("daily_")?.parse::<usize>().ok()?;
    let chain = CHAINS
        .iter()
        .find(|chain| (chain.first..chain.first + chain.tiers.len()).contains(&number))?;
    let tier = number - chain.first;
    let (target, periodical_point) = chain.tiers[tier];
    let mut param = vec![chain.branch.to_owned()];
    param.extend(chain.condition.map(str::to_owned));
    param.push(target.to_string());
    Some(MissionDef {
        id: format!("daily_{number}"),
        ty: DAILY.to_owned(),
        template: chain.template.to_owned(),
        template_type: chain.branch.to_owned(),
        param,
        pre_mission_ids: (tier > 0)
            .then(|| format!("daily_{}", number - 1))
            .into_iter()
            .collect(),
        mission_group: GROUP.to_owned(),
        periodical_point,
        count_end_ts: -1,
        ..MissionDef::default()
    })
    .filter(|meta| meta.id == id)
}

pub(super) fn group(id: &str) -> Option<GroupDef> {
    (id == GROUP).then(|| GroupDef {
        ty: DAILY.to_owned(),
        mission_ids: (301..=323)
            .map(|number| format!("daily_{number}"))
            .collect(),
        start_ts: -1,
        end_ts: -1,
        ..GroupDef::default()
    })
}

pub(super) fn rewards() -> impl Iterator<Item = (i64, PeriodRewardDef)> {
    REWARD_ROWS.iter().enumerate().map(|(index, (cost, rows))| {
        (
            index as i64 + 1,
            PeriodRewardDef {
                id: format!("reward_daily_{}", 17 + index),
                cost: *cost,
                group_id: REWARD_GROUP.to_owned(),
                rewards: rows
                    .iter()
                    .map(|&(ty, id, count)| RewardBundle::new(id, count, ty))
                    .collect(),
                ..PeriodRewardDef::default()
            },
        )
    })
}

pub(super) fn reset(state: &mut PlayerState, last: i64, now: i64) -> Result<usize, RuleError> {
    let mut changed = usize::from(ext_remove(state, COUNTERS)?);
    if in_period(last) && !in_period(now) {
        for id in group(GROUP).into_iter().flat_map(|group| group.mission_ids) {
            changed +=
                usize::from(state.remove_value_with_delta(&["mission", "missions", DAILY, &id])?);
        }
        for (_, reward) in rewards() {
            changed += usize::from(state.remove_value_with_delta(&[
                "mission",
                "missionRewards",
                "rewards",
                DAILY,
                &reward.id,
            ])?);
        }
        changed +=
            usize::from(state.remove_value_with_delta(&["mission", "missionGroups", GROUP])?);
    }
    Ok(changed)
}

fn counter_path(template: &str) -> [&str; 3] {
    [COUNTERS[0], COUNTERS[1], template]
}

pub(super) fn cumulative(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    if meta.mission_group != GROUP {
        return None;
    }
    ext_get_i64(state, &counter_path(&meta.template)).map(|value| value.min(target_of(meta)))
}

pub(super) fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    delta: i64,
    accept: &dyn Fn(&MissionDef) -> bool,
) -> Result<usize, RuleError> {
    let last = last_refresh_ts(state);
    if delta <= 0 || !in_period(now) || game_day_key(last) != game_day_key(now) {
        return Ok(0);
    }
    let Some(chain) = CHAINS.iter().find(|chain| chain.template == template) else {
        return Ok(0);
    };
    let head = format!("daily_{}", chain.first);
    if state_of(state, DAILY, &head) == 0 {
        return Ok(0);
    }
    let mut current = ext_get_i64(state, &counter_path(template)).unwrap_or(0);
    let mut active = None;
    let mut cap = 0;
    for number in chain.first..chain.first + chain.tiers.len() {
        let id = format!("daily_{number}");
        let Some(meta) =
            meta_of(pkg, &id).filter(|meta| meta.mission_group == GROUP && accept(meta))
        else {
            return Ok(0);
        };
        let progress = progress_of(state, &meta)
            .first()
            .map_or(0, |(_, value)| *value);
        current = current.max(progress);
        cap = cap.max(target_of(&meta));
        if state_of(state, DAILY, &id) == MISSION_STATE_ACTIVE {
            active = Some((meta, progress));
        }
    }
    let Some((meta, progress)) = active else {
        return Ok(0);
    };
    let value = current.saturating_add(delta).min(cap);
    let counter_changed = value > current && ext_set_i64(state, &counter_path(template), value)?;
    let target = target_of(&meta);
    let progress = progress.max(value.min(target));
    let node_changed = write_node(state, &meta, MISSION_STATE_ACTIVE, target, progress)?;
    Ok(usize::from(counter_changed || node_changed))
}

pub(super) fn stage_matches(meta: &MissionDef, stage_id: &str, now: i64) -> bool {
    let stages = param_at(meta, 1);
    stages.split('^').any(|id| id == stage_id)
        || (now >= crate::act3d0::battle::ORIGINAL_EX_OPEN
            && stage_id.strip_suffix("#f#").is_some_and(|base| {
                base.starts_with("a003_ex") && stages.split('^').any(|id| id == base)
            }))
}

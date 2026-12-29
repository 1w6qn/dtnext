use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use serde::Deserialize;

/// 活动赛季的个人累计数，由对应玩法的分片结算写入。每项包含导入时可恢复的基线。
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Totals {
    wins: Option<i64>,
    stamps: i64,
    enemies: i64,
    raft_wings: i64,
    defended_waves: i64,
    reverse_games: i64,
    titles: i64,
    photos: i64,
    likes_sent: i64,
    games: i64,
    raft_blocks: i64,
    likes_received: i64,
    assisted_players: i64,
}

pub fn personal(
    state: &mut PlayerState,
    content: &super::Content,
) -> RuleResult<([i64; 9], [i64; 6])> {
    // 把单人导入值作为后续结算的起点。只在展示时取较大值会吞掉导入后的新增进度。
    let (stats, share) = super::imported_stats(state, content);
    for (field, baseline) in [
        ("wins", stats[0]),
        ("stamps", stats[1].max(share[3])),
        ("enemies", stats[2]),
        ("raftWings", stats[3]),
        ("defendedWaves", stats[4].max(share[4])),
        ("reverseGames", stats[5]),
        ("titles", stats[6]),
        ("photos", stats[7]),
        ("likesSent", stats[8]),
        ("games", share[0]),
        ("raftBlocks", share[1]),
        ("likesReceived", share[2]),
        ("assistedPlayers", share[5]),
    ] {
        let path = ["dnExt", "teamQuestStats", &content.target_id, field];
        if baseline > 0 && baseline > state.get_i64_or_zero(&path) {
            state.set_i64(&path, baseline)?;
        }
    }
    Ok(read(state, &content.target_id))
}

pub(in crate::multiplayer) fn read(state: &mut PlayerState, target_id: &str) -> ([i64; 9], [i64; 6]) {
    let totals: Totals = state
        .get(&["dnExt", "teamQuestStats", target_id])
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let (rated, perfect, stamps) = stage_records(state, target_id);
    let title_path = [
        "activity",
        "MULTIPLAY_V3",
        target_id,
        "collection",
        "title",
        "unlock",
    ];
    let titles = state.get(&title_path).map_or(0, |unlocked| {
        unlocked.array_items()
            .filter_map(Value::as_str)
            .filter(|id| !matches!(*id, "" | "title_id_100" | "title_id_200"))
            .collect::<BTreeSet<_>>()
            .len() as i64
    });
    let photos = photo_count(state, target_id);
    let info = |state: &mut PlayerState, field| {
        state.get_i64_or_zero(&["activity", "MULTIPLAY_V3", target_id, "collection", "info", field])
    };
    let stamps = totals.stamps.max(stamps);
    let defended_waves = totals.defended_waves.max(0);
    (
        [
            totals.wins.unwrap_or(perfect),
            stamps,
            totals.enemies.max(0),
            totals.raft_wings.max(0),
            defended_waves,
            totals.reverse_games.max(0),
            totals.titles.max(titles),
            totals.photos.max(photos),
            totals.likes_sent.max(0),
        ],
        [
            totals.games.max(info(state, "finishCnt")).max(rated),
            totals.raft_blocks.max(0),
            totals.likes_received.max(info(state, "likeCnt")).max(0),
            stamps,
            defended_waves,
            totals.assisted_players.max(info(state, "mentorCnt")).max(0),
        ],
    )
}

fn stage_records(state: &mut PlayerState, target_id: &str) -> (i64, i64, i64) {
    let stages = state.get(&["activity", "MULTIPLAY_V3", target_id, "stage"]).unwrap_or_default();
    let mut rated = 0;
    let mut perfect = 0;
    let mut stamps = 0;
    let prefix = format!("{target_id}_");
    for (id, stage) in stages.object_entries() {
        if !id.strip_prefix(&prefix).is_some_and(|stage| !stage.starts_with("tr")) {
            continue;
        }
        // 未达成后续阶段目标时仍会保留印章，导入档只有满印章成绩可以直接确认通关。
        let best = stage["star"].i64_or_zero();
        if (1..=3).contains(&best) {
            rated += 1;
            perfect += i64::from(best == 3);
            stamps += best;
        }
    }
    (rated, perfect, stamps)
}

pub(in crate::multiplayer) fn photo_count(state: &mut PlayerState, target_id: &str) -> i64 {
    let templates = ["activity", "MULTIPLAY_V3", target_id, "collection", "photo", "template"];
    state.object_keys(&templates).unwrap_or_default().iter()
        .map(|template| state.object_len(&[
            "activity", "MULTIPLAY_V3", target_id, "collection", "photo", "template", template,
        ]).unwrap_or_default() as i64)
        .sum()
}

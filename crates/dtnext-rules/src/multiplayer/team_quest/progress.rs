use std::collections::BTreeSet;

use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::Value;

/// 活动赛季的个人累计数，由对应玩法的分片结算写入。每项包含导入时可恢复的基线。
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Totals {
    wins: i64,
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

pub fn read(state: &mut PlayerState, target_id: &str) -> ([i64; 9], [i64; 6]) {
    let totals: Totals = state
        .get(&["dnExt", "teamQuestStats", target_id])
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let (wins, stamps) = stage_records(state, target_id);
    let title_path = [
        "activity",
        "MULTIPLAY_V3",
        target_id,
        "collection",
        "title",
        "unlock",
    ];
    let titles = state.get(&title_path).map_or(0, |unlocked| {
        unlocked
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| !matches!(*id, "" | "title_id_100" | "title_id_200"))
            .collect::<BTreeSet<_>>()
            .len() as i64
    });
    let photos = photo_count(state, target_id);
    let info = |state: &mut PlayerState, field| {
        state
            .get_i64(&[
                "activity",
                "MULTIPLAY_V3",
                target_id,
                "collection",
                "info",
                field,
            ])
            .unwrap_or_default()
    };
    let stamps = totals.stamps.max(stamps);
    let defended_waves = totals.defended_waves.max(0);
    (
        [
            totals.wins.max(wins),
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
            totals.games.max(info(state, "finishCnt")).max(wins),
            totals.raft_blocks.max(0),
            totals.likes_received.max(info(state, "likeCnt")).max(0),
            stamps,
            defended_waves,
            totals.assisted_players.max(info(state, "mentorCnt")).max(0),
        ],
    )
}

fn stage_records(state: &mut PlayerState, target_id: &str) -> (i64, i64) {
    let stages = state.get(&["activity", "MULTIPLAY_V3", target_id, "stage"]);
    let mut wins = 0;
    let mut stamps = 0;
    for (id, stage) in stages
        .as_ref()
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let Some(stage_id) = id
            .strip_prefix(target_id)
            .and_then(|id| id.strip_prefix('_'))
        else {
            continue;
        };
        if stage_id.starts_with("tr") {
            continue;
        }
        // 每关只存最好成绩。finishTimes 的胜负口径未确认，不能据此补回重复通关。
        let best = stage
            .get("star")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        if (1..=3).contains(&best) {
            wins += 1;
            stamps += best;
        }
    }
    (wins, stamps)
}

fn photo_count(state: &mut PlayerState, target_id: &str) -> i64 {
    let base = [
        "activity",
        "MULTIPLAY_V3",
        target_id,
        "collection",
        "photo",
        "template",
    ];
    state
        .object_keys(&base)
        .unwrap_or_default()
        .iter()
        .map(|template| {
            state
                .object_keys(&[
                    base[0], base[1], base[2], base[3], base[4], base[5], template,
                ])
                .map_or(0, |photos| photos.len() as i64)
        })
        .sum()
}

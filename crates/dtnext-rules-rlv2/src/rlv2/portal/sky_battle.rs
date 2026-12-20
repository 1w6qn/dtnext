use crate::rlv2::*;
use base64::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

const MAX_ZIP_SIZE: usize = 16 * 1024;
const MAX_JSON_SIZE: usize = 32 * 1024;
const MAX_ACTIONS: usize = 256;
const MAX_COUNT: i32 = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkyBattleSnapshot {
    entry: String,
    actions: Vec<[i32; 5]>,
}

#[derive(Serialize, Deserialize)]
struct ClientSnapshot {
    #[serde(rename = "actionKill")]
    action_kill: Vec<[i32; 5]>,
}

#[derive(Serialize, Deserialize)]
struct NodeBattle {
    stage: String,
    seed: i32,
    snapshot: Option<SkyBattleSnapshot>,
}

pub(in crate::rlv2) fn counts(report: &Value) -> Option<[i32; 2]> {
    let extra = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = extra
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, count)| (key.as_str(), count));
    let pairs = extra
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["Key"].as_str()?, &row["Value"])));
    let mut killed_by_enemy = BTreeMap::new();
    let mut total = 0;
    for (key, count) in keyed.chain(pairs) {
        let Some(count) = count
            .as_i64()
            .and_then(|count| i32::try_from(count).ok())
            .filter(|count| (0..=MAX_COUNT).contains(count))
        else {
            continue;
        };
        let mut parts = key.split(',');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some("SIMPLE"), Some(_), Some("sky_total_count"), None) => total = total.max(count),
            (Some("SIMPLE"), Some(enemy), Some("sky_kill_count"), None) => {
                let recorded = killed_by_enemy.entry(enemy).or_insert(0);
                *recorded = (*recorded).max(count);
            }
            _ => {}
        }
    }
    let killed = killed_by_enemy
        .into_values()
        .fold(0_i32, i32::saturating_add);
    (total > 0 && killed <= total).then_some([killed, total])
}

pub(in crate::rlv2) fn decode(encoded: &str) -> Option<SkyBattleSnapshot> {
    if encoded.len() > MAX_ZIP_SIZE.div_ceil(3) * 4 {
        return None;
    }
    let bytes = BASE64_STANDARD.decode(encoded).ok()?;
    if bytes.len() > MAX_ZIP_SIZE {
        return None;
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    if zip.len() != 1 {
        return None;
    }
    let mut file = zip.by_index(0).ok()?;
    let entry = file.name().to_owned();
    if !file.is_file() || entry.is_empty() || entry.len() > 64 || file.size() > MAX_JSON_SIZE as u64
    {
        return None;
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_JSON_SIZE as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_JSON_SIZE {
        return None;
    }
    let parsed: ClientSnapshot = dtnext_json::from_slice(&bytes).ok()?;
    if parsed.action_kill.is_empty() || parsed.action_kill.len() > MAX_ACTIONS {
        return None;
    }
    let mut actions = BTreeMap::new();
    for [sub, wave, fragment, action, count] in parsed.action_kill {
        if !(-1..=MAX_COUNT).contains(&sub)
            || ![wave, fragment, action]
                .into_iter()
                .all(|index| (0..=MAX_COUNT).contains(&index))
            || !(1..=MAX_COUNT).contains(&count)
            || actions
                .insert([sub, wave, fragment, action], count)
                .is_some()
        {
            return None;
        }
    }
    Some(SkyBattleSnapshot {
        entry,
        actions: rows(actions),
    })
}

fn rows(actions: BTreeMap<[i32; 4], i32>) -> Vec<[i32; 5]> {
    actions
        .into_iter()
        .map(|([sub, wave, fragment, action], count)| [sub, wave, fragment, action, count])
        .collect()
}

fn encode(snapshot: &SkyBattleSnapshot) -> Result<String, RuleError> {
    let encode_error = |error: &dyn std::fmt::Display| {
        RuleError::internal(format!("岁兽残识战斗快照编码失败：{error}"))
    };
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file(&snapshot.entry, options)
        .map_err(|error| encode_error(&error))?;
    let contents = serde_json::to_vec(&ClientSnapshot {
        action_kill: snapshot.actions.clone(),
    })
    .map_err(|error| encode_error(&error))?;
    zip.write_all(&contents)
        .map_err(|error| encode_error(&error))?;
    let bytes = zip
        .finish()
        .map_err(|error| encode_error(&error))?
        .into_inner();
    Ok(BASE64_STANDARD.encode(bytes))
}

fn node_battle(
    state: &mut PlayerState,
    path: &[&str],
    stage: &str,
) -> Result<Option<NodeBattle>, RuleError> {
    Ok(crate::ext::ext_read::<NodeBattle>(state, path)?.filter(|battle| battle.stage == stage))
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    zone: &str,
    node: &str,
    stage: &str,
    now: i64,
    battle: &mut Value,
) -> Result<(), RuleError> {
    let path = ["rlv2", "run", "sky", "battles", zone, node];
    let node_battle = match node_battle(state, &path, stage)? {
        Some(battle) => battle,
        None => {
            let roll = seed(now, "rogue_5", &format!("sky-battle|{zone}|{node}|{stage}"));
            let battle = NodeBattle {
                stage: stage.to_owned(),
                seed: ((roll % i32::MAX as u64) as i32).max(1),
                snapshot: None,
            };
            crate::ext::ext_set(state, &path, json!(battle))?;
            battle
        }
    };
    battle["seed"] = json!(node_battle.seed);
    battle["battleFailDisplay"] = json!(1);
    if let Some(snapshot) = &node_battle.snapshot {
        battle["battleSnapshot"] = json!(encode(snapshot)?);
    }
    Ok(())
}

pub(in crate::rlv2) fn settle(
    state: &mut PlayerState,
    zone: i64,
    node: &str,
    stage: &str,
    attempt: Option<&SkyBattleSnapshot>,
    counts: Option<[i32; 2]>,
    victory: bool,
) -> Result<(), RuleError> {
    let zone = zone.to_string();
    let path = ["rlv2", "run", "sky", "battles", &zone, node];
    let Some(mut previous) = node_battle(state, &path, stage)? else {
        return Ok(());
    };
    let progress_path = [
        "rlv2",
        "current",
        "module",
        "sky",
        "zones",
        &zone,
        "nodes",
        node,
        "battleProgress",
    ];
    let progress: Option<[i32; 2]> = match state.get(&progress_path) {
        None => None,
        Some(Value::Array(values)) if values.is_empty() => None,
        Some(value) => Some(serde_json::from_value(value)?),
    };
    let next = match (progress, counts) {
        (Some([remaining, total]), Some([killed, _])) => {
            Some([remaining.saturating_sub(killed).max(0), total])
        }
        (None, Some([killed, total])) => Some([total - killed, total]),
        (progress, None) => progress,
    };
    if let Some([remaining, total]) = next {
        state.set_value(
            &progress_path,
            json!([if victory { 0 } else { remaining }, total]),
        )?;
    }
    if victory {
        crate::ext::ext_remove(state, &path)?;
        return Ok(());
    }
    let Some(attempt) = attempt else {
        return Ok(());
    };
    // 客户端只序列化本次尝试的 m_killedEnemies，并在下次开战时读取累计值。
    let mut actions = BTreeMap::new();
    if let Some(snapshot) = previous.snapshot {
        for [sub, wave, fragment, action, count] in snapshot.actions {
            actions.insert([sub, wave, fragment, action], count);
        }
    }
    for &[sub, wave, fragment, action, count] in &attempt.actions {
        let total = actions
            .entry([sub, wave, fragment, action])
            .or_insert(0_i32);
        *total = total.saturating_add(count).min(MAX_COUNT);
    }
    if actions.len() <= MAX_ACTIONS {
        previous.snapshot = Some(SkyBattleSnapshot {
            entry: attempt.entry.clone(),
            actions: rows(actions),
        });
        crate::ext::ext_set(state, &path, json!(previous))?;
    }
    Ok(())
}

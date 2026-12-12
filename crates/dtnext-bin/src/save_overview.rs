use base64::Engine as _;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn operator_details(package: &dtnext_data::Package) -> BTreeMap<String, Value> {
    const CHARACTERS: (&str, &str) = ("character_table", "Characters");
    const FORMS: (&str, &str) = ("char_patch_table", "PatchChars");
    let stars = |record: &dtnext_data::Record<'_>| {
        record
            .i64("Rarity")
            .filter(|n| (0..=5).contains(n))
            .map(|n| n + 1)
    };
    let mut base_stars = BTreeMap::new();
    let mut result = BTreeMap::new();

    for (table, container) in [CHARACTERS, FORMS] {
        for id in package
            .keys(table, container)
            .into_iter()
            .flatten()
            .take(20_000)
        {
            let Some(row) = package.record(table, container, &id) else {
                continue;
            };
            // CharacterData in shipped PC packages stores one ProfessionID bit,
            // including base characters (e.g. CASTER is 1 << 5, not category 6).
            let profession = row
                .i64("Profession")
                .filter(|mask| *mask > 0 && mask.count_ones() == 1)
                .and_then(|mask| {
                    package.enum_name(
                        "enum__Torappu_ProfessionID",
                        i64::from(mask.trailing_zeros()),
                    )
                })
                .map(str::to_owned)
                .or_else(|| dtnext_rules::char_profession(package, &id));
            let branch = row.str("SubProfessionId").filter(|id| !id.is_empty());
            let branch_name = branch.and_then(|branch| {
                package
                    .record("uniequip_table", "SubProfDict", branch)?
                    .str("SubProfessionName")
                    .filter(|name| !name.is_empty())
            });
            let rarity = base_stars.get(&id).copied().or_else(|| stars(&row));
            if (table, container) == CHARACTERS {
                if let (Some(value), Some(templates)) = (
                    rarity,
                    package
                        .record("char_patch_table", "Infos", &id)
                        .and_then(|row| row.list("TmplIds")),
                ) {
                    for template in (0..templates.len()).filter_map(|idx| templates.str(idx)) {
                        base_stars.insert(template.to_owned(), value);
                    }
                }
            }
            result.insert(
                id,
                json!({
                    "profession": profession, "branch": branch, "branchName": branch_name,
                    "stars": rarity,
                }),
            );
        }
    }
    result
}

fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn instance(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|id| *id > 0)
}

fn stage_names(package: &dtnext_data::Package) -> BTreeMap<String, String> {
    package
        .keys("stage_table", "Stages")
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(|id| {
            let row = package.record("stage_table", "Stages", &id)?;
            let code = row.str("Code").filter(|value| !value.is_empty());
            let name = row.str("Name").filter(|value| !value.is_empty());
            let label = match (code, name) {
                (Some(code), Some(name)) if code != name => format!("{code} · {name}"),
                (Some(value), _) | (_, Some(value)) => value.to_owned(),
                _ => return None,
            };
            Some((id, label))
        })
        .collect()
}

pub fn print_display_catalog(path: &Path) -> Result<()> {
    let package = dtnext_data::Package::open(path)?;
    let labels = |table, container| -> std::collections::BTreeMap<String, String> {
        package
            .keys(table, container)
            .into_iter()
            .flatten()
            .take(20_000)
            .filter_map(|id| {
                let name = package.record(table, container, &id)?.str("Name")?;
                (!name.is_empty()).then(|| (id.to_string(), name.to_owned()))
            })
            .collect()
    };
    let skill_names: BTreeMap<_, _> = package
        .keys("skill_table", "Skills")
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(|id| {
            let name = package
                .record("skill_table", "Skills", &id)?
                .list("Levels")?
                .table(0)?
                .str("Name")?;
            (!name.is_empty()).then(|| (id, name.to_owned()))
        })
        .collect();
    let module_names: BTreeMap<_, _> = package
        .keys("uniequip_table", "EquipDict")
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(|id| {
            let name = package
                .record("uniequip_table", "EquipDict", &id)?
                .str("UniEquipName")?;
            (!name.is_empty()).then(|| (id, name.to_owned()))
        })
        .collect();
    let item_icons: std::collections::BTreeMap<_, _> = package
        .keys("item_table", "Items")
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(|id| {
            let icon = package.record("item_table", "Items", &id)?.str("IconId")?;
            (!icon.is_empty() && icon != id).then(|| (id, icon.to_owned()))
        })
        .collect();
    let item_types: std::collections::BTreeMap<_, _> = package
        .keys("item_table", "Items")
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(|id| {
            let kind = dtnext_rules::item::item_type_name(&package, &id)?;
            Some((id, kind))
        })
        .collect();
    println!(
        "{}",
        json!({
            "items": labels("item_table", "Items"),
            "itemIcons": item_icons,
            "itemTypes": item_types,
            "operators": labels("character_table", "Characters"),
            "operatorDetails": operator_details(&package),
            "stageNames": stage_names(&package),
            "skillNames": skill_names,
            "moduleNames": module_names,
        })
    );
    Ok(())
}

fn validate_snapshot(path: &Path, uid: &str) -> Result<()> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "请选择已有的本地存档快照"
    );
    ensure!(
        !uid.is_empty()
            && uid.len() <= 64
            && uid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "存档 UID 无效"
    );
    Ok(())
}

fn partition(rows: &[(String, Vec<u8>)], name: &str) -> Result<Value> {
    match rows.iter().find(|(key, _)| key == name) {
        Some((_, bytes)) => {
            dtnext_json::from_slice(bytes).with_context(|| format!("无法读取 {name} 分区"))
        }
        None => Ok(Value::Null),
    }
}

fn valid_stage(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#'))
}

fn saved_replay<'a>(dungeon: &'a Value, ext: &'a Value, stage: &str) -> Option<&'a str> {
    if dungeon["stages"][stage]["hasBattleReplay"].as_i64() != Some(1) {
        return None;
    }
    [ext["battle"]["replays"][stage].as_str(), dungeon["battleReplays"][stage].as_str()]
        .into_iter()
        .flatten()
        .find(|raw| !raw.trim().is_empty())
}

fn replay_list(dungeon: &Value, ext: &Value) -> Vec<Value> {
    [ext["battle"]["replays"].as_object(), dungeon["battleReplays"].as_object()]
        .into_iter()
        .flatten()
        .flat_map(|replays| replays.keys())
        .filter(|id| valid_stage(id) && saved_replay(dungeon, ext, id).is_some())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(4096)
        .map(|id| json!({"stageId":id}))
        .collect()
}

fn stage_progress(dungeon: &Value, ext: &Value, id: &str) -> Value {
    let stage = &dungeon["stages"][id];
    json!({
        "stageId": id, "state": stage["state"].as_i64(),
        "starts": stage["startTimes"].as_i64(), "clears": stage["completeTimes"].as_i64(),
        "replayFlag": stage["hasBattleReplay"].as_i64(),
        "replayAvailable": saved_replay(dungeon, ext, id).is_some(),
    })
}

fn overview_snapshot(
    path: &Path,
    uid: &str,
) -> Result<(Option<dtnext_store::PlayerSnapshot>, bool)> {
    const ALL: &[&str] = &["status", "troop", "inventory", "dnExt", "dungeon", "shop"];
    const NO_SHOP: &[&str] = &["status", "troop", "inventory", "dnExt", "dungeon"];
    const NO_HISTORY: &[&str] = &["status", "troop", "inventory", "shop"];
    const CORE: &[&str] = &["status", "troop", "inventory"];
    for (parts, history_available) in [(ALL, true), (NO_SHOP, true), (NO_HISTORY, false)] {
        match dtnext_store::read_player_snapshot(path, uid, parts) {
            Ok(rows) => return Ok((rows, history_available)),
            // A large optional partition need not make the entire overview unavailable.
            Err(error)
                if error
                    .chain()
                    .any(|reason| reason.to_string() == "存档分区超过读取限制") => {}
            Err(error) => return Err(error),
        }
    }
    Ok((dtnext_store::read_player_snapshot(path, uid, CORE)?, false))
}

pub fn print_snapshot(path: &Path, uid: &str) -> Result<()> {
    validate_snapshot(path, uid)?;
    let (rows, history_available) = overview_snapshot(path, uid)?;
    let Some((seq, rows)) = rows else {
        println!("{}", json!({"found": false, "source":"snapshot"}));
        return Ok(());
    };
    let status = partition(&rows, "status")?;
    let troop = partition(&rows, "troop")?;
    let inventory = partition(&rows, "inventory")?;
    let mut overview = project(&status, &troop, &inventory, "snapshot", uid, json!(seq));
    let mut progress = json!({
        "registerTs": status["registerTs"].as_i64(),
        "lastRefreshTs": status["lastRefreshTs"].as_i64(),
        "named": status["nickName"].as_str().map(|name| !name.is_empty()),
        "stages": null, "claimedMissions": null,
    });
    let mut solo_runs = Value::Null;
    if history_available {
        let mut history = partition(&rows, "dnExt")?;
        overview["drawHistory"] = history
            .pointer("/gacha/localDrawHistory")
            .filter(|value| value.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let dungeon = partition(&rows, "dungeon")?;
        overview["replays"] = json!(replay_list(&dungeon, &history));
        progress["onboardingPhase"] = json!(history.pointer("/onboarding/phase").and_then(Value::as_i64));
        progress["stages"] = json!(["main_00-01", "tr_01", "main_00-02", "main_01-07"]
            .map(|id| stage_progress(&dungeon, &history, id)));
        if let Some(runs) = history.pointer_mut("/autochess/runs") {
            solo_runs = runs.take();
        }
    } else {
        overview["drawHistory"] = Value::Null;
        overview["replays"] = Value::Null;
    }
    overview["shopStatus"] = json!(partition(&rows, "shop")?.as_object());
    // 单独限量读取可选大分区。快照已切换时不能把两次进度拼成同一份概览。
    let optional = |key: &str| {
        let (version, parts) = dtnext_store::read_player_snapshot(path, uid, &[key]).ok()??;
        if version != seq {
            return None;
        }
        partition(&parts, key).ok()
    };
    if let Some(mission) = optional("mission") {
        if let Some(buckets) = mission["missions"].as_object() {
            progress["claimedMissions"] = Value::Object(buckets.iter().filter_map(|(key, rows)| {
                let claimed = rows.as_object()?.values().filter(|row| {
                    row["state"] == dtnext_rules::mission::MISSION_STATE_CLAIMED
                }).count();
                Some((key.clone(), json!(claimed)))
            }).collect());
        }
    }
    overview["progress"] = progress;
    if let Some(rogue) = optional("rlv2") {
        overview["rogue"] = dtnext_rules::rlv2::inspection::project(&rogue["current"]);
    }
    if let Some(root) = optional("autochessPerm") {
        overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(&root, None, 0, &solo_runs, None);
    }
    if let Some(building) = optional("building") {
        overview["building"] = dtnext_rules::base_inspection::project(&building, None);
    }
    println!("{overview}");
    Ok(())
}

pub fn print_maxed_template(path: &Path) -> Result<()> {
    let package = dtnext_data::Package::open(path)?;
    let now = dtnext_clock::Clock::new(None).server_time_seconds();
    let mut state = dtnext_rules::version_test_save(&package, now)?;
    let seed: Value = dtnext_json::from_slice(&state.to_bytes())?;
    let mut overview = project(
        &seed["status"],
        &seed["troop"],
        &seed["inventory"],
        "template",
        "1",
        Value::Null,
    );
    overview["shopStatus"] = json!(seed["shop"].as_object());
    overview["rogue"] = dtnext_rules::rlv2::inspection::project(&seed["rlv2"]["current"]);
    overview["building"] = dtnext_rules::base_inspection::project(&seed["building"], None);
    overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(
        &seed["autochessPerm"], None, 0, &Value::Null, Some(false),
    );
    println!("{overview}");
    Ok(())
}

const JOURNAL_LIMIT: u64 = 16 * 1024 * 1024;
const ENCODED_LIMIT: u64 = 32 * 1024 * 1024;

fn replay_journal(encoded: &str) -> Result<Vec<u8>> {
    let encoded = encoded.trim();
    ensure!(
        !encoded.is_empty() && (encoded.len() as u64) <= ENCODED_LIMIT,
        "录像为空或超过读取限制"
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .context("录像不是有效 base64")?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("录像不是可用的原生 ZIP")?;
    let entry = archive
        .by_name("default_entry")
        .context("录像缺少 default_entry")?;
    ensure!(
        entry.is_file() && entry.size() <= JOURNAL_LIMIT,
        "录像 Journal 超过读取限制或不是文件"
    );
    let mut json = Vec::new();
    entry.take(JOURNAL_LIMIT + 1).read_to_end(&mut json)?;
    ensure!(
        (json.len() as u64) <= JOURNAL_LIMIT,
        "录像 Journal 超过读取限制"
    );
    let value: Value = dtnext_json::from_slice(&json).context("录像 Journal 不是有效 JSON")?;
    ensure!(value.is_object(), "录像 Journal 必须是 JSON 对象");
    Ok(json)
}

fn checked_replay_output(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "录像输出必须是新建的绝对路径 JSON 文件"
    );
    let repo = std::env::current_dir()?.canonicalize()?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(repo.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)
                if (b'D'..=b'Z').contains(&drive.to_ascii_uppercase()))),
            "请从非系统盘的 DoctorateNext 仓库运行"
        );
    }
    let name = path.file_name().context("录像输出缺少文件名")?;
    ensure!(
        !name
            .to_str()
            .context("录像输出文件名无效")?
            .contains([':', '\r', '\n']),
        "录像输出文件名无效"
    );
    let parent = path.parent().context("录像输出缺少目录")?.canonicalize()?;
    ensure!(
        parent.is_dir()
            && [repo.join("tmp"), repo.join("run/native-gpui/reports")]
                .into_iter()
                .filter_map(|root| root.canonicalize().ok())
                .any(|root| root.starts_with(&repo) && parent.starts_with(root)),
        "录像输出须在本仓库 tmp 或桌面报告目录"
    );
    Ok(parent.join(name))
}

fn write_replay(encoded: &str, out: &Path) -> Result<PathBuf> {
    let output = checked_replay_output(out)?;
    let contents = replay_journal(encoded)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .context("无法创建录像报告，已有文件不会覆盖")?;
    if let Err(error) = file.write_all(&contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&output);
        return Err(error).context("写入录像报告失败");
    }
    Ok(output)
}

pub fn export_replay(path: &Path, uid: &str, stage: &str, out: &Path) -> Result<()> {
    validate_snapshot(path, uid)?;
    ensure!(valid_stage(stage), "录像关卡 ID 无效");
    let (_, rows) = dtnext_store::read_player_snapshot(path, uid, &["dungeon", "dnExt"])?
        .context("快照里没有指定玩家")?;
    let dungeon = partition(&rows, "dungeon")?;
    let history = partition(&rows, "dnExt")?;
    let encoded = saved_replay(&dungeon, &history, stage).context("此关卡没有已保存的录像")?;
    let output = write_replay(encoded, out)?;
    println!("{}", json!({"stageId": stage, "path": output}));
    Ok(())
}

pub fn decode_replay_stdin(out: &Path) -> Result<()> {
    let mut encoded = String::new();
    io::stdin()
        .lock()
        .take(ENCODED_LIMIT + 1)
        .read_to_string(&mut encoded)?;
    ensure!((encoded.len() as u64) <= ENCODED_LIMIT, "录像超过读取限制");
    let output = write_replay(&encoded, out)?;
    println!("{}", json!({"path": output}));
    Ok(())
}

fn project(
    status: &Value,
    troop: &Value,
    inventory: &Value,
    source: &str,
    uid: &str,
    seq: Value,
) -> Value {
    let roster = troop["chars"].as_object();
    let items: Vec<_> = inventory
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            value
                .as_i64()
                .filter(|&n| n > 0)
                .map(|n| json!({"id":id,"count":n}))
        })
        .take(4096)
        .collect();
    let squad_defaults =
        troop.is_object() && troop["squads"].as_object().is_none_or(|map| map.is_empty());
    let defaults = squad_defaults.then(dtnext_state::standard_squads);
    let squads: Vec<_> = defaults
        .as_ref()
        .unwrap_or(&troop["squads"])
        .as_object()
        .into_iter()
        .flatten()
        .take(32)
        .map(|(id, squad)| {
            let member_instances: Vec<_> = squad["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .take(12)
                .map(|slot| instance(&slot["charInstId"]))
                .collect();
            let members: Vec<_> = member_instances
                .iter()
                .map(|id| {
                    let id = id.as_ref()?.to_string();
                    roster?.get(&id)?.get("charId")?.as_str()
                })
                .collect();
            json!({
                "id":id,"name":squad["name"].as_str(),"members":members,
                "memberInstances":member_instances,
            })
        })
        .collect();
    let operators: Vec<_> = roster
        .into_iter()
        .flatten()
        .take(600)
        .filter_map(|(key, row)| {
            let instance_id = key
                .parse::<u64>()
                .ok()
                .filter(|id| *id > 0)
                .or_else(|| instance(&row["instId"]));
            let current = row["currentTmpl"].as_str().filter(|id| !id.is_empty());
            let active = current.and_then(|id| row["tmpl"].get(id));
            let field = |key| active.and_then(|data| data.get(key)).or_else(|| row.get(key));
            let skills: Vec<_> = field("skills").and_then(Value::as_array)
                .into_iter().flatten().take(16).filter_map(|skill| {
                    let id = skill["skillId"].as_str().filter(|id| !id.is_empty())?;
                    let unlock = skill["unlock"].as_bool()
                        .or_else(|| integer(&skill["unlock"]).map(|n| n == 1));
                    Some(json!({"id":id, "unlock":unlock, "specializeLevel":integer(&skill["specializeLevel"])}))
                }).collect();
            Some(json!({
                "id": row["charId"].as_str()?,
                "instanceId": instance_id,
                "level": integer(&row["level"]),
                "phase": integer(&row["evolvePhase"]),
                "gainTime": integer(&row["gainTime"]),
                "favorPoint": row["favorPoint"].as_f64()
                    .or_else(|| row["favorPoint"].as_str()?.parse::<f64>().ok())
                    .filter(|value| value.is_finite()),
                "potential": integer(&row["potentialRank"]),
                "skillLevel": integer(&row["mainSkillLvl"]),
                "exp": integer(&row["exp"]),
                "currentTmpl": current,
                "skills": skills,
                "currentEquip": field("currentEquip").and_then(Value::as_str).filter(|id| !id.is_empty()),
                "skin": field("skin").and_then(Value::as_str).filter(|id| !id.is_empty()),
            }))
        })
        .collect();
    json!({
            "found": true, "source": source, "snapshotSeq": seq, "uid": uid,
            "name": status["nickName"].as_str(), "level": status["level"].as_i64(),
            "gold": status["gold"].as_i64(), "orundum": status["diamondShard"].as_i64(),
            "ap": status["ap"].as_i64(), "stage": status["mainStageProgress"].as_str(),
            "operatorCount": roster.map(|chars| chars.len()), "operators": operators,
            "exp": status["exp"].as_i64(), "maxAp": status["maxAp"].as_i64(),
            "socialPoint": status["socialPoint"].as_i64(), "recruitLicense": status["recruitLicense"].as_i64(),
            "items": if inventory.is_object() { Some(items) } else { None },
            "squads": if troop.is_object() { Some(squads) } else { None },
            "squadDefaults": squad_defaults,
            "replays": [],
    })
}

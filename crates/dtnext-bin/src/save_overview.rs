use dtnext_rules::battle::archive;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Read, Write},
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
    let mut template_sources = BTreeMap::<String, Option<(String, Option<i64>)>>::new();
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
            let mut details = json!({
                "profession": profession, "branch": branch, "branchName": branch_name,
                "stars": stars(&row),
            });
            if (table, container) == CHARACTERS {
                if let Some(templates) = package
                    .record("char_patch_table", "Infos", &id)
                    .and_then(|row| row.list("TmplIds"))
                {
                    for template in (0..templates.len()).filter_map(|idx| templates.str(idx)) {
                        template_sources
                            .entry(template.to_owned())
                            .and_modify(|base| {
                                if base.as_ref().is_some_and(|(owner, _)| owner != &id) {
                                    *base = None;
                                }
                            })
                            .or_insert_with(|| Some((id.clone(), stars(&row))));
                    }
                }
            } else if let Some(Some((base, rarity))) = template_sources.get(&id) {
                details["baseId"] = json!(base);
                if let Some(rarity) = rarity {
                    details["stars"] = json!(rarity);
                }
            }
            result.insert(id, details);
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
    let mut operators = labels("character_table", "Characters");
    for (id, name) in labels("char_patch_table", "PatchChars") {
        operators.entry(id).or_insert(name);
    }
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
            "contentHash": package.content_hash,
            "items": labels("item_table", "Items"),
            "itemIcons": item_icons,
            "itemTypes": item_types,
            "operators": operators,
            "operatorDetails": operator_details(&package),
            "stageNames": stage_names(&package),
            "journeyRules": dtnext_rules::battle::journey::catalog(&package),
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

fn saved_replay<'a>(dungeon: &'a Value, ext: &'a Value, stage: &str) -> Option<&'a str> {
    if dungeon["stages"][stage]["hasBattleReplay"].as_i64() != Some(1) {
        return None;
    }
    [ext["battle"]["replays"][stage].as_str(), dungeon["battleReplays"][stage].as_str()]
        .into_iter()
        .flatten()
        .find(|raw| !raw.trim().is_empty())
}

fn stage_progress(dungeon: &Value, ext: Option<&Value>, id: &str) -> Value {
    let stage = &dungeon["stages"][id];
    let found = saved_replay(dungeon, ext.unwrap_or(&Value::Null), id).is_some();
    // 标记已置位但扩展分区超限时，不能据此断定录像正文丢失。
    let known = found || ext.is_some() || stage["hasBattleReplay"].as_i64() != Some(1);
    json!({
        "stageId": id, "state": stage["state"].as_i64(),
        "starts": stage["startTimes"].as_i64(), "clears": stage["completeTimes"].as_i64(),
        "replayFlag": stage["hasBattleReplay"].as_i64(),
        "replayAvailable": known.then_some(found),
    })
}

pub fn print_snapshot(path: &Path, uid: &str) -> Result<()> {
    use dtnext_store::{PlayerSnapshotReader, SnapshotPartition};

    validate_snapshot(path, uid)?;
    let Some(reader) = PlayerSnapshotReader::open(path, uid)? else {
        println!("{}", json!({"found": false, "source":"snapshot"}));
        return Ok(());
    };
    let read = |key: &str| -> Result<Option<Value>> {
        match reader.partition(key)? {
            SnapshotPartition::Missing => Ok(Some(Value::Null)),
            SnapshotPartition::TooLarge => Ok(None),
            SnapshotPartition::Json(bytes) => dtnext_json::from_slice(&bytes)
                .map(Some)
                .with_context(|| format!("无法读取 {key} 分区")),
        }
    };
    let status = read("status")?.context("status 分区超过读取限制")?;
    let troop = read("troop")?.context("troop 分区超过读取限制")?;
    let inventory = read("inventory")?.context("inventory 分区超过读取限制")?;
    let mut overview = project(&status, &troop, &inventory, "snapshot", uid, json!(reader.seq));
    let mut progress = json!({
        "registerTs": status["registerTs"].as_i64(),
        "lastRefreshTs": status["lastRefreshTs"].as_i64(),
        "named": status["nickName"].as_str().map(|name| !name.is_empty()),
        "stages": null, "claimedMissions": null,
    });
    let mut unavailable = BTreeMap::new();
    let mut optional = |key: &'static str| {
        let reason = match read(key) {
            Ok(Some(value)) => return Some(value),
            Ok(None) => "tooLarge",
            Err(_) => "readFailed",
        };
        unavailable.insert(key, reason);
        None
    };
    let mut history = optional("dnExt");
    if let Some(history) = &history {
        overview["drawHistory"] = history
            .pointer("/gacha/localDrawHistory")
            .filter(|value| value.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        progress["onboardingPhase"] = json!(history.pointer("/onboarding/phase").and_then(Value::as_i64));
    } else {
        overview["drawHistory"] = Value::Null;
    }
    let dungeon = optional("dungeon");
    if let Some(dungeon) = &dungeon {
        progress["stages"] = json!(["main_00-01", "tr_01", "main_00-02", "main_01-07"]
            .map(|id| stage_progress(dungeon, history.as_ref(), id)));
    }
    let scope = snapshot_scope(path)?;
    overview["replays"] = json!(dungeon.as_ref().zip(history.as_ref())
        .map(|(dungeon, history)| archive::recordings(dungeon, &history["battle"], &scope, uid, None)
            .into_iter().map(|item| item.row).collect::<Vec<_>>()));
    let solo_runs = history.as_mut()
        .and_then(|ext| ext.pointer_mut("/autochess/runs"))
        .map(Value::take)
        .unwrap_or(Value::Null);
    overview["journey"] = dtnext_rules::battle::journey::project(
        &status, dungeon.as_ref(), history.as_ref(), None,
    );
    let journey = history.as_mut().and_then(|ext| ext.pointer_mut("/rlv2/journey")).map(Value::take);
    drop((history, dungeon));
    overview["shopStatus"] = optional("shop").filter(Value::is_object).unwrap_or(Value::Null);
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
        overview["rogue"] = dtnext_rules::rlv2::inspection::project_with_journey(
            &rogue["current"], journey, None,
        );
    }
    if let Some(root) = optional("autochessPerm") {
        overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(&root, None, 0, &solo_runs, None);
    }
    if let Some(building) = optional("building") {
        overview["building"] = dtnext_rules::base_inspection::project(&building, None);
    }
    if !unavailable.is_empty() {
        overview["unavailablePartitions"] = json!(unavailable);
    }
    println!("{overview}");
    Ok(())
}

// Report raw standard-partition progress for this in-memory template, without
// materializing a player database or producing a separate template file.
fn template_progress(seed: &Value, package: &dtnext_data::Package) -> Value {
    let object_size = |pointer: &str| {
        seed.pointer(pointer).and_then(Value::as_object).map(|rows| rows.len())
    };
    let states = |section: &Value, key: &str| {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(rows) = section.as_object() {
            for row in rows.values() {
                let state = row[key].as_i64()
                    .map(|n| n.to_string()).unwrap_or_else(|| "unspecified".to_owned());
                *counts.entry(state).or_default() += 1;
            }
        }
        counts
    };
    let mut missions = serde_json::Map::new();
    let mut pending = BTreeMap::new();
    if let Some(groups) = seed.pointer("/mission/missions").and_then(Value::as_object) {
        for (kind, records) in groups {
            missions.insert(kind.clone(), json!(states(records, "state")));
            if matches!(kind.as_str(), "GUIDE_V3" | "MAIN" | "SUB" | "DAILY" | "WEEKLY" | "ACTIVITY") {
                let rows = records.as_object().into_iter().flatten()
                    .filter(|(_, row)| row["state"].as_i64() == Some(2))
                    .map(|(id, row)| {
                        let def = package.record("mission_table", "Missions", id);
                        let template = def.as_ref().and_then(|def| def.str("Template"));
                        let params = def.as_ref().and_then(|def| def.list("Param"))
                            .map(|list| (0..list.len()).filter_map(|i| list.str(i)).collect::<Vec<_>>());
                        json!({"id": id, "template": template, "params": params, "progress": row["progress"]})
                    }).collect::<Vec<_>>();
                pending.insert(kind.clone(), rows);
            }
        }
    }
    let welcome = seed.pointer("/openServerV3/checkIn/history").and_then(Value::as_array);
    let collection_size = |value: &Value| value.as_array().map(Vec::len)
        .or_else(|| value.as_object().map(|rows| rows.len()));
    let mut sandbox = BTreeMap::new();
    if let Some(kinds) = seed.pointer("/sandboxPerm/template").and_then(Value::as_object) {
        for (kind, topics) in kinds {
            for (topic, data) in topics.as_object().into_iter().flatten() {
                sandbox.insert(format!("{kind}/{topic}"), json!({
                    "baseLevel": data["base"]["level"].as_i64(),
                    "techPoints": data["tech"]["token"].as_i64(),
                    "knownTech": collection_size(&data["tech"]["unlock"]),
                    "cookbooks": collection_size(&data["inventory"]["cookbook"]),
                }));
            }
        }
    }
    let medals = seed.pointer("/medal/medals").and_then(Value::as_object);
    let positive_times = |key: &str| medals.map(|rows| rows.values()
        .filter(|row| row[key].as_i64().is_some_and(|ts| ts > 0)).count());
    let dorm_comfort = seed.pointer("/building/rooms/DORMITORY")
        .and_then(Value::as_object).map(|rooms| rooms.iter().filter_map(|(id, room)| {
            let score = room["comfort"].as_i64()?;
            Some((id.clone(), json!({"score": score, "furnished": room["diySolution"].is_object()})))
        }).collect::<BTreeMap<_, _>>());
    let rlv2_samples = seed.pointer("/rlv2/outer")
        .and_then(Value::as_object).map(|themes| themes.iter().map(|(id, theme)| {
            let rewards = theme["bp"]["reward"].as_object().map(|records| records.values()
                .filter(|state| state.as_i64() == Some(1) || state.as_bool() == Some(true)).count());
            (id.clone(), json!({"points": theme["bp"]["point"], "tiersSettled": rewards}))
        }).collect::<BTreeMap<_, _>>());
    let mut holograph = BTreeMap::new();
    if let Some(seasons) = seed.pointer("/recalRune/seasons").and_then(Value::as_object) {
        for (id, season) in seasons {
            let records = season["stage"].as_object().into_iter()
                .flat_map(|stages| stages.values()).filter_map(|stage| stage["record"].as_i64())
                .filter(|record| *record > 0).collect::<Vec<_>>();
            holograph.insert(id, records);
        }
    }
    json!({
        "partitions": seed.as_object().map(|root| root.keys().collect::<Vec<_>>()),
        "tutorialProgress": seed.pointer("/status/progress"),
        "ordinaryMonthlySignInSettled": seed.pointer("/checkIn/checkInHistory").and_then(Value::as_array)
            .map(|rows| rows.iter().filter(|row| row.as_i64() == Some(0)).count()),
        "ordinarySignInTotal": seed.pointer("/checkIn/showCount"),
        "roster": object_size("/troop/chars"),
        "outfits": object_size("/skin/characterSkins"),
        "furniture": object_size("/building/furniture"),
        "enemyHandbook": object_size("/dexNav/enemy/enemies"),
        "galleryPages": object_size("/gallery/leafMap"),
        "operatorArchives": seed.pointer("/troop/addon").and_then(Value::as_object).map(|addons| {
            addons.values().filter_map(|addon| addon["story"].as_object()).map(|entries| entries.len()).sum::<usize>()
        }),
        "nameCardComponents": seed.pointer("/nameCardStyle/componentOrder").is_some()
            && seed.pointer("/nameCardStyle/skin/tmpl").is_some() && seed.pointer("/nameCardStyle/misc").is_some(),
        "medalsEarned": positive_times("fts"),
        "medalsRewardsSettled": positive_times("rts"),
        "stageStates": states(&seed["dungeon"]["stages"], "state"),
        "missionsByKindAndState": missions,
        "openUnsettledMissions": pending,
        "welcomeSignInDays": welcome.map(|days| days.len()),
        "welcomeSignInSettled": welcome.map(|days| days.iter().filter(|status| status.as_i64() == Some(0)).count()),
        "campaignRecordedStages": object_size("/campaignsV2/instances"),
        "dormComfort": dorm_comfort,
        "integratedStrategiesSamples": rlv2_samples,
        "holographPositiveRecords": holograph,
        "sandboxProgress": sandbox,
    })
}

pub fn print_maxed_template(path: &Path) -> Result<()> {
    // Accept a verified release directory to exercise the exact same static
    // economy tables the desktop host uses. Existing package-only previews
    // remain usable but cannot settle tasks that need the actual shop tables.
    let release = if path.join("release.json").is_file() {
        let root = path.canonicalize()?;
        let id = root.file_name().and_then(|id| id.to_str())
            .context("Invalid preview release identity")?.to_owned();
        Some(dtnext_data::resources::verify_release_dir(root, &id)?)
    } else {
        None
    };
    let package_path = if let Some(release) = &release {
        release.package_path().context("Preview release has no matching content package")?
    } else {
        path.to_owned()
    };
    let package = dtnext_data::Package::open(&package_path)?;
    let shop_sources = release.as_ref().map(|release| {
        let mut source = dtnext_rules::ConfigBlobs::new();
        for (key, bytes) in &release.configs {
            if let Some(key) = key.strip_prefix("shop/") {
                source.insert(key.to_owned(), bytes.clone());
            }
        }
        source
    });
    let shop = shop_sources.as_ref().map(dtnext_rules::ShopTables::from_source).transpose()?;
    let activity_shop = shop_sources.as_ref()
        .map(dtnext_rules::TemplateShopTables::from_source).transpose()?;
    let now = dtnext_config::clock::Clock::new(None).server_time_seconds();
    let mut state = dtnext_rules::save_template_with_shop_tables(
        dtnext_rules::SaveTemplate::Maxed, Some(&package), shop.as_ref(), activity_shop.as_ref(), now,
    )?;
    let seed: Value = dtnext_json::from_slice(&state.to_bytes())?;
    let mut overview = project(
        &seed["status"],
        &seed["troop"],
        &seed["inventory"],
        "template",
        "1",
        Value::Null,
    );
    overview["journey"] = dtnext_rules::battle::journey::project(
        &seed["status"], Some(&seed["dungeon"]), Some(&seed["dnExt"]), None,
    );
    overview["templateProgress"] = template_progress(&seed, &package);
    overview["templateProgress"]["verifiedShopConfig"] = json!(shop.is_some());
    overview["shopStatus"] = json!(seed["shop"].as_object());
    overview["activityShopStatus"] = json!(seed["tshop"].as_object());
    overview["rogue"] = dtnext_rules::rlv2::inspection::project(&seed["rlv2"]["current"]);
    overview["building"] = dtnext_rules::base_inspection::project(&seed["building"], Some(&package));
    overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(
        &seed["autochessPerm"], None, 0, &Value::Null, Some(false),
    );
    println!("{overview}");
    Ok(())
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

fn write_replay(journal: &archive::Journal, out: &Path, mut receipt: Value) -> Result<()> {
    let output = checked_replay_output(out)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .context("无法创建录像报告，已有文件不会覆盖")?;
    if let Err(error) = file.write_all(&journal.bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&output);
        return Err(error).context("写入录像报告失败");
    }
    receipt["stageId"] = json!(journal.stage);
    receipt["savedAt"] = json!(journal.saved_at);
    receipt["status"] = json!("exported");
    receipt["journalSha256"] = json!(dtnext_data::resources::sha256(&journal.bytes));
    receipt["path"] = json!(output);
    println!("{receipt}");
    Ok(())
}

fn snapshot_scope(path: &Path) -> Result<String> {
    path.canonicalize()?.into_os_string().into_string()
        .map_err(|_| anyhow::anyhow!("存档路径无效"))
}

fn check_resources(root: &Path, origin: &Value, stage: &str) -> Result<()> {
    let release = &origin["release"];
    let id = release["releaseId"].as_str().context("此录像没有已验证的开战发布，不能匹配资源")?;
    let verified = dtnext_data::resources::OpenedRelease::open(root, id)
        .context("开战时的资源发布缺失或校验失败")?;
    let pkg = verified.package.context("录像资源发布没有内容包")?;
    ensure!(origin["contentHash"] == pkg.content_hash && origin["customContentHash"].is_null()
        && json!(pkg.release) == *release, "录像资源身份不符或含额外自定义内容");
    ensure!(pkg.record("stage_table", "Stages", stage).is_some()
        || pkg.record("retro_table", "StageList", stage).is_some(), "资源包缺少录像关卡");
    Ok(())
}

pub fn export_replay(path: &Path, uid: &str, stage: &str, record: Option<&str>, resources: Option<&Path>, out: &Path) -> Result<()> {
    validate_snapshot(path, uid)?;
    ensure!(archive::valid_stage(stage), "录像关卡 ID 无效");
    let scope = snapshot_scope(path)?;
    let (seq, rows) = dtnext_store::read_player_snapshot(path, uid, &["dungeon", "dnExt"])?
        .context("快照里没有指定玩家")?;
    let dungeon = partition(&rows, "dungeon")?;
    let history = partition(&rows, "dnExt")?;
    let records = archive::recordings(&dungeon, &history["battle"], &scope, uid, Some(stage));
    let selected = archive::select(records, record)?;
    let mut receipt = selected.row;
    let journal = archive::decode(selected.encoded, Some(stage))?;
    if let Some(root) = resources {
        check_resources(root, &receipt["origin"], stage)?;
    }
    receipt["resourceCheck"] = json!(if resources.is_some() {"verified"} else {"notChecked"});
    receipt["uid"] = json!(uid);
    receipt["seq"] = json!(seq);
    write_replay(&journal, out, receipt)
}

pub fn decode_replay_stdin(out: &Path, stage: Option<&str>) -> Result<()> {
    let mut encoded = String::new();
    io::stdin()
        .lock()
        .take(archive::ENCODED_LIMIT + 1)
        .read_to_string(&mut encoded)?;
    ensure!((encoded.len() as u64) <= archive::ENCODED_LIMIT, "录像超过读取限制");
    let journal = archive::decode(&encoded, stage)?;
    write_replay(&journal, out, json!({"origin":null,"resourceCheck":"notChecked"}))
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
            // 仅读当前形态、当前模组，不转交完整背包或账号档案。
            let equip_id = field("currentEquip").and_then(Value::as_str).filter(|id| !id.is_empty());
            let equip = equip_id.and_then(|id| field("equip")?.get(id));
            let locked = equip.and_then(|v| v["locked"].as_bool()
                .or_else(|| integer(&v["locked"]).map(|n| n != 0)));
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
                "defaultSkillIndex": field("defaultSkillIndex").and_then(integer),
                "currentEquip": equip_id,
                "equipLevel": equip.and_then(|v| integer(&v["level"])),
                "equipLocked": locked,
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

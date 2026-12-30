use super::*;
use crate::{
    flow::Budget,
    source::{
        Entry,
        modes::{self, ModeSource},
    },
};
use dtnext_data::{Package, record::key_values};
use dtnext_rules_core::{
    calendar::{civil_from_days, days_from_civil},
    reset::GAME_RESET_UTC_OFFSET_SECONDS,
};

pub(super) fn collect(c: &Catalog, extra: &Package, objects: &mut Objects) -> Result<()> {
    let budget = Budget::unlimited();
    let mut indexed = Keys::new();
    let mut scanned = Keys::new();
    let release = release_day(&c.version);
    for (id, entry) in &c.entries {
        let (mut item, story_only) = if let Some(mode) = &entry.mode {
            scanned.insert(mode.table().to_owned());
            let mut item = mode_object(mode);
            if mode.requires_context && !c.context.has_mode_input(mode.table()) {
                item.gaps.insert("missing_mode_context".into());
            }
            (item, entry.script_only)
        } else {
            let row = match &entry.topic {
                Some(topic) => c
                    .pkg
                    .rogue_detail(topic)
                    .and_then(|d| d.dict_record("Stages", id)),
                None => c.pkg.stage(id),
            }
            .with_context(|| format!("缺少已编入索引的关卡 {id}"))?;
            let mut item = Object::record(row)?;
            if let Some(topic) = &entry.topic {
                item.tag("mode", topic);
            } else {
                if let Some(kind) = row.enum_name("StageType", dtnext_data::enums::STAGE_TYPE) {
                    item.tag("mode", kind);
                }
                if !entry.available && !entry.script_only {
                    missing_stage(c, row, id, release, &mut item);
                }
            }
            (item, row.bool("IsStoryOnly") == Some(true))
        };
        if story_only {
            item.state = State::StoryOnly;
        } else if entry.asset.is_empty() {
            item.state = State::Missing;
            item.gaps.insert("missing_level_id".into());
        } else {
            item.link("level", &entry.asset);
            if entry.available {
                indexed.insert(entry.asset.clone());
                check_stage(c, entry, &budget, &mut item);
            } else {
                item.state = State::Missing;
                item.gaps.insert("missing_level".into());
            }
        }
        if let Some(mode) = &entry.mode {
            let mut source = mode_object(mode);
            source.link("stage", id);
            source.link("level", &entry.asset);
            source.state = item.state;
            source.gaps.clone_from(&item.gaps);
            source.assumptions.clone_from(&item.assumptions);
            insert_mode(objects, mode, source)?;
        }
        objects.insert(format!("stage:{id}"), item);
    }
    // 库调用方可以只打开普通关卡。模式来源仍须登记，只有确已加入当前目录的条目才链接到搜索入口。
    for table in modes::tables() {
        if scanned.contains(table) {
            continue;
        }
        let pkg = if c.pkg.table(table).is_some() {
            &c.pkg
        } else {
            extra
        };
        if let Some(records) = modes::read(pkg, &c.pkg, table)? {
            for record in records {
                let mode = record.mode.as_ref().context("模式关卡缺少来源")?;
                let mut item = mode_object(mode);
                if record.script_only {
                    item.state = State::StoryOnly;
                } else if record.asset.is_empty() {
                    item.state = State::Missing;
                    item.gaps.insert("missing_level_id".into());
                } else {
                    item.link("level", &record.asset);
                    item.state = State::Unmapped;
                    item.gaps.insert("mode_stage_not_indexed".into());
                }
                insert_mode(objects, mode, item)?;
            }
        } else if let Some(item) = objects.get_mut(&format!("table:{table}")) {
            item.gap("mode_stage_source_unavailable");
        }
    }
    let scripts = if c.pkg.table("level_script_table").is_some() {
        &c.pkg
    } else {
        extra
    };
    for (asset, row, bytes, hash) in c.level_assets() {
        let mut item = Object::hashed(hash);
        if scripts.contains_key("level_script_table", "LevelScriptDataLevelDict", asset)
            == Some(true)
        {
            item.link("table", "level_script_table");
            item.gap("external_level_script");
        }
        if !indexed.contains(asset) {
            item.state = State::Unmapped;
            item.gaps.insert("outside_stage_index".into());
        }
        match row {
            Some(row) => level(c, row, bytes, &mut item),
            None => item.gap("unreadable_level"),
        }
        objects.insert(format!("level:{asset}"), item);
    }
    Ok(())
}

fn mode_object(mode: &ModeSource) -> Object {
    let mut item = Object {
        hash: mode.hash.clone(),
        ..Object::default()
    };
    item.tag("mode", &mode.kind);
    if let Some(stage) = &mode.linked_stage {
        item.link("stage", stage);
    }
    item.gaps.extend(mode.gaps.iter().cloned());
    item
}

fn insert_mode(objects: &mut Objects, mode: &ModeSource, item: Object) -> Result<()> {
    let key = format!("mode_stage:{}", mode.path);
    ensure!(
        objects.insert(key.clone(), item).is_none(),
        "重复模式关卡路径 {key}"
    );
    Ok(())
}

fn check_stage(c: &Catalog, entry: &Entry, budget: &Budget, item: &mut Object) {
    // 只查当前规则是否接受这个场景，不启动搜索，也不以可加载替代客户端证据。
    match Stage::load_variant(c, entry, budget, None) {
        Ok(stage) => {
            let assessment = crate::frames::Assessment::before_deployment(&stage);
            item.gaps.extend(assessment.gaps);
            item.assumptions.extend(assessment.assumptions);
            super::environment(item, &stage);
            item.state = if item.gaps.is_empty() {
                State::Trial
            } else {
                State::Partial
            };
            for enemy in stage.enemies {
                item.link("enemy", &enemy.id);
            }
        }
        Err(e) => {
            item.state = State::Unsupported;
            if entry
                .mode
                .as_ref()
                .is_some_and(|v| v.kind == "SandboxV2StageData")
                && let Ok(Some(report)) = c.inspect_racing(entry)
            {
                item.tag("scheduler", "sandbox_racing");
                item.gaps.extend(report.gaps);
            }
            item.gaps.insert(e.to_string());
        }
    }
}

// 仅比较资源版本标记的日期，避免用运行时的日期为历史发布判断活动期次。
fn release_day(version: &str) -> Option<i64> {
    let mut parts = version.split('-');
    let mut next = || {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<i64>().ok()
    };
    let (y, m, d) = (2000 + next()?, next()?, next()?);
    let day = days_from_civil(y, m, d);
    (civil_from_days(day) == (y, m, d)).then_some(day * 86400 - GAME_RESET_UTC_OFFSET_SECONDS)
}

fn missing_stage(c: &Catalog, row: Record<'_>, id: &str, release: Option<i64>, item: &mut Object) {
    if let Some(group) = row
        .i64("DiffGroup")
        .and_then(|v| c.pkg.enum_name("enum__Torappu_StageDiffGroup", v))
        && group != "NONE"
    {
        item.tag("difficulty_group", group);
    }
    if let Some(valid) = c.pkg.stage_valid_info(id) {
        match valid.i64("EndTs") {
            Some(-1) => item.gap("stage_window_open_ended"),
            Some(end) if end > 0 && release.is_some_and(|day| end < day) => {
                item.gap("stage_window_ended_before_release");
            }
            _ => {}
        }
    } else {
        item.gap("stage_window_unavailable");
    }
}

fn presets(c: &Catalog, row: Record<'_>, item: &mut Object) {
    for difficulty in [1, 2] {
        if difficulty == 2 && !row.has("HardPredefines") {
            continue;
        }
        let setup = match crate::stage::presets::read(&c.pkg, row, difficulty, false) {
            Ok(value) => value,
            Err(err) => {
                item.gap(format!("invalid_predefined:{difficulty}:{err}"));
                continue;
            }
        };
        if setup.is_empty() || item.presets.contains_key(setup.source) {
            continue;
        }
        let mut groups = serde_json::Map::new();
        for (kind, list) in [
            ("CharacterInsts", &setup.character_insts),
            ("CharacterCards", &setup.character_cards),
            ("TokenInsts", &setup.token_insts),
            ("TokenCards", &setup.token_cards),
        ] {
            if list.is_empty() {
                continue;
            }
            item.tag("predefined", kind);
            let mut units = Vec::with_capacity(list.len());
            for unit in list {
                item.link(catalog::unit_kind(&unit.id), &unit.id);
                for id in unit.skill_id.iter().chain(&unit.unresolved_skill_ids) {
                    item.link("skill", id);
                }
                if let Some(m) = unit.member.as_ref().and_then(|m| m.module.as_ref()) {
                    item.link("module", &m.id);
                }
                units.push(json!({"id":unit.id,"alias":unit.alias,"hidden":unit.hidden,"scheduled":unit.scheduled,
                    "position":unit.position,"member":unit.member,"skill":unit.skill_id,
                    "unresolved_skill_ids":unit.unresolved_skill_ids,"source_notes":unit.source_notes,"gaps":unit.gaps,
                    "config_hash":digest(&unit.raw).expect("JSON value has a canonical encoding")}));
            }
            groups.insert(kind.to_owned(), Value::Array(units));
        }
        item.presets.insert(
            setup.source.to_owned(),
            json!({
                "training":setup.training,"selectable":setup.selectable,"groups":groups
            }),
        );
    }
}

fn level(c: &Catalog, row: Record<'_>, bytes: &[u8], item: &mut Object) {
    item.mechanisms.extend(["clock", "dp"].map(String::from));
    if let Some(map) = row.table("MapData") {
        for tile in map.records("Tiles") {
            if let Some(key) = tile.nonempty_str("TileKey") {
                item.tag("tile", key);
                item.link("tile", key);
            }
        }
        if map.records("Effects").next().is_some() {
            item.mechanisms.insert("map_effect".into());
        }
    } else {
        item.gap("missing_map");
    }
    for route in row.records("Routes").chain(row.records("ExtraRoutes")) {
        item.mechanisms.insert("movement".into());
        if route.table("SpawnRandomRange").is_some_and(|v| {
            ["X", "Y"]
                .into_iter()
                .any(|k| v.f32(k).unwrap_or_default() != 0.)
        }) {
            item.mechanisms.insert("spawn_offset".into());
        }
        for point in route.records("Checkpoints") {
            if let Some(t) = point.i64("Type") {
                item.tag("checkpoint", &t.to_string());
                match t {
                    1..=4 => {
                        item.mechanisms.insert("waypoint_wait".into());
                    }
                    5 | 6 => {
                        item.mechanisms.insert("teleport".into());
                    }
                    8 => {
                        item.mechanisms.insert("patrol".into());
                    }
                    _ => {}
                }
            }
        }
    }
    for rune in row.records("Runes") {
        if let Some(key) = rune.nonempty_str("Key") {
            item.tag("rune", key);
            if key == "level_enemy_replace" {
                for pair in rune.records("Blackboard") {
                    if let Some(id) = pair.nonempty_str("ValueStr") {
                        item.link("enemy", id);
                    }
                }
            }
        }
    }
    for group in row.records("OptionalRunes") {
        item.mechanisms.insert("optional_runes".into());
        for rune in group.records("Value") {
            if let Some(key) = rune.nonempty_str("Key") {
                item.tag("rune", key);
            }
        }
    }
    for buff in row.records("GlobalBuffs") {
        if let Some(key) = buff.nonempty_str("PrefabKey") {
            item.tag("global_buff", key);
        }
    }
    presets(c, row, item);
    let mut local = Keys::new();
    for enemy in row.records("Enemies") {
        if let Some(key) = enemy.nonempty_str("Key") {
            local.insert(key.into());
            item.tag("inline_enemy", key);
        }
        catalog::enemy_mechanisms(item, enemy, true);
    }
    for reference in row.records("EnemyDbRefs") {
        if let Some(id) = reference.nonempty_str("Id") {
            if reference.bool("UseDb") == Some(true) {
                item.link("enemy", id);
            } else {
                local.insert(id.into());
                item.tag("inline_enemy", id);
            }
        }
        if let Some(data) = reference.table("OverwrittenData") {
            catalog::enemy_mechanisms(item, data, true);
        }
    }
    for (key, branch) in key_values(row.list("Branches")) {
        item.tag("branch", key);
        item.gap("conditional_branches_not_simulated");
        for action in branch.records("Phases").flat_map(|p| p.records("Actions")) {
            action_dependencies(c, bytes, action, &local, item);
        }
    }
    for action in row
        .records("Waves")
        .flat_map(|w| w.records("Fragments"))
        .flat_map(|f| f.records("Actions"))
    {
        action_dependencies(c, bytes, action, &local, item);
    }
}

fn action_dependencies(
    c: &Catalog,
    bytes: &[u8],
    action: Record<'_>,
    local: &Keys,
    item: &mut Object,
) {
    let Some(kind) = action.i64("ActionType") else {
        item.gap("unreadable_action");
        return;
    };
    if kind == 0 {
        item.mechanisms.insert("spawn".into());
        if let Some(id) = action.nonempty_str("Key").filter(|id| !local.contains(*id)) {
            item.link("enemy", id);
        }
    } else {
        item.tag("action", &kind.to_string());
    }
    match c.layout.flags(bytes, action) {
        Ok(flags) => {
            if flags.random {
                item.mechanisms.insert("random_spawn_group".into());
            }
            if flags.hidden.is_some() {
                item.mechanisms.insert("hidden_group".into());
            }
            if flags.unharmful {
                item.mechanisms.insert("protected_target".into());
            }
            if flags.block {
                item.mechanisms.insert("blocking_fragment".into());
            }
        }
        Err(_) => item.gap("unknown_action_layout"),
    }
}

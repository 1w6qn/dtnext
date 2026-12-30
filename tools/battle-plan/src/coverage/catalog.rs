use super::*;
use crate::context::{BattleContext, Source};
use dtnext_data::{Package, manifest::PackageManifest};

const ADDITIONAL: &[&str] = &[
    "char_patch_table",
    "token_table",
    "uniequip_table",
    "battle_equip_table",
    "retro_table",
    "handbook_info_table",
    "climb_tower_table",
    "crisis_v2_table",
    "sandbox_perm_table",
    "activity_table",
    "story_review_meta_table",
    "roguelike_topic_table",
    "roguelike_table",
    "sandbox_table",
    "level_script_table",
];

pub(super) fn collect(c: &Catalog, objects: &mut Objects) -> Result<String> {
    let missing: Vec<_> = ADDITIONAL
        .iter()
        .copied()
        .filter(|t| c.pkg.table(t).is_none())
        .collect();
    let extra = Package::open_tables(&c.pkg.root, &missing)?;
    ensure!(
        extra.content_hash == c.package_hash(),
        "登记期间内容包已经变更"
    );
    let package = |t: &str| {
        if c.pkg.table(t).is_some() {
            &c.pkg
        } else {
            &extra
        }
    };
    let manifest = PackageManifest::load(&c.pkg.root)?;
    ensure!(
        manifest.content_hash == c.package_hash(),
        "登记期间内容包清单已经变更"
    );
    for table in &manifest.tables {
        let item = match table.payload_sha256.as_deref() {
            Some(hash) => Object::hashed(hash),
            None => Object::missing("table_hash_unavailable"),
        };
        objects.insert(format!("table:{}", table.name), item);
    }
    for name in ADDITIONAL {
        if package(name).table(name).is_none() {
            objects.insert(
                format!("table:{name}"),
                Object::missing("table_unavailable"),
            );
        }
    }

    let ranges = c
        .pkg
        .table("range_table")
        .and_then(|table| table.json())
        .context("缺少范围表")?;
    for (id, value) in dtnext_json::from_slice::<BTreeMap<String, Value>>(ranges)? {
        objects.insert(format!("range:{id}"), Object::hashed(&digest(&value)?));
    }
    let mut modeled_skills = BTreeMap::new();
    for (table, field) in [
        ("character_table", "Characters"),
        ("char_patch_table", "PatchChars"),
        ("token_table", "Characters"),
    ] {
        let pkg = package(table);
        if pkg.table(table).is_none() {
            continue;
        }
        let rows = pkg
            .record_entries(table, field)
            .with_context(|| format!("缺少索引 {table}/{field}"))?;
        for (id, row) in rows {
            let kind = if table == "token_table" {
                "token"
            } else {
                unit_kind(id)
            };
            let mut item = if let Some(row) = row {
                let mut item = Object::record(row)?;
                if let Some(kind) = row.nonempty_str("SubProfessionId") {
                    item.tag("archetype", kind);
                }
                for phase in row.records("Phases") {
                    if let Some(range) = phase.nonempty_str("RangeId") {
                        item.link("range", range);
                    }
                }
                for slot in row.records("Skills") {
                    if let Some(skill) = slot.nonempty_str("SkillId") {
                        item.link("skill", skill);
                    }
                    if let Some(token) = slot.nonempty_str("OverrideTokenKey") {
                        item.link(unit_kind(token), token);
                    }
                }
                for talent in row.records("Talents").flat_map(|r| r.records("Candidates")) {
                    for argument in talent.records("Blackboard") {
                        if let Some(key) = argument.nonempty_str("Key") {
                            item.tag("talent", key);
                        }
                    }
                }
                if let Some(op) = c.roster().ops.iter().find(|op| op.member.id == id) {
                    if item.hash.is_some() {
                        item.state = State::Trial;
                    }
                    for gap in &op.gaps {
                        item.gap(gap.clone());
                    }
                    item.tag("archetype", &op.kind);
                    item.operator_effects(op);
                    item.mechanisms
                        .extend(["deploy", "withdraw", "redeploy", "death"].map(String::from));
                    item.mechanisms.insert(
                        if op.traits.bard.is_some() {
                            "bard"
                        } else if op.effect == Effect::Heal {
                            "heal"
                        } else {
                            "attack"
                        }
                        .into(),
                    );
                    if op.block > 0 {
                        item.mechanisms.insert("blocking".into());
                    }
                    if op.aoe || op.traits.splash_scale.is_some() {
                        item.mechanisms.insert("splash".into());
                    }
                    if op.traits.self_heal > 0 {
                        item.mechanisms.insert("self_heal".into());
                    }
                    if op.traits.all_targets {
                        item.mechanisms.insert("all_targets".into());
                    }
                    if let Some(skill) = &op.skill {
                        modeled_skills.insert(skill.id().to_owned(), skill_kind(skill));
                    } else if op.income.is_some() {
                        if let Some(skill) = &op.skill_id {
                            modeled_skills.insert(skill.clone(), "skill:income");
                        } else {
                            item.gap("missing_income_skill_id");
                        }
                    } else if op.member.skill_level.is_some_and(|level| level > 0) {
                        item.gap("selected_skill_not_simulated");
                    }
                    if let Some(m) = &op.member.module {
                        item.link("module", &m.id);
                    }
                } else if let Some(reason) = c.roster().omitted.get(id) {
                    item.state = State::Unsupported;
                    item.gaps.insert(reason.clone());
                }
                item
            } else {
                Object::missing("unreadable_unit")
            };
            let mut key = format!("{kind}:{id}");
            if objects.contains_key(&key) {
                item.gap("duplicate_unit_source");
                key = format!("unit_source:{table}/{id}");
            }
            objects.insert(key, item);
        }
    }
    for (id, row) in c
        .pkg
        .record_entries("skill_table", "Skills")
        .context("缺少技能索引")?
    {
        let mut item = match row {
            Some(r) => Object::record(r)?,
            None => Object::missing("unreadable_skill"),
        };
        if let Some(kind) = modeled_skills.get(id) {
            item.mechanisms.insert((*kind).into());
            if item.hash.is_some() {
                item.state = State::Trial;
            }
        }
        for level in row.into_iter().flat_map(|r| r.records("Levels")) {
            if let Some(id) = level.nonempty_str("RangeId") {
                item.link("range", id);
            }
            if let Some(id) = level.nonempty_str("PrefabId") {
                item.tag("skill_prefab", id);
                if id == "sktok_emp" {
                    item.mechanisms
                        .extend(["device:emp", "stun"].map(str::to_owned));
                }
            }
            if let (Some(trigger), Some(sp)) = (
                level
                    .i64("SkillType")
                    .and_then(|v| c.pkg.enum_name("enum__Torappu_SkillType", v)),
                level
                    .table("SpData")
                    .and_then(|r| r.i64("SpType"))
                    .and_then(|v| c.pkg.enum_name("enum__Torappu_SpType", v)),
            ) {
                item.tag("skill_trigger", &format!("{trigger}/{sp}"));
            }
        }
        objects.insert(format!("skill:{id}"), item);
    }
    for (table, field, kind) in [
        ("battle_equip_table", "Equips", "module_effect"),
        ("uniequip_table", "EquipDict", "module"),
        ("stage_table", "TileInfo", "tile"),
        ("stage_table", "SixStarRuneData", "six_star_rune"),
        ("activity_table", "TrapRuneDataDict", "trap_rune"),
    ] {
        let Some(rows) = package(table).record_entries(table, field) else {
            continue;
        };
        for (id, row) in rows {
            let mut item = match row {
                Some(row) => Object::record(row)?,
                None => Object::missing("unreadable_record"),
            };
            if kind == "module" && objects.contains_key(&format!("module_effect:{id}")) {
                item.link("module_effect", id);
            }
            if kind == "tile" {
                item.tag("tile", id);
                match id {
                    "tile_defbreak" | "tile_corrosion_2" => item.tag("tile", "tile_corrosion"),
                    "tile_smog" => item.tag("tile", "tile_grass"),
                    _ => {}
                }
            }
            for rune in row.into_iter().flat_map(|r| r.records("Runes")) {
                if let Some(key) = rune.nonempty_str("Key") {
                    item.tag("rune", key);
                }
            }
            objects.insert(format!("{kind}:{id}"), item);
        }
    }
    enemies(&c.pkg, objects)?;
    levels::collect(c, &extra, objects)?;
    conditions(&c.context, objects)?;
    // 不把缺失的引用从清单抹去，否则下一个版本补上定义时无法定位依赖者。
    let unresolved: Keys = objects
        .values()
        .flat_map(|item| &item.dependencies)
        .filter(|id| !objects.contains_key(*id))
        .cloned()
        .collect();
    for id in unresolved {
        objects.insert(id, Object::missing("unresolved_reference"));
    }
    let schema = c.pkg.root.join(manifest.schema_file());
    Ok(sha256(&crate::read_file(&schema, 64 * 1024 * 1024)?))
}

pub(super) fn unit_kind(id: &str) -> &'static str {
    if id.starts_with("char_") {
        "operator"
    } else {
        "token"
    }
}

pub(super) fn skill_samples(c: &Catalog, objects: &mut Objects) -> Result<Value> {
    let trials = crate::roster::skill_trials(&c.pkg)?;
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut slots = BTreeSet::new();
    let mut modeled_slots = BTreeSet::new();
    let mut complete_slots = BTreeSet::new();
    let mut outcomes = Vec::with_capacity(trials.len());
    for t in &trials {
        let kind = t
            .skill
            .as_ref()
            .map(skill_kind)
            .or_else(|| t.income.is_some().then_some("skill:income"));
        let status = if t.reason.is_some() || (t.slot.is_some() && kind.is_none()) {
            "unsupported"
        } else if t.slot.is_none() {
            "no_skill"
        } else if !t.gaps.is_empty() {
            "partial"
        } else {
            "trial"
        };
        *counts.entry(status).or_default() += 1;
        if let Some(slot) = t.slot {
            let key = (&t.id, slot);
            slots.insert(key);
            if let (Some(id), Some(kind)) = (&t.skill_id, kind) {
                modeled_slots.insert(key);
                if status == "trial" {
                    complete_slots.insert(key);
                }
                let skill = objects
                    .entry(format!("skill:{id}"))
                    .or_insert_with(|| Object::missing("unresolved_reference"));
                skill.mechanisms.insert(kind.into());
                if skill.hash.is_some()
                    && (skill.state == State::Registered
                        || (skill.state == State::Partial
                            && skill.gaps.is_empty()
                            && status == "trial"))
                {
                    skill.state = if status == "trial" {
                        State::Trial
                    } else {
                        State::Partial
                    };
                }
                if let Some(unit) = objects.get_mut(&format!("operator:{}", t.id)) {
                    unit.mechanisms.insert(kind.into());
                }
            }
        }
        outcomes.push(json!({"status":status,"mechanism":kind,"sample":t}));
    }
    Ok(json!({
        "scope":"每个技能槽按列出的养成样本分别实例化。技能汇总取至少一个已实现样本的最好状态，逐项结果另列。未验证的机制和其他等级不能据此通过。",
        "slots":slots.len(),"slots_with_model":modeled_slots.len(),
        "slots_with_gap_free_sample":complete_slots.len(),
        "sample_counts":counts,"samples":outcomes
    }))
}

fn enemies(pkg: &Package, objects: &mut Objects) -> Result<()> {
    let mut ids: Keys = pkg
        .keys("enemy_database", "Enemies")
        .context("缺少敌人索引")?
        .into_iter()
        .collect();
    ids.extend(
        pkg.keys("enemy_handbook_table", "EnemyData")
            .context("缺少敌人图鉴索引")?,
    );
    for id in ids {
        let mut item = Object::default();
        let mut records = Vec::new();
        let mut levels = BTreeMap::new();
        if let Some(list) = pkg.list("enemy_database", "Enemies", &id) {
            for index in 0..list.len() {
                let row = list.table(index);
                let Some(value) = row.and_then(|r| JsonFormat::Strict.record(r)) else {
                    item.gap("unreadable_enemy_definition");
                    continue;
                };
                records.push(value);
                if let Some(data) = row.and_then(|r| r.table("EnemyData")) {
                    if let Some(prefab) = data
                        .table("PrefabKey")
                        .filter(|v| v.bool("MDefined") == Some(true))
                        .and_then(|v| v.nonempty_str("MValue"))
                    {
                        if pkg.enemy_data(&id).is_none() && pkg.enemy_data(prefab).is_some() {
                            item.link("enemy", prefab);
                        }
                        item.link("enemy_motion", prefab);
                    }
                    let level = row.and_then(|r| r.i64("Level")).unwrap_or_default();
                    if levels.insert(level, data).is_some() {
                        item.gap("duplicate_enemy_level");
                    }
                    enemy_mechanisms(&mut item, data, false);
                } else {
                    item.gap("missing_enemy_level_data");
                }
            }
        }
        if records.is_empty() {
            item = Object::missing("missing_enemy_database_record");
        } else {
            let (mechanisms, gaps) = crate::stage::Enemy::ability_inventory(pkg, &id, &levels);
            item.mechanisms.extend(mechanisms);
            for reason in gaps {
                item.gap(reason);
            }
        }
        if let Some(book) = pkg.enemy_data(&id) {
            if let Some(value) = JsonFormat::Strict.record(book) {
                records.push(value);
            } else {
                item.gap("unreadable_enemy_handbook");
            }
            if item.gaps.contains("support_enemy") {
                item.state = State::Unsupported;
            }
        }
        if !records.is_empty() {
            item.hash = Some(digest(&records)?);
        }
        objects.insert(format!("enemy:{id}"), item);
    }
    Ok(())
}

pub(super) fn enemy_mechanisms(item: &mut Object, data: Record<'_>, inline: bool) {
    item.mechanisms
        .extend(["kill", "leak", "movement"].map(String::from));
    if let Some(attributes) = data.table("Attributes") {
        if attributes
            .table("Atk")
            .and_then(|r| r.i64("MValue"))
            .is_some_and(|n| n > 0)
        {
            item.mechanisms.insert("enemy_attack".into());
        }
        if attributes
            .table("HpRecoveryPerSec")
            .and_then(|r| r.f32("MValue"))
            .is_some_and(|n| n != 0.)
        {
            item.mechanisms.insert("regeneration".into());
        }
    }
    for skill in data.records("Skills") {
        if let Some(id) = skill.nonempty_str("PrefabKey") {
            item.tag("enemy_skill", id);
        }
        if inline {
            item.gap("inline_enemy_ability_requires_stage_context");
        }
    }
    for entry in data.records("TalentBlackboard") {
        if let Some(key) = entry.nonempty_str("Key") {
            item.tag("enemy_talent", key);
        }
        if inline {
            item.gap("inline_enemy_talent_requires_stage_context");
        }
    }
    if data
        .table("LevelType")
        .and_then(|r| r.i64("MValue"))
        .or_else(|| data.i64("LevelType"))
        .is_some_and(|v| v >= 2)
    {
        item.mechanisms.insert("boss_phases".into());
        if inline {
            item.gap("inline_enemy_phase_requires_stage_context");
        }
    }
}

pub(super) fn conditions(context: &BattleContext, objects: &mut Objects) -> Result<()> {
    let mut groups = BTreeMap::<String, Vec<(usize, &Condition)>>::new();
    for (i, condition) in context.conditions.iter().enumerate() {
        groups
            .entry(condition_key(condition))
            .or_default()
            .push((i, condition));
    }
    for (id, group) in groups {
        let mut item = Object::hashed(&digest(&group)?);
        for (_, condition) in group {
            for gap in condition.gaps()? {
                item.gap(gap);
            }
            match condition.source {
                Source::Difficulty | Source::Relic => item.link("table", "roguelike_topic_table"),
                Source::Tool | Source::Node | Source::BasementNpc => {
                    item.link("table", "sandbox_perm_table")
                }
                Source::Skill => item.link("skill", &condition.id),
                Source::Other => {}
            }
            for rune in &condition.runes {
                item.tag("rune", &rune.key);
            }
        }
        objects.insert(id, item);
    }
    Ok(())
}

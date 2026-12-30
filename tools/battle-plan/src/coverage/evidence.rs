use super::*;
use crate::{Identity, Plan};
mod acceptance;
pub use acceptance::MATRIX_HELP;
pub(super) use acceptance::acceptance;

#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Match,
    Different,
    Insufficient,
    LocalOnly,
    Plan,
    OtherVersion,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Sample {
    status: Status,
    input: String,
    stage: String,
    release: String,
    battle_seed: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evidence_role: Option<String>,
    #[serde(default, skip_serializing_if = "Keys::is_empty")]
    direct: Keys,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frames: Option<u64>,
    dependencies: Keys,
    mechanisms: Keys,
    gaps: Keys,
}

fn scope(objects: &Objects, mut keys: Keys) -> Keys {
    let mut stack: Vec<_> = keys.iter().cloned().collect();
    while let Some(id) = stack.pop() {
        if let Some(item) = objects.get(&id) {
            for dep in &item.dependencies {
                if keys.insert(dep.clone()) {
                    stack.push(dep.clone());
                }
            }
        }
    }
    keys
}

fn sha(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|v| v.is_ascii_hexdigit())
}

fn strings(doc: &Value, name: &str) -> Result<Keys> {
    let values = doc[name]
        .as_array()
        .with_context(|| format!("比对报告缺少 {name} 数组"))?;
    values
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .with_context(|| format!("比对报告的 {name} 项无效"))
        })
        .collect()
}

pub(super) fn read(base: &Baseline, path: &Path) -> Result<(String, Sample)> {
    let doc: Value = load(path)?;
    let comparison = doc["format"] == "dtnext-comparison-v1";
    let mut deps = Keys::new();
    let mut mechanisms = Keys::new();
    let mut gaps = Keys::new();
    let mut capture_id = None;
    let mut frames = None;
    let (identity, input, mut status, id) = if comparison {
        let declared = match doc["status"].as_str() {
            Some("match") => Status::Match,
            Some("different") => Status::Different,
            Some("local_only") => Status::LocalOnly,
            Some("insufficient") => Status::Insufficient,
            _ => anyhow::bail!("不认识的逐帧比对状态"),
        };
        let identity: Identity = serde_json::from_value(doc["identity"].clone())
            .context("比对报告没有可追溯的模拟输入")?;
        let input = doc["input_hash"].as_str().unwrap_or_default().to_string();
        deps = strings(&doc, "dependencies")?;
        mechanisms = strings(&doc, "mechanisms")?;
        gaps = strings(&doc, "gaps")?;
        frames = doc["frames"].as_u64();
        capture_id = doc["capture_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        if !sha(&input)
            || !sha(&identity.roster_hash)
            || identity.battle_seed.is_none()
            || identity.variant.is_some()
        {
            gaps.insert("incomplete_input_identity".into());
        }
        if !frames.is_some_and(|n| n > 0) {
            gaps.insert("no_compared_frames".into());
        }
        if declared != Status::LocalOnly
            && (doc["reference_source"] != "client" || capture_id.is_none())
        {
            gaps.insert("missing_client_reference".into());
        }
        if declared == Status::Match && !doc.get("first_difference").is_some_and(Value::is_null) {
            gaps.insert("not_a_complete_match".into());
        }
        if !deps.contains(&format!("stage:{}", identity.stage))
            || !deps.contains(&format!("level:{}", identity.asset))
        {
            gaps.insert("incomplete_stage_dependencies".into());
        }
        let id = format!("comparison:{}", digest(&doc)?);
        (identity, input, declared, id)
    } else {
        let plan: Plan = serde_json::from_value(
            doc.get("plan")
                .filter(|v| !v.is_null())
                .or_else(|| doc.get("best_candidate"))
                .unwrap_or(&doc)
                .clone(),
        )
        .context("需要 dtnext-comparison-v1 比对报告或规划器方案")?;
        ensure!(sha(&plan.fingerprint), "方案指纹无效");
        deps.extend(plan.assessment.dependencies.iter().cloned());
        mechanisms.extend(plan.assessment.mechanisms.iter().cloned());
        gaps.extend(plan.assessment.gaps.iter().cloned());
        for action in plan.deployments() {
            deps.insert(format!("operator:{}", action.operator));
        }
        for skill in plan.activations() {
            deps.insert(format!("operator:{}", skill.operator));
        }
        let id = format!("plan:{}", plan.fingerprint);
        (plan.identity, plan.fingerprint, Status::Plan, id)
    };
    let stage = format!("stage:{}", identity.stage);
    let level = format!("level:{}", identity.asset);
    if !base
        .objects
        .get(&stage)
        .is_some_and(|s| s.dependencies.contains(&level))
        || base.objects.get(&level).and_then(|l| l.hash.as_deref())
            != Some(identity.level_hash.as_str())
    {
        gaps.insert("stage_or_level_mismatch".into());
    }
    deps.insert(stage);
    deps.insert(level);
    let mut conditions = Objects::new();
    catalog::conditions(&identity.context, &mut conditions)?;
    for (id, item) in &conditions {
        deps.insert(id.clone());
        deps.extend(item.dependencies.iter().cloned());
        gaps.extend(item.gaps.iter().cloned());
    }
    if comparison {
        for dep in &deps {
            let item = conditions.get(dep).or_else(|| base.objects.get(dep));
            if item.is_none_or(|o| {
                o.hash.is_none()
                    || matches!(
                        o.state,
                        State::Missing | State::Unsupported | State::StoryOnly
                    )
            }) {
                gaps.insert(format!("unavailable_dependency:{dep}"));
            }
        }
    }
    if identity.release != base.release
        || identity.package != base.package
        || identity.version != base.version
        || identity.model != base.model
        || identity.spawn_clock != base.spawn_clock
        || identity.finish_clock != base.finish_clock
        || (comparison
            && (base.client_version.is_none()
                || doc["client_version"].as_str() != base.client_version.as_deref()))
    {
        status = Status::OtherVersion;
        gaps.insert("different_release_package_client_or_model".into());
    } else if !gaps.is_empty() && matches!(status, Status::Match | Status::Different) {
        status = Status::Insufficient;
    }
    Ok((
        id,
        Sample {
            status,
            input,
            stage: identity.stage,
            release: identity.release,
            battle_seed: identity.battle_seed,
            capture_id,
            evidence_role: doc["evidence_role"].as_str().map(str::to_owned),
            direct: deps.clone(),
            frames,
            dependencies: scope(&base.objects, deps),
            mechanisms,
            gaps,
        },
    ))
}

pub(super) fn summarize(
    base: &Baseline,
    mechanisms: &mut BTreeMap<String, Mechanism>,
) -> BTreeMap<Status, usize> {
    let mut counts = BTreeMap::new();
    for sample in base.samples.values() {
        *counts.entry(sample.status).or_default() += 1;
        for key in &sample.mechanisms {
            if matches!(
                sample.status,
                Status::Plan | Status::LocalOnly | Status::OtherVersion
            ) {
                continue;
            }
            let entry = mechanisms.entry(key.clone()).or_default();
            match sample.status {
                Status::Match => &mut entry.matched_inputs,
                Status::Different => &mut entry.different_inputs,
                _ => &mut entry.insufficient_inputs,
            }
            .insert(sample.input.clone());
        }
    }
    counts
}

pub(super) fn impact(prior: &Baseline, current: &Baseline) -> Value {
    let mut added = Keys::new();
    let mut removed = Keys::new();
    let mut modified = Keys::new();
    let mut unknown = Keys::new();
    for (id, item) in &current.objects {
        match prior.objects.get(id) {
            None => {
                added.insert(id.clone());
            }
            Some(old)
                if old.hash != item.hash
                    || old.dependencies != item.dependencies
                    || old.mechanisms != item.mechanisms =>
            {
                modified.insert(id.clone());
            }
            Some(_) if item.hash.is_none() => {
                unknown.insert(id.clone());
            }
            _ => {}
        }
    }
    for id in prior
        .objects
        .keys()
        .filter(|id| !current.objects.contains_key(*id))
    {
        removed.insert(id.clone());
    }
    let schema_changed = prior
        .schema_hash
        .as_ref()
        .zip(current.schema_hash.as_ref())
        .map(|(a, b)| a != b);
    let unchanged_tables = |tables: &[&str]| {
        tables.iter().all(|name| {
            let key = format!("table:{name}");
            current
                .objects
                .get(&key)
                .and_then(|o| o.hash.as_ref())
                .is_some_and(|hash| {
                    prior.objects.get(&key).and_then(|o| o.hash.as_ref()) == Some(hash)
                })
        })
    };
    let mut by_layer = BTreeMap::<&str, Keys>::new();
    let mut level_changes = BTreeMap::new();
    for id in &modified {
        let Some((kind, _)) = id.split_once(':') else {
            continue;
        };
        let raw = &current.objects[id].hash;
        let layer = match kind {
            "table" => "table_payload",
            "level" if raw != &prior.objects[id].hash => "level_payload",
            _ if raw == &prior.objects[id].hash => "dependencies_or_mechanisms",
            "operator" if unchanged_tables(&["character_table", "char_patch_table"]) => {
                "decoded_from_unchanged_tables"
            }
            "enemy" if unchanged_tables(&["enemy_database", "enemy_handbook_table"]) => {
                "decoded_from_unchanged_tables"
            }
            "skill" if unchanged_tables(&["skill_table"]) => "decoded_from_unchanged_tables",
            _ => "decoded_record",
        };
        by_layer.entry(layer).or_default().insert(id.clone());
        if layer == "level_payload" {
            let a = &prior.objects[id];
            let b = &current.objects[id];
            level_changes.insert(id,json!({
                "added_dependencies":b.dependencies.difference(&a.dependencies).collect::<Vec<_>>(),
                "removed_dependencies":a.dependencies.difference(&b.dependencies).collect::<Vec<_>>(),
                "added_mechanisms":b.mechanisms.difference(&a.mechanisms).collect::<Vec<_>>(),
                "removed_mechanisms":a.mechanisms.difference(&b.mechanisms).collect::<Vec<_>>(),
                "modified_presets":(a.presets!=b.presets).then(||json!({"before":a.presets,"after":b.presets}))
            }));
        }
    }
    let mut reverse = BTreeMap::<&str, Keys>::new();
    for (id, object) in prior.objects.iter().chain(&current.objects) {
        for dependency in &object.dependencies {
            reverse.entry(dependency).or_default().insert(id.clone());
        }
    }
    let mut changed: Keys = added
        .iter()
        .chain(&removed)
        .chain(&modified)
        .cloned()
        .collect();
    let mut stack: Vec<_> = changed.iter().cloned().collect();
    while let Some(id) = stack.pop() {
        if let Some(parents) = reverse.get(id.as_str()) {
            for parent in parents {
                if changed.insert(parent.clone()) {
                    stack.push(parent.clone());
                }
            }
        }
    }
    let mut mechanisms = Keys::new();
    for id in &changed {
        for obj in [current.objects.get(id), prior.objects.get(id)]
            .into_iter()
            .flatten()
        {
            mechanisms.extend(obj.mechanisms.iter().cloned());
        }
    }
    let rebaseline = prior.release != current.release
        || prior.package != current.package
        || prior.model != current.model
        || prior.spawn_clock != current.spawn_clock
        || prior.finish_clock != current.finish_clock
        || prior.version != current.version
        || prior.client_version != current.client_version;
    let mut affected = BTreeMap::new();
    let mut recheck = Keys::new();
    let mut uncertain = BTreeMap::new();
    for (id, sample) in prior.samples.iter().chain(&current.samples) {
        let causes: Keys = sample
            .dependencies
            .intersection(&changed)
            .cloned()
            .collect();
        let unresolved: Keys = sample
            .dependencies
            .iter()
            .filter(|key| unknown.contains(*key) || !current.objects.contains_key(*key))
            .cloned()
            .collect();
        if !causes.is_empty() {
            affected.insert(id, causes);
        }
        if !unresolved.is_empty() {
            uncertain.insert(id, unresolved);
        }
        if (rebaseline && prior.samples.contains_key(id))
            || affected.contains_key(id)
            || uncertain.contains_key(id)
        {
            recheck.insert(id.clone());
        }
    }
    json!({
        "previous_release":prior.release,"previous_model":prior.model,"previous_spawn_clock":prior.spawn_clock,"previous_finish_clock":prior.finish_clock,"changed_baseline":rebaseline,
        "schema_changed":schema_changed,"previous_schema_hash":prior.schema_hash,"modified_by_layer":by_layer,
        "level_changes":level_changes,
        "interpretation":"表和关卡按原始内容摘要比较。其余对象按解析字段比较，字段映射或解析逻辑改变也可能引起差异，不能据此断言数值调整。",
        "added":added,"removed":removed,"modified":modified,"unknown":unknown,
        "affected_objects":changed,"affected_mechanisms":mechanisms,
        "affected_samples_and_plans":affected,"unresolved_dependencies":uncertain,
        "requires_recheck":recheck,
        "scope":"按新旧内容引用追溯潜在影响。换版后旧样本和方案需重新核对，未登记的依赖不能据此排除影响。"
    })
}

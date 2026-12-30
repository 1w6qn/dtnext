use super::*;

pub const MATRIX_HELP: &str = r#"可选验收矩阵 JSON。各组绑定发布、清单中机制的 source_hash 以及适用参数，captures 填随 --evidence 提供的独立实测 capture_id。示例
{"release":"发布ID","rules":[{"mechanism":"blocking","source_hash":"清单中的摘要","scope":"阻挡数 1–2，单格地面单位","objects":["operator:干员ID"],"boundaries":{"阻挡满员":["样本A"]},"interactions":{"同帧漏敌与撤退":["样本B"]}}]}
没有适用的交互时可给空对象。只采用标明 holdout 且整局逐帧一致的样本。同一采集或输入若参与校准，不可用作验收。objects 限同一机制的登记对象，未直接出现在这些样本中的对象单列为声明范围内的证据复用。"#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Matrix {
    release: String,
    rules: Vec<Scope>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    mechanism: String,
    source_hash: String,
    scope: String,
    objects: Keys,
    boundaries: BTreeMap<String, Keys>,
    interactions: BTreeMap<String, Keys>,
}

pub(in crate::coverage) fn acceptance(
    base: &Baseline,
    mechanisms: &BTreeMap<String, Mechanism>,
    matrix: Option<&Path>,
) -> Result<Value> {
    let mut calibration = Keys::new();
    let mut calibration_captures = Keys::new();
    let mut holdout = BTreeMap::new();
    let mut conflicts = Keys::new();
    let mut unresolved = BTreeMap::<String, Keys>::new();
    for sample in base.samples.values() {
        if sample.status == Status::OtherVersion {
            continue;
        }
        if sample.status == Status::Different {
            for name in &sample.mechanisms {
                unresolved
                    .entry(name.clone())
                    .or_default()
                    .insert(sample.input.clone());
            }
        }
        let Some(id) = sample.capture_id.as_deref() else {
            continue;
        };
        if sample.evidence_role.as_deref() == Some("calibration") {
            calibration.insert(sample.input.clone());
            calibration_captures.insert(id.to_string());
        } else if sample.evidence_role.as_deref() == Some("holdout")
            && let Some(prior) = holdout.insert(id, sample)
            && (prior.input != sample.input
                || prior.status != sample.status
                || prior.direct != sample.direct
                || prior.mechanisms != sample.mechanisms)
        {
            conflicts.insert(id.to_string());
        }
    }
    let mut direct = BTreeMap::<String, Keys>::new();
    let mut reused = BTreeMap::<String, Keys>::new();
    let mut decisions = Vec::new();
    if let Some(file) = matrix {
        let plan: Matrix = load(file)?;
        ensure!(plan.release == base.release, "验收矩阵的发布与清单不一致");
        for rule in plan.rules {
            ensure!(
                !rule.scope.trim().is_empty()
                    && !rule.boundaries.is_empty()
                    && !rule.objects.is_empty(),
                "缺少规则适用条件、参数边界或对象"
            );
            let name = &rule.mechanism;
            let mut gaps = Keys::new();
            let mut observed = Keys::new();
            let mut captures = Keys::new();
            if !mechanisms
                .get(name)
                .is_some_and(|m| m.source_hash.as_deref() == Some(&rule.source_hash))
            {
                gaps.insert("source_changed_or_unavailable".into());
            }
            if unresolved.contains_key(name) {
                gaps.insert("unresolved_frame_difference".into());
            }
            for key in &rule.objects {
                if !base.objects.get(key).is_some_and(|o| {
                    o.hash.is_some()
                        && o.mechanisms.contains(name)
                        && o.gaps.is_empty()
                        && matches!(o.state, State::Trial | State::Registered)
                }) {
                    gaps.insert(format!("unavailable_or_inapplicable:{key}"));
                }
            }
            for (condition, ids) in rule.boundaries.iter().chain(&rule.interactions) {
                ensure!(!condition.trim().is_empty(), "缺少边界或交互名称");
                if ids.is_empty() {
                    gaps.insert(format!("missing_case:{condition}"));
                }
                for id in ids {
                    let Some(sample) = holdout.get(id.as_str()) else {
                        gaps.insert(format!("no_holdout:{id}"));
                        continue;
                    };
                    if conflicts.contains(id)
                        || calibration.contains(&sample.input)
                        || calibration_captures.contains(id)
                    {
                        gaps.insert(format!("not_independent:{id}"));
                    }
                    if sample.status != Status::Match
                        || !sample.gaps.is_empty()
                        || !sample.mechanisms.contains(name)
                    {
                        gaps.insert(format!("unmatched:{id}"));
                    }
                    let bound = sample
                        .direct
                        .intersection(&rule.objects)
                        .collect::<Vec<_>>();
                    if bound.is_empty() {
                        gaps.insert(format!("no_direct_object:{id}"));
                    }
                    observed.extend(bound.into_iter().cloned());
                    captures.insert(id.clone());
                }
            }
            if gaps.is_empty() {
                for key in &rule.objects {
                    let group = if observed.contains(key) {
                        &mut direct
                    } else {
                        &mut reused
                    };
                    group.entry(key.clone()).or_default().insert(name.clone());
                }
            }
            decisions.push(json!({"passed":gaps.is_empty(),"rule":rule,"captures":captures,"directly_observed":observed,"gaps":gaps}));
        }
    }
    let mut registered = 0usize;
    let mut linked = 0usize;
    let mut complete = Keys::new();
    let mut pending = BTreeMap::<&str, usize>::new();
    for (id, item) in &base.objects {
        if item.state == State::StoryOnly || id.starts_with("table:") {
            continue;
        }
        registered += 1;
        let covers = |name: &String| {
            direct.get(id).is_some_and(|v| v.contains(name))
                || reused.get(id).is_some_and(|v| v.contains(name))
        };
        linked += usize::from(item.mechanisms.iter().any(covers));
        for name in item.mechanisms.iter().filter(|name| !covers(name)) {
            *pending.entry(name).or_default() += 1;
        }
        if !item.mechanisms.is_empty() && item.mechanisms.iter().all(covers) && item.gaps.is_empty()
        {
            complete.insert(id.clone());
        }
    }
    loop {
        let removed: Vec<_> = complete
            .iter()
            .filter(|id| {
                base.objects[*id].dependencies.iter().any(|dep| {
                    !complete.contains(dep)
                        && !(dep.starts_with("table:")
                            && base
                                .objects
                                .get(dep)
                                .is_some_and(|table| table.hash.is_some() && table.gaps.is_empty()))
                })
            })
            .cloned()
            .collect();
        if removed.is_empty() {
            break;
        }
        for key in removed {
            complete.remove(&key);
        }
    }
    Ok(json!({
        "all_verified":registered>0 && complete.len()==registered && unresolved.is_empty() && !decisions.is_empty(),
        "registered_objects":registered,"objects_with_evidence":linked,"fully_covered_objects":complete.len(),
        "direct":direct,"reused":reused,"rules":decisions,"pending_by_mechanism":pending,
        "unresolved_differences":unresolved,"conflicting_captures":conflicts,
        "scope":"边界与适用范围由矩阵声明。仅对独立实测实际触发的机制计入。无机制映射、依赖不完整的对象仍在分母中。"
    }))
}

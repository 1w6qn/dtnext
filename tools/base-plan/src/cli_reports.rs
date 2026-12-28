mod comparison {
    //! 同一存档、内容包和时间窗下对比独立的基建方案。
    use std::path::Path;

    use anyhow::{Result, ensure};
    use dtnext_data::Package;
    use crate::planner;
    use dtnext_state::PlayerState;
    use serde_json::{Value, json};

    use super::{Args, load_options};

    pub(super) fn run(
        args: &Args,
        reference_path: &Path,
        state: &PlayerState,
        package: &Package,
    ) -> Result<Value> {
        ensure!(
            args.compare.len() <= 7,
            "compare at most 8 configurations including --config"
        );
        let mut reference_options = load_options(Some(reference_path), args.preset.as_deref())?;
        args.apply_overrides(&mut reference_options);
        let mut reference = None;
        let mut rows = Vec::new();
        let mut window = None;
        let mut failures = 0;

        for (index, path) in std::iter::once(reference_path)
            .chain(args.compare.iter().map(|p| p.as_path()))
            .enumerate()
        {
            let build = || -> Result<planner::SolvedPlan> {
                let options = if index == 0 {
                    reference_options.clone()
                } else {
                    let mut options = load_options(Some(path), args.preset.as_deref())?;
                    args.apply_overrides(&mut options);
                    options.start = reference_options.start;
                    options.hours = reference_options.hours;
                    options
                };
                planner::solve(
                    state,
                    package,
                    options,
                    args.compare_details,
                    planner::Check::None,
                )
            };
            match build() {
                Ok(plan) => {
                    if index == 0 {
                        reference = Some(plan.summary.clone());
                    }
                    window.get_or_insert((plan.start, plan.end));
                    let mut row = json!({
                        "config":path, "reference":index == 0, "status":"ok",
                        "summary":plan.summary,
                        "objectiveValue":plan.objective,
                        "evaluatedCandidates":plan.evaluated,
                        "deltaFromReference":reference.as_ref().map(|r| plan.summary.minus(r)),
                        "effectiveConfiguration":plan.configuration,
                    });
                    if let Some(details) = plan.details {
                        row["plan"] = details;
                    }
                    rows.push(row);
                }
                Err(error) => {
                    failures += 1;
                    rows.push(json!({
                        "config":path, "reference":index == 0, "status":"error",
                        "error":format!("{error:#}"),
                    }));
                }
            }
        }
        let (start, end) = window.unzip();
        Ok(json!({
            "method":"base_plan_comparison",
            "status": if failures == 0 {"ok"} else if failures == rows.len() {"error"} else {"partial"},
            "contentHash":package.content_hash, "startTs":start, "endTs":end,
            "hours":reference_options.hours, "referenceConfig":reference_path,
            "results":rows,
        }))
    }
}

mod roster_sample {
    use anyhow::{Context, Result, ensure};
    use dtnext_data::{Package, record::key_values};
    use dtnext_rules_base as rules;
    use serde_json::{Map, Value, json};
    use std::collections::BTreeSet;

    const START: i64 = 1_800_000_000;

    pub(crate) fn fixture(package: &Package, phase_cap: Option<usize>) -> Result<Value> {
        let keys = package
            .keys("character_table", "Characters")
            .context("missing character index")?;
        let facilities = package.keys("building_data", "Rooms").context("缺少基建设施表")?;
        let catalog_rows = keys.len();
        let mut troop = Map::new();
        let mut people = Map::new();
        let mut unlocked_skill_ids = BTreeSet::new();
        let mut skill_operators = 0;
        let mut patch_forms = BTreeSet::new();
        let mut declared_unlocks = BTreeSet::new();
        let mut missing_buffs = BTreeSet::new();
        let mut excluded_non_character = 0;
        let mut excluded_unobtainable = 0;
        let mut excluded_no_progression = 0;
        for key in keys.into_iter().collect::<BTreeSet<_>>() {
            if !key.starts_with("char_") {
                excluded_non_character += 1;
                continue;
            }
            let row = package
                .character(&key)
                .context("indexed character missing")?;
            if !row.is_obtainable_operator(&key) {
                excluded_unobtainable += 1;
                continue;
            }
            let grade = row.list("Phases").and_then(|phases| {
                (0..phases.len())
                    .rev()
                    .filter(|&p| phase_cap.is_none_or(|cap| p <= cap))
                    .find_map(|phase| {
                        let level = phases.table(phase)?.i64("MaxLevel")?;
                        (level > 0).then_some((phase, level))
                    })
            });
            let Some((phase, level)) = grade else {
                excluded_no_progression += 1;
                continue;
            };
            if let Some(templates) = package
                .patch_info(&key)
                .and_then(|p| p.list("TmplIds"))
            {
                for template in (0..templates.len())
                    .filter_map(|i| templates.str(i))
                    .filter(|&id| id != key)
                {
                    patch_forms.insert(template.to_owned());
                }
            }
            if let Some(slots) = package
                .record("building_data", "Chars", &key)
                .and_then(|op| op.list("BuffChar"))
            {
                for slot in 0..slots.len() {
                    let Some(rows) = slots.table(slot).and_then(|row| row.list("BuffData")) else {
                        continue;
                    };
                    for i in 0..rows.len() {
                        let Some(buff_row) = rows.table(i) else {
                            continue;
                        };
                        let Some(id) = buff_row.str("BuffId") else {
                            continue;
                        };
                        let condition = buff_row.table("Cond");
                        let need_phase = condition
                            .as_ref()
                            .and_then(|r| r.i64("Phase"))
                            .unwrap_or(0)
                            .max(0);
                        let need_level = condition
                            .as_ref()
                            .and_then(|r| r.i64("Level"))
                            .unwrap_or(1)
                            .max(1);
                        if !row_is_legal_at(&row, need_phase as usize, need_level) {
                            continue;
                        }
                        declared_unlocks.insert((
                            key.clone(),
                            slot,
                            need_phase,
                            need_level,
                            id.to_owned(),
                        ));
                        if package.record("building_data", "Buffs", id).is_none() {
                            missing_buffs.insert(id.to_owned());
                        }
                    }
                }
            }
            let inst = troop.len() + 1;
            let mut has_skill = false;
            for facility in &facilities {
                for buff in rules::building_skills::active_buffs(
                    package,
                    &key,
                    level,
                    phase as i64,
                    facility,
                    false,
                ) {
                    has_skill = true;
                    unlocked_skill_ids.insert(buff.buff_id);
                }
            }
            skill_operators += usize::from(has_skill);
            troop.insert(
                inst.to_string(),
                json!({"instId":inst,"charId":key,"evolvePhase":phase,"level":level}),
            );
            people.insert(
                inst.to_string(),
                json!({"charId":key,"ap":rules::FULL_AP,"changeScale":0,"lastApAddTime":START,
                    "roomSlotId":"","index":-1,"warmupSec":0,"warmupTs":START}),
            );
        }
        ensure!(
            !troop.is_empty(),
            "no possessable phased operators in this package"
        );
        let have = troop.len();
        let production = rules::building_timeline::ProductionTables::load(package);
        let trading = production.trading.context("缺少贸易站订单参数")?;
        let experience_value = |item: &str| {
            package
                .exp_item(item)
                .and_then(|r| r.i64("GainExp"))
                .filter(|&v| v > 0)
        };
        let mut available = production
            .formulas
            .values()
            .filter(|f| {
                f.costs.is_empty()
                    && f.count > 0
                    && f.cost_point > 0
                    && (f.item_id == "3003" || experience_value(&f.item_id).is_some())
            })
            .collect::<Vec<_>>();
        available.sort_by(|a, b| a.formula_id.cmp(&b.formula_id));
        let mut stages = Map::new();
        for formula in &available {
            for req in &formula.require_stages {
                let prior = stages
                    .get(&req.stage_id)
                    .and_then(|v: &Value| v["state"].as_i64())
                    .unwrap_or(0);
                stages.insert(req.stage_id.clone(), json!({"state":prior.max(req.rank)}));
            }
        }
        let experience = available
            .iter()
            .copied()
            .filter(|f| experience_value(&f.item_id).is_some())
            .max_by(|a, b| {
                let ratio = |f: &rules::ManufactFormula, against: i64| {
                    i128::from(f.count)
                        * i128::from(experience_value(&f.item_id).unwrap_or(0))
                        * i128::from(against)
                };
                ratio(a, b.cost_point)
                    .cmp(&ratio(b, a.cost_point))
                    .then_with(|| b.formula_id.cmp(&a.formula_id))
            })
            .context("no free experience recipe in this content package")?;
        let layouts = package.keys("building_data", "Layouts").context("缺少基建布局表")?;
        let [layout] = layouts.as_slice() else {
            anyhow::bail!("合成样本需要唯一的基建布局");
        };
        let blueprint = package.building_layout(layout)
            .and_then(|row| row.list("Slots")).context("缺少基建槽位")?;
        let mut slots = Map::new();
        let mut rooms: std::collections::BTreeMap<&str, Map<String, Value>> = Default::default();
        for (kind, count) in [
            ("CONTROL", 1),
            ("TRADING", 3),
            ("MANUFACTURE", 3),
            ("POWER", 3),
            ("DORMITORY", 4),
        ] {
            let definition = package.building_room(kind).context("缺少基建设施数据")?;
            let level = i64::try_from(definition.list("Phases").context("缺少设施等级")?.len())?;
            let category = definition.enum_value("Category").context("缺少设施类别")?;
            for n in 0..count {
                let slot = key_values(Some(blueprint))
                    .find(|(id, row)| !slots.contains_key(*id) && row.enum_value("Category") == Some(category))
                    .with_context(|| format!("基建布局中没有可用的 {kind} 槽位"))?.0.to_owned();
                slots.insert(slot.clone(), json!({"state":2,"completeConstructTime":-1,"roomId":kind,"level":level,"charInstIds":[]}));
                let room = match kind {
                    "TRADING" => {
                        json!({"strategy":"O_GOLD","state":0,"stockLimit":trading.order_limit(level),"stock":[],"lastUpdateTime":START,
                    "completeWorkTime":-1,"buff":{"speed":0,"limit":0},"next":{"order":1000+n,"maxPoint":8640,"processPoint":8640}})
                    }
                    "MANUFACTURE" => {
                        let capacity = rules::manufacture::manufact_capacity(package, level)
                            .context("缺少制造站仓库容量")?;
                        json!({"state":0,"lastUpdateTime":START,"completeWorkTime":-1,"formulaId":experience.formula_id,
                    "remainSolutionCnt":1,"outputSolutionCnt":0,"capacity":capacity,"processPoint":0,"buff":{"speed":0,"capacity":0}})
                    }
                    "DORMITORY" => {
                        let comfort = rules::diy::clamp_room_comfort(Some(package), kind, Some(level), i64::MAX)?;
                        json!({"comfort":comfort})
                    }
                    _ => json!({}),
                };
                rooms.entry(kind).or_default().insert(slot, room);
            }
        }
        // Report only synthetic data; no player snapshot is used as a seed.
        Ok(json!({
            "status":{"uid":"1","lastRefreshTs":START,"lastApAddTime":START,"gold":0},
            "inventory":{"3003":0},"troop":{"chars":troop},"dungeon":{"stages":stages},
            "building":{"layout":layout,"chars":people,"roomSlots":slots,"rooms":rooms},
            "dtnextSample":{"kind":"all_possessable_operators","contentHash":package.content_hash,
                "characterTableRows":catalog_rows,"operators":have,"excludedNonCharacter":excluded_non_character,
                "excludedUnobtainable":excluded_unobtainable,"excludedNoProgression":excluded_no_progression,
                "operatorsWithBuildingSkills":skill_operators,"declaredUnlockedBaseSkillIds":unlocked_skill_ids.len(),
                "patchFormsNotDuplicated":patch_forms.len(),"grade":"maximum content-supported phase and level within cap",
                "phaseCap":phase_cap,"legalDeclaredSkillThresholdRows":declared_unlocks.len(),"missingDeclaredBuffIds":missing_buffs.len()}
        }))
    }

    fn row_is_legal_at(character: &dtnext_data::Record<'_>, phase: usize, level: i64) -> bool {
        character
            .list("Phases")
            .and_then(|rows| rows.table(phase))
            .and_then(|row| row.i64("MaxLevel"))
            .is_some_and(|cap| level <= cap)
    }
}

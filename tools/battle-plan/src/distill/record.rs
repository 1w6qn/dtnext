use super::{Catalog, Entry, Observed, Schedule, damage::Hit, dynamic, projection, timing::Sample};
use dtnext_plan_stream::Budget;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

pub(super) type Index<'a> = BTreeMap<String, Vec<&'a Entry>>;
pub(super) type SampleResult<T> = Result<T, &'static str>;

pub(super) fn index(c: &Catalog) -> Index<'_> {
    let mut index = Index::new();
    for e in c.entries.values().filter(|e| !e.script_only) {
        index.entry(e.id.to_ascii_lowercase()).or_default().push(e);
        if let Some(level) = c.pkg.stage(&e.id).and_then(|r| r.str("LevelId"))
            && !level.is_empty()
            && !level.eq_ignore_ascii_case(&e.id)
        {
            index.entry(level.to_ascii_lowercase()).or_default().push(e);
        }
    }
    let topics = c
        .entries
        .values()
        .filter_map(|e| e.topic.as_deref())
        .collect::<std::collections::BTreeSet<_>>();
    for topic in topics {
        if let Some(table) = c.pkg.record("roguelike_topic_table", "Details", topic) {
            for row in table.records("Stages") {
                if let Some(e) = row.str("Key").and_then(|s| c.entries.get(s))
                    && let Some(level) = row.table("Value").and_then(|r| r.str("LevelId"))
                    && !level.is_empty()
                    && !level.eq_ignore_ascii_case(&e.id)
                {
                    index.entry(level.to_ascii_lowercase()).or_default().push(e);
                }
            }
        }
    }
    index
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Row {
    schema_version: u32,
    seq: u64,
    #[serde(rename = "type")]
    ty: String,
    stage_id: Option<String>,
    app: Value,
    clock: Value,
    squad: Value,
    res_version: Option<String>,
    partial: Option<bool>,
    start_observed: Option<bool>,
    seed: Option<i32>,
    kind: Option<String>,
    enemy_id: Option<String>,
    options: Value,
    position: Value,
    direction: Option<i64>,
    complete_state: Option<i64>,
    src: Option<Unit>,
    dst: Option<Unit>,
    damage_type: Option<String>,
    origin_value: Option<f64>,
    delta: Option<f64>,
    critical: Option<bool>,
    element: Option<bool>,
    lost: Option<u64>,
    callback_drops: Option<u64>,
    reason: Value,
    observed_tick: Value,
    captured_at_ms: Value,
    tick: Value,
    frame: Value,
    frame_index: Value,
    logic_tick: Value,
    logic_frame: Value,
    logical_tick: Value,
    logical_frame: Value,
    event_tick: Value,
    event_frame: Value,
    battle_tick: Value,
}

#[derive(Deserialize)]
struct Unit {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    inst: Value,
}

impl Row {
    fn timing(&self, sample: &mut Sample, seq: u64) {
        sample.broken |= self.schema_version != 2 || self.seq != seq || !sample.close.is_empty();
        if seq == 1 {
            sample.broken |= self.ty != "meta";
            sample.version = self.app["version"].as_str().unwrap_or_default().into();
            sample.stage = self
                .stage_id
                .as_deref()
                .and_then(|v| v.rsplit(['/', '\\']).next())
                .filter(|s| {
                    s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                })
                .unwrap_or_default()
                .into();
            sample.resource_version = self.res_version.as_ref().is_some_and(|s| !s.is_empty());
        }
        if self.ty == "end" {
            sample.close = match self.reason.as_str() {
                Some("battle_finish") => "battle_finish",
                Some("scene_exit") => "scene_exit",
                Some("next_battle") => "next_battle",
                Some("disabled") => "disabled",
                _ => "other",
            };
        }
        let direct = [
            &self.tick,
            &self.frame,
            &self.frame_index,
            &self.logic_tick,
            &self.logic_frame,
            &self.logical_tick,
            &self.logical_frame,
            &self.event_tick,
            &self.event_frame,
            &self.battle_tick,
        ]
        .iter()
        .any(|n| n.is_u64());
        let observed = self
            .observed_tick
            .as_u64()
            .and_then(|x| u32::try_from(x).ok());
        if self.ty == "event" {
            self.triggers(sample, observed);
        }
        if self.kind.as_deref() == Some("leak")
            && self.ty == "event"
            && let (Some(id), Some(wall), Some(callback)) = (
                self.enemy_id.as_deref(),
                self.captured_at_ms.as_u64(),
                observed,
            )
        {
            sample.clock.leak(id, wall, callback);
        }
        sample.record(
            &self.ty,
            self.kind.as_deref(),
            observed,
            direct,
            self.captured_at_ms.as_u64(),
        );
    }

    // 放在 Sample 中保留事件位置，避免把新增时标混入 Observed 的去重条件。
    fn triggers(&self, sample: &mut Sample, tick: Option<u32>) {
        let trace = &mut sample.dynamic;
        let source = self.src.as_ref().and_then(|s| s.id.as_str());
        match self.kind.as_deref() {
            Some("spawn") if self.enemy_id.as_deref() == Some(dynamic::DREAM) => {
                trace.pending = Some((self.seq, sample.spawn.len(), tick));
            }
            Some("deploy") if source.is_some_and(|s| s.starts_with("char_")) => {
                trace.deployments += 1;
                if let Some((seq, index, Some(t))) = trace.pending.take()
                    && seq.checked_add(1) == Some(self.seq)
                    && tick == Some(t)
                {
                    trace.adjacent.insert(index);
                }
            }
            Some("skill_cast") if source == Some(dynamic::TREE) && tick == Some(0) => {
                if let Some(inst) = self.src.as_ref().and_then(|s| s.inst.as_u64()) {
                    trace.tree_casts.insert(inst);
                }
            }
            Some("damage") if self.element == Some(false) && self.delta.is_some_and(|d| d < 0.) => {
                if let Some(dst) = &self.dst
                    && let (Some(id), Some(inst)) = (dst.id.as_str(), dst.inst.as_u64())
                    && id.starts_with("enemy_")
                {
                    trace
                        .first_hits
                        .entry(id.to_owned())
                        .or_default()
                        .entry(inst)
                        .or_insert((sample.spawn.len(), tick));
                }
            }
            _ => {}
        }
    }

    fn direct_hit(&self) -> Option<Hit> {
        let (src, dst) = (self.src.as_ref()?, self.dst.as_ref()?);
        if self.element != Some(false) || !src.inst.is_u64() || !dst.inst.is_u64() {
            return None;
        }
        // v2 的 side 来自回调字段推测，部分 char_* 也会被标成 enemy。
        let (source, target) = (src.id.as_str()?, dst.id.as_str()?);
        let from_operator = source.starts_with("char_") && target.starts_with("enemy_");
        if !from_operator && !(source.starts_with("enemy_") && target.starts_with("char_")) {
            return None;
        }
        let kind = match self.damage_type.as_deref()?.split(':').next()? {
            "PHYSICAL" => "physical",
            "MAGICAL" => "magical",
            _ => return None,
        };
        let (origin, loss) = (self.origin_value?, -self.delta?);
        if origin < 0. || loss < 0. {
            return None;
        }
        Some(Hit {
            source: source.to_owned(),
            target: target.to_owned(),
            from_operator,
            kind,
            critical: self.critical?,
            origin,
            loss,
        })
    }

    fn hp_threshold(&self, capture: &mut super::thresholds::Capture) {
        let kind = match self.kind.as_deref() {
            Some("kill") => {
                if self.reason.as_i64() != Some(2)
                    || self.options["isSummon"] != false
                    || self.options["unharmful"] != false
                {
                    capture.reject("unconfirmed_normal_kill");
                }
                return;
            }
            Some(kind @ ("damage" | "heal")) => kind,
            _ => return,
        };
        let target = self.dst.as_ref();
        let Some(id) = target.and_then(|u| u.id.as_str()).filter(|s| !s.is_empty()) else {
            if kind != "damage" || self.damage_type.as_deref() != Some("NONE: 0") {
                capture.reject("unidentified_target");
            }
            return;
        };
        if !id.starts_with("enemy_") {
            return;
        }
        if kind == "heal" || self.delta.is_some_and(|v| v > 0.) {
            capture.reject("observed_enemy_healing");
        } else if self.element != Some(false)
            || !matches!(
                self.damage_type.as_deref(),
                Some("PHYSICAL: 1" | "MAGICAL: 2" | "PURE: 3")
            )
        {
            capture.reject("unsupported_enemy_damage");
        } else if let (Some(inst), Some(delta)) = (target.and_then(|u| u.inst.as_u64()), self.delta)
        {
            if delta < 0. {
                capture.loss(id, inst, self.seq, -delta);
            }
        } else {
            capture.reject("missing_enemy_instance_or_delta");
        }
    }

    fn event(&self, obs: &mut Observed, trace: &mut projection::Capture) -> SampleResult<()> {
        let before = obs.changes.hits.len();
        match self.kind.as_deref().ok_or("missing_event_kind")? {
            "spawn" => {
                let id = self
                    .enemy_id
                    .as_ref()
                    .filter(|id| !id.is_empty())
                    .ok_or("missing_enemy_id")?;
                obs.spawn_order.push(id.clone());
                *obs.spawned.entry(id.clone()).or_default() += 1;
            }
            kind @ ("kill" | "leak" | "enemy_finish") => {
                match kind {
                    "kill" => obs.kills += 1,
                    "leak" => obs.leaks += 1,
                    _ => obs.other_finishes += 1,
                }
                if let Some(id) = self.enemy_id.as_ref().filter(|id| !id.is_empty()) {
                    *obs.finished.entry(id.clone()).or_default() += 1;
                    if kind == "kill" {
                        *obs.killed.entry(id.clone()).or_default() += 1;
                    }
                    if kind == "leak" {
                        *obs.leaked.entry(id.clone()).or_default() += 1;
                    }
                    if self.options["isSummon"] == true {
                        *obs.summon_finishes.entry(id.clone()).or_default() += 1;
                    }
                    if self.options["unharmful"] == true {
                        *obs.unharmful_finishes.entry(id.clone()).or_default() += 1;
                    }
                }
                if self.options["isSummon"] == true || self.options["unharmful"] == true {
                    obs.nonstandard_finishes += 1;
                }
            }
            kind @ ("deploy" | "withdraw" | "skill_manual") => {
                let source = self.src.as_ref().and_then(|s| s.id.as_str());
                trace.operation(source);
                let id = source.filter(|s| s.starts_with("char_"));
                obs.operations.push(
                    json!({"kind":kind,"char_id":id,"row":self.position["row"].as_i64(),
                    "col":self.position["col"].as_i64(),"direction":self.direction}),
                );
            }
            kind @ ("damage" | "heal") => {
                if let Some(dst) = &self.dst
                    && let Some(id) = dst.id.as_str().filter(|s| s.starts_with("enemy_"))
                {
                    let loss = self
                        .delta
                        .filter(|&n| n <= 0. && kind == "damage" && self.element == Some(false))
                        .map(|n| -n);
                    obs.changes.incoming(id, dst.inst.as_u64(), loss);
                }
                if kind == "damage" {
                    match self.direct_hit() {
                        Some(hit) => obs.changes.hits.push(hit),
                        None => obs.changes.excluded += 1,
                    }
                }
            }
            _ => {}
        }
        let src = self.src.as_ref().and_then(|s| s.inst.as_u64());
        let dst = self.dst.as_ref().and_then(|s| s.inst.as_u64());
        let action = match (self.kind.as_deref(), src, dst) {
            (Some("spawn"), _, _) => projection::Event::Spawn,
            (Some("kill"), _, _) => projection::Event::Exit("kill"),
            (Some("leak"), _, _) => projection::Event::Exit("leak"),
            (Some("enemy_finish"), _, _) => projection::Event::Exit("enemy_finish"),
            (Some("skill_cast"), Some(id), _) => projection::Event::Cast(id),
            (Some("damage"), Some(a), Some(b)) if obs.changes.hits.len() > before => {
                projection::Event::Hit(before, a, b)
            }
            _ => projection::Event::Other,
        };
        trace.event(
            self.seq,
            self.captured_at_ms.as_u64(),
            self.observed_tick.as_u64(),
            action,
        );
        Ok(())
    }
}

pub(super) fn read(
    c: &Catalog,
    path: &Path,
    index: &Index<'_>,
    budget: &Budget,
    versions: &mut BTreeMap<String, usize>,
    timing: &mut Sample,
    conflict: &mut Option<Value>,
    controls: &mut projection::Controls,
) -> SampleResult<(Schedule, Observed)> {
    let mut reader = BufReader::new(File::open(path).map_err(|_| "open_failed")?);
    let mut line = String::new();
    let mut seq = 0;
    let mut seen_end = false;
    let mut entries = None;
    let mut partial = None;
    let mut seed = None;
    let mut observed = Observed::default();
    let mut excluded = None;
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|_| "read_failed")? == 0 {
            break;
        }
        if seq % 512 == 0 && budget.should_stop() {
            return Err("interrupted");
        }
        seq += 1;
        let Ok(row) = serde_json::from_str::<Row>(line.trim_start_matches('\u{feff}')) else {
            timing.broken = true;
            excluded.get_or_insert("invalid_record");
            continue;
        };
        row.timing(timing, seq);
        if excluded.is_some() {
            continue;
        }
        // 总览读取每份记录的时间字段，首次不合格的原因仍决定是否进入规则研究。
        let accepted: SampleResult<()> = (|| {
            if row.schema_version != 2 || row.seq != seq || seen_end {
                return Err("broken_sequence");
            }
            if seq == 1 {
                if row.ty != "meta" {
                    return Err("missing_meta");
                }
                let version = row.app["version"].as_str().filter(|s| !s.is_empty());
                *versions
                    .entry(version.unwrap_or("unknown").to_owned())
                    .or_default() += 1;
                if version.is_none() || c.client_version.is_none() {
                    return Err("unknown_client_version");
                }
                if version != c.client_version.as_deref() {
                    return Err("other_client_version");
                }
                if row.res_version.as_ref().is_some_and(|v| *v != c.version) {
                    return Err("other_resource_version");
                }
                observed.version_recorded = row.res_version.is_some();
                let level = row.stage_id.ok_or("missing_stage")?.to_ascii_lowercase();
                entries = Some(index.get(&level).ok_or("stage_not_indexed")?);
                partial = row.partial;
                seed = row.seed;
                timing
                    .projection
                    .open(level, seed, partial, &row.clock, &row.squad);
                return Ok(());
            }
            match row.ty.as_str() {
                "meta_update" => {
                    timing
                        .projection
                        .update(row.seed, row.start_observed, &row.squad);
                    if row.start_observed == Some(true) {
                        partial = row.partial;
                    }
                    if let Some(n) = row.seed {
                        seed = Some(n);
                    }
                }
                "event" => {
                    row.hp_threshold(&mut timing.hp_threshold);
                    row.event(&mut observed, &mut timing.projection)?;
                }
                "tick" => {}
                "aggregate" => {
                    timing
                        .projection
                        .terminal("aggregate", row.observed_tick.as_u64());
                    observed.aggregate = true;
                    observed.result = match row.complete_state {
                        Some(1) => Some(false),
                        Some(2 | 3) => Some(true),
                        _ => None,
                    };
                }
                "battle_end" => {
                    timing
                        .projection
                        .terminal("battle_end", row.observed_tick.as_u64());
                    observed.battle_end = true;
                }
                "end" => {
                    if row.lost != Some(0) || row.callback_drops != Some(0) {
                        return Err("loss_or_unknown");
                    }
                    if row.reason != "battle_finish" && row.reason != "scene_exit" {
                        return Err("interrupted_capture");
                    }
                    seen_end = true;
                }
                _ => return Err("unknown_record"),
            }
            Ok(())
        })();
        if let Err(reason) = accepted {
            excluded = Some(reason);
        }
    }
    if let Some(reason) = excluded {
        if reason == "interrupted_capture"
            && timing.close == "next_battle"
            && !timing.broken
            && partial == Some(false)
            && observed.battle_end
            && !observed.aggregate
        {
            // next_battle 始终留在排除项中，仅作配对旁证。
            controls.remember(timing, observed);
        }
        return Err(reason);
    }
    if partial != Some(false)
        || !seen_end
        || !(observed.aggregate || observed.battle_end || observed.leaks > 0)
    {
        return Err("incomplete_capture");
    }
    let schedule = super::conflicts::resolve(
        c,
        entries.ok_or("missing_meta")?,
        seed.ok_or("missing_seed")?,
        &observed,
        &timing.clock,
        budget,
        conflict,
    )?;
    Ok((schedule, observed))
}

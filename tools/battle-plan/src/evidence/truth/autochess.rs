use super::{Record, Rows};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::BufRead};

mod links;
use links::{Checks, Sides, Trace};

fn recognized(stage: &str) -> bool {
    stage.split(['/', '\\', '_']).any(|part| {
        let name = part.to_ascii_lowercase();
        name.strip_prefix("act")
            .and_then(|id| id.strip_suffix("autochess"))
            .is_some_and(|id| id.bytes().all(|b| b.is_ascii_digit()))
    })
}

#[derive(Clone, Copy, Serialize)]
struct Point {
    seq: u64,
    observed_tick: Option<i64>,
}

#[derive(Serialize)]
struct Window {
    count: u64,
    first: Point,
    last: Point,
}

#[derive(Serialize)]
struct Segment {
    index: usize,
    class: &'static str,
    candidate_break: Option<Value>,
    first_seq: u64,
    last_seq: u64,
    first_observed_tick: Option<i64>,
    last_observed_tick: Option<i64>,
    records: u64,
    missing_ticks: u64,
    snapshots: u64,
    events: BTreeMap<String, Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<Checks>,
}

impl Segment {
    fn new(index: usize, first: Point, candidate_break: Option<Value>) -> Self {
        Self {
            index,
            class: "other",
            candidate_break,
            first_seq: first.seq,
            last_seq: first.seq,
            first_observed_tick: first.observed_tick,
            last_observed_tick: first.observed_tick,
            records: 0,
            missing_ticks: 0,
            snapshots: 0,
            events: BTreeMap::new(),
            checks: None,
        }
    }

    fn add(&mut self, point: Point, ty: &str, label: &str) {
        self.last_seq = point.seq;
        self.records += 1;
        self.snapshots += u64::from(ty == "tick");
        if let Some(tick) = point.observed_tick {
            self.first_observed_tick.get_or_insert(tick);
            self.last_observed_tick = Some(tick);
        } else {
            self.missing_ticks += 1;
        }
        if ty == "event" {
            if let Some(window) = self.events.get_mut(label) {
                window.count += 1;
                window.last = point;
            } else {
                self.events.insert(
                    label.to_owned(),
                    Window {
                        count: 1,
                        first: point,
                        last: point,
                    },
                );
            }
        }
    }

    fn classify(&self) -> &'static str {
        // 伤害回调可能早于出怪，三类事件只要求共现。单次回落也可能只隔开两批清场记录。
        if ["deploy", "spawn", "damage"]
            .iter()
            .all(|&k| self.events.contains_key(k))
        {
            "combat_candidate"
        } else if !self.events.is_empty()
            && self
                .events
                .keys()
                .all(|k| matches!(k.as_str(), "char_finish" | "enemy_finish"))
        {
            "finish_only"
        } else {
            "other"
        }
    }

    fn close(&mut self, trace: &mut Trace) {
        self.class = self.classify();
        let checks = trace.finish(self.class == "combat_candidate");
        if self.class == "combat_candidate" {
            self.checks = Some(checks);
        }
    }
}

struct Observed {
    seq: u64,
    tick: i64,
    time: Option<f64>,
    kind: String,
}

pub(super) struct Capture {
    details: bool,
    initial_partial: Option<bool>,
    start_observed_seq: Option<u64>,
    segments: Vec<Segment>,
    last_observed: Option<Observed>,
    last_wall_clock: Option<f64>,
    wall_clock_rewinds: u64,
    joint_rewinds: u64,
    missing_newline: bool,
    incomplete_tail: Option<Value>,
    buffer: Vec<u8>,
    damage_sides: Sides,
    trace: Trace,
    layout: bool,
    contiguous: bool,
    no_reported_loss: bool,
    battle_end: Option<u64>,
}

impl Capture {
    pub(super) fn new(meta: &Value, details: bool) -> Option<Self> {
        if meta["schemaVersion"] != 2
            || meta["type"] != "meta"
            || !recognized(meta["stageId"].as_str()?)
        {
            return None;
        }
        let point = Point {
            seq: meta["seq"].as_u64()?,
            observed_tick: meta["observedTick"].as_i64(),
        };
        let mut first = Segment::new(1, point, None);
        first.add(point, "meta", "meta");
        Some(Self {
            details,
            initial_partial: meta["partial"].as_bool(),
            start_observed_seq: (meta["startObserved"] == true).then_some(point.seq),
            segments: vec![first],
            last_observed: point.observed_tick.map(|tick| Observed {
                seq: point.seq,
                tick,
                time: meta["observedTime"].as_f64(),
                kind: "meta".into(),
            }),
            last_wall_clock: meta["capturedAtMs"].as_f64(),
            wall_clock_rewinds: 0,
            joint_rewinds: 0,
            missing_newline: false,
            incomplete_tail: None,
            buffer: Vec::new(),
            damage_sides: Sides::default(),
            trace: Trace::default(),
            layout: links::has_layout(meta),
            contiguous: point.seq == 1,
            no_reported_loss: false,
            battle_end: None,
        })
    }

    // 只读到本次 EOF。无换行的完整 JSON 仍按原口径读取，未写完的字节不会变成事件。
    pub(super) fn next(&mut self, rows: &mut Rows, ended: bool) -> Result<Option<Record>> {
        if self.missing_newline {
            return Ok(None);
        }
        self.buffer.clear();
        let bytes = rows.reader.read_until(b'\n', &mut self.buffer)?;
        if bytes == 0 {
            return Ok(None);
        }
        rows.line += 1;
        self.missing_newline = !self.buffer.ends_with(b"\n");
        ensure!(!ended, "结束后仍有记录");
        let line = match std::str::from_utf8(&self.buffer) {
            Ok(line) => line,
            Err(error) => {
                if self.missing_newline
                    && error.error_len().is_none()
                    && serde_json::from_slice::<Value>(&self.buffer[..error.valid_up_to()])
                        .is_err_and(|json| json.is_eof())
                {
                    self.incomplete_tail =
                        Some(json!({"line":rows.line,"bytes":bytes,"kind":"utf8_eof"}));
                }
                return Err(error.into());
            }
        };
        let row = serde_json::from_str(line).inspect_err(|error| {
            if self.missing_newline && error.is_eof() {
                self.incomplete_tail =
                    Some(json!({"line":rows.line,"bytes":bytes,"kind":"json_eof"}));
            }
        })?;
        Ok(Some(row))
    }

    pub(super) fn observe(&mut self, r: Record) {
        if r.ty == "meta_update" && r.start_observed == true {
            self.start_observed_seq.get_or_insert(r.seq);
        }
        if let Some(now) = r.captured_at_ms {
            self.wall_clock_rewinds +=
                u64::from(self.last_wall_clock.replace(now).is_some_and(|t| now < t));
        }
        let point = Point {
            seq: r.seq,
            observed_tick: r.observed_tick,
        };
        let kind = if r.ty == "event" {
            r.kind.unwrap_or_default()
        } else {
            r.ty.clone()
        };
        self.contiguous &= self.segments.last().unwrap().last_seq.checked_add(1) == Some(r.seq);
        if r.ty == "end" {
            self.no_reported_loss = r.lost == Some(0) && r.callback_drops == Some(0);
        }
        if r.ty == "battle_end" {
            self.battle_end.get_or_insert(r.seq);
        }
        if let Some(tick) = point.observed_tick {
            let time = r.observed_time.as_f64();
            if let Some(prev) = &self.last_observed
                && tick < prev.tick
            {
                let also_time = prev.time.zip(time).map(|(old, now)| now < old);
                self.joint_rewinds += u64::from(also_time == Some(true));
                let boundary = json!({
                    "before":{"seq":prev.seq,"observed_tick":prev.tick,"kind":prev.kind},
                    "after":{"seq":r.seq,"observed_tick":tick,"kind":kind},
                    "adjacent_seq":prev.seq.checked_add(1) == Some(r.seq),
                    "observed_time_decreased":also_time,
                });
                self.segments.last_mut().unwrap().close(&mut self.trace);
                self.segments
                    .push(Segment::new(self.segments.len() + 1, point, Some(boundary)));
            }
        }
        if r.ty == "event" {
            self.trace.observe(
                &self.buffer,
                &kind,
                point.observed_tick,
                self.layout,
                &mut self.damage_sides,
            );
        }
        self.segments.last_mut().unwrap().add(point, &r.ty, &kind);
        if let Some(tick) = point.observed_tick {
            self.last_observed = Some(Observed {
                seq: r.seq,
                tick,
                time: r.observed_time.as_f64(),
                kind,
            });
        }
    }

    pub(super) fn finish(mut self, error: bool, ended: bool) -> Value {
        self.segments.last_mut().unwrap().close(&mut self.trace);
        let mut combat = 0usize;
        let mut finish = 0usize;
        let mut closed = 0usize;
        let mut bounded = 0usize;
        let mut boards = BTreeMap::<&str, usize>::new();
        let clean = !error
            && ended
            && self.contiguous
            && self.no_reported_loss
            && self.wall_clock_rewinds == 0;
        let mut next_reset = false;
        for segment in self.segments.iter_mut().rev() {
            combat += usize::from(segment.class == "combat_candidate");
            finish += usize::from(segment.class == "finish_only");
            let reset = segment.candidate_break.as_ref().is_some_and(|boundary| {
                boundary["adjacent_seq"] == true && boundary["observed_time_decreased"] == true
            });
            if let Some(checks) = &mut segment.checks {
                if let Some(layout) = &checks.deployment_layout {
                    *boards.entry(layout.region()).or_default() += 1;
                }
                let start_seen = self.initial_partial == Some(false)
                    || self
                        .start_observed_seq
                        .is_some_and(|seq| seq <= segment.first_seq);
                let ends_here = self
                    .battle_end
                    .is_some_and(|seq| (segment.first_seq..=segment.last_seq).contains(&seq));
                let balanced = checks.counts_closed();
                closed += usize::from(balanced);
                checks.bounded_template_counts = clean
                    && start_seen
                    && balanced
                    && segment.missing_ticks == 0
                    && (reset || segment.index == 1 && self.initial_partial == Some(false))
                    && (next_reset || ends_here);
                bounded += usize::from(checks.bounded_template_counts);
            }
            next_reset = reset;
        }
        let count = self.segments.len();
        let last = self.segments.last().unwrap();
        let prefix_records = self.segments.iter().map(|s| s.records).sum::<u64>();
        let missing_ticks = self.segments.iter().map(|s| s.missing_ticks).sum::<u64>();
        let mut result = json!({
            "status":"observation_only",
            "initial_partial":self.initial_partial,"start_observed_seq":self.start_observed_seq,
            "prefix_records":prefix_records,"missing_ticks":missing_ticks,
            "prefix_last_seq":last.last_seq,"end_seen":ended,
            "read_error":error,"missing_final_newline":self.missing_newline,
            "incomplete_tail":self.incomplete_tail,
            "observed_tick_nondecreasing":(prefix_records - missing_ticks >= 2).then_some(count==1),
            "candidate_breaks":count-1,"joint_tick_time_rewinds":self.joint_rewinds,
            "wall_clock_rewinds":self.wall_clock_rewinds,"segment_count":count,
            "combat_candidates":combat,"finish_only":finish,"other":count-combat-finish,
            "closed_template_counts":closed,"bounded_template_counts":bounded
        });
        if self.layout {
            result["deployment_regions"] = json!(boards);
        }
        if self.details {
            result["damage_sides"] = json!(self.damage_sides);
            result["segments"] = json!(self.segments);
            result["scope"] = json!([
                "按记录顺序比较已知 observedTick，回落仅为候选分界。首尾片段可能不完整，片段序号不能当作回合号。",
                "combat_candidate 仅表示部署、出怪和伤害同时出现，不要求回调顺序。finish_only 表示事件中仅有退场。",
                "closed_template_counts 按 enemyId 在同段逐条抵扣此前的 spawn，kill、leak、enemy_finish 均计作退场。它只核对模板数量，不将退场当击杀。",
                "bounded_template_counts 还要求已知开始、文件正常结束且无报告损失、连续序号、墙钟未回退、段内时标齐全。两端需有相邻序号的观测帧与观测时间共同回落，或明确的文件起点和 battle_end。",
                "部署区域按本地 2.8.01 的 ACT3 参考布局核对。copies 仅列投影命中的子图左下角 [行, 列]，不据此判定玩家、对局规则或资源版本。",
                "相邻 sub_01 和 sub_02 战斗段仅按 enemyId 比较前者的漏怪和后者的出怪。匹配数量不证明是同一实例，差异不会用于增删事件。",
                "伤害按模板前缀与此前部署、出怪交叉统计。同一 id 和正 inst 只说明回调键相等。若同键跨多次部署，不据此分配伤害。末次退场与命中可能标在同一观测帧。",
                "可核对每类事件的数量、首末序号和观测时标。观测时间与墙钟均不能确定逐帧顺序、备战或开战时点。",
                "没有独立回合标识、逐轮阵容与随机流。伤害两端的 side 仅按记录计数，不据此判断实际阵营或胜负。"
            ]);
        }
        result
    }
}

#[derive(Default, Serialize)]
pub(super) struct Directory {
    pub(super) files: u64,
    initial_partial: u64,
    missing_start_observation: u64,
    missing_end: u64,
    incomplete_tail: u64,
    read_error: u64,
    with_rewinds: u64,
    segment_count: u64,
    candidate_breaks: u64,
    combat_candidates: u64,
    closed_template_counts: u64,
    bounded_template_counts: u64,
    finish_only: u64,
    other: u64,
    events: BTreeMap<String, u64>,
}

impl Directory {
    pub(super) fn add(&mut self, s: &Value, events: &Value) {
        self.files += 1;
        self.initial_partial += u64::from(s["initial_partial"] == true);
        self.missing_start_observation += u64::from(s["start_observed_seq"].is_null());
        self.missing_end += u64::from(s["end_seen"] == false);
        self.incomplete_tail += u64::from(!s["incomplete_tail"].is_null());
        self.read_error += u64::from(s["read_error"] == true);
        self.with_rewinds += u64::from(s["observed_tick_nondecreasing"] == false);
        self.segment_count += s["segment_count"].as_u64().unwrap_or_default();
        self.candidate_breaks += s["candidate_breaks"].as_u64().unwrap_or_default();
        self.combat_candidates += s["combat_candidates"].as_u64().unwrap_or_default();
        self.closed_template_counts += s["closed_template_counts"].as_u64().unwrap_or_default();
        self.bounded_template_counts += s["bounded_template_counts"].as_u64().unwrap_or_default();
        self.finish_only += s["finish_only"].as_u64().unwrap_or_default();
        self.other += s["other"].as_u64().unwrap_or_default();
        if let Some(counts) = events.as_object() {
            for (kind, count) in counts {
                *self.events.entry(kind.clone()).or_default() += count.as_u64().unwrap_or_default();
            }
        }
    }
}

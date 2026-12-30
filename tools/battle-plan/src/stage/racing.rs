use super::{Catalog, Entry};
use anyhow::{Context, Result, ensure};
use dtnext_data::Record;
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use std::collections::BTreeSet;

const DATA_WAVE: &str = "racing_data_wave";

// RacingSchedulerPreprocessor 按 enemyDataList 原顺序替换第一片段。相同品种可多次参赛。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RacingInput {
    pub sandbox_topic_id: String,
    pub node_id: String,
    pub stage_id: String,
    pub enemy_data_list: Vec<RacingEnemyData>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RacingEnemyData {
    pub inst_id: String,
    pub is_mine: bool,
    pub enemy_key: String,
    pub max_racing_speed: Number,
    pub racing_acceleration: Number,
    pub max_racing_hp: Number,
    pub endurance: Number,
    pub mass_level: i32,
    pub talent_blackboards: Option<Vec<Value>>,
}

impl RacingInput {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            !self.sandbox_topic_id.is_empty()
                && !self.node_id.is_empty()
                && !self.stage_id.is_empty(),
            "missing_racing_location"
        );
        let mut ids = BTreeSet::new();
        for (i, racer) in self.enemy_data_list.iter().enumerate() {
            ensure!(
                !racer.inst_id.is_empty() && ids.insert(&racer.inst_id),
                "invalid_racing_instance:{i}"
            );
            ensure!(!racer.enemy_key.is_empty(), "missing_racing_enemy_key:{i}");
            for (name, value) in [
                ("maxRacingSpeed", &racer.max_racing_speed),
                ("racingAcceleration", &racer.racing_acceleration),
                ("maxRacingHp", &racer.max_racing_hp),
                ("endurance", &racer.endurance),
            ] {
                ensure!(
                    value.as_f64().is_some_and(|v| (v as f32).is_finite()),
                    "invalid_racing_attribute:{i}:{name}"
                );
            }
        }
        ensure!(
            self.enemy_data_list.iter().filter(|r| r.is_mine).count() == 1,
            "expected_one_player_racer"
        );
        Ok(())
    }
}

pub(crate) fn detected(row: Record<'_>) -> bool {
    row.records("Waves")
        .any(|w| w.str("AdvancedWaveTag") == Some(DATA_WAVE))
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub gaps: BTreeSet<String>,
    release: String,
    stage: String,
    asset: String,
    level_hash: String,
    client_verified: bool,
    sandbox_topic_id: String,
    stage_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    node_in_topic_map: Option<bool>,
    required_input: &'static str,
    scope: &'static str,
    data_wave: usize,
    slots: Vec<Slot>,
    spawn_pause: Option<[usize; 3]>,
    random_actions: Vec<RandomAction>,
    constants: Constants,
}

#[derive(Debug, Serialize)]
struct Constants {
    attribute_names: Vec<String>,
    racer_max_value: Vec<i32>,
    racing_hp_factor: f32,
    racing_speed_factor: f32,
    racing_acceleration_factor: f32,
}

impl Constants {
    fn read(data: Record<'_>) -> Result<Self> {
        let constants = data
            .table("ConstData")
            .context("missing_racing_constants")?;
        let names = constants
            .list("AttributeNameList")
            .context("missing_racing_attribute_names")?;
        let caps = constants
            .list("RacerMaxValue")
            .context("missing_racing_attribute_limits")?;
        ensure!(
            names.len() == 5 && caps.len() == 5,
            "unknown_racing_attribute_layout"
        );
        let factor = |key| {
            constants
                .f32(key)
                .filter(|v| v.is_finite() && *v > 0.)
                .with_context(|| format!("invalid_racing_factor:{key}"))
        };
        Ok(Self {
            attribute_names: (0..names.len())
                .map(|i| names.str(i).map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .context("invalid_racing_attribute_names")?,
            racer_max_value: (0..caps.len())
                .map(|i| i32::try_from(caps.i64(i)?).ok())
                .collect::<Option<Vec<_>>>()
                .context("invalid_racing_attribute_limits")?,
            racing_hp_factor: factor("RacingHpFactor")?,
            racing_speed_factor: factor("RacingSpeedFactor")?,
            racing_acceleration_factor: factor("RacingAccelerationFactor")?,
        })
    }
}

#[derive(Debug, Serialize)]
struct Slot {
    index: usize,
    placeholder: String,
    route: usize,
    start: [i32; 2],
    finish: [i32; 2],
    checkpoints: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    racer: Option<RacingEnemyData>,
}

#[derive(Debug, Serialize)]
struct RandomAction {
    location: [usize; 3],
    action_type: i64,
    key: String,
    group: Option<String>,
    pack: Option<String>,
    weight: i64,
}

fn position(route: Record<'_>, field: &str) -> Result<[i32; 2]> {
    let p = route
        .table(field)
        .with_context(|| format!("missing_racing_position:{field}"))?;
    Ok([
        p.i64("Row").context("missing_racing_row")?.try_into()?,
        p.i64("Col").context("missing_racing_column")?.try_into()?,
    ])
}

impl Report {
    fn read_actions(&mut self, c: &Catalog, row: Record<'_>, buf: &[u8]) -> Result<()> {
        for (wi, wave) in row.record_positions("Waves") {
            for (fi, fragment) in wave.record_positions("Fragments") {
                for (ai, action) in fragment.record_positions("Actions") {
                    let location = [wi, fi, ai];
                    let flags = c.layout.flags(buf, action)?;
                    let kind = action
                        .i64("ActionType")
                        .context("missing_racing_action_type")?;
                    let key = action.str("Key").unwrap_or_default();
                    if flags.random {
                        self.random_actions.push(RandomAction {
                            location,
                            action_type: kind,
                            key: key.into(),
                            group: flags.group.map(str::to_owned),
                            pack: flags.pack.map(str::to_owned),
                            weight: c.layout.weight(buf, action)?,
                        });
                        self.gaps
                            .insert("racing_random_actions_not_resolved".into());
                        if kind == 10 {
                            // 通用随机排程尚不支持按组撤离预置物。
                            self.gaps.insert("unsupported_random_action".into());
                        }
                    }
                    if wi == self.data_wave && fi == 0 {
                        // 随机组预处理先于参赛者替换。首片段有筛选时原始次序不足以绑定。
                        ensure!(
                            !flags.random
                                && flags.hidden.is_none()
                                && kind == 0
                                && action.i64("Count") == Some(1)
                                && !key.is_empty()
                                && ai == self.slots.len(),
                            "unsupported_racing_spawn_layout:{ai}"
                        );
                        let (route, extra) = c.layout.route(buf, action)?;
                        ensure!(!extra, "unsupported_racing_extra_route");
                        let path = row
                            .list("Routes")
                            .and_then(|routes| routes.table(route))
                            .context("invalid_racing_route")?;
                        self.slots.push(Slot {
                            index: ai,
                            placeholder: key.into(),
                            route,
                            start: position(path, "StartPosition")?,
                            finish: position(path, "EndPosition")?,
                            checkpoints: path
                                .table_list_or_empty("Checkpoints")
                                .context("invalid_racing_checkpoints")?
                                .len(),
                            racer: None,
                        });
                    } else if kind == 7 && key == "racing_spawn_pause" {
                        ensure!(
                            self.spawn_pause.replace(location).is_none(),
                            "ambiguous_racing_start_pause"
                        );
                        self.gaps.insert("racing_spawn_pause_not_simulated".into());
                    } else {
                        self.gaps
                            .insert(format!("racing_action_not_simulated:{kind}"));
                    }
                }
            }
        }
        ensure!(!self.slots.is_empty(), "missing_racing_slots");
        Ok(())
    }

    fn bind(
        &mut self,
        topic: Record<'_>,
        data: Record<'_>,
        row: Record<'_>,
        input: &RacingInput,
    ) -> Result<()> {
        input.validate()?;
        ensure!(
            input.sandbox_topic_id == self.sandbox_topic_id && input.stage_id == self.stage_id,
            "racing_stage_mismatch"
        );
        ensure!(
            input.enemy_data_list.len() == self.slots.len(),
            "racing_slot_count:expected={}",
            self.slots.len()
        );
        self.node_id = Some(input.node_id.clone());
        self.node_in_topic_map = topic.list("MapData").map(|maps| {
            maps.records()
                .filter_map(|x| x.table("Value"))
                .any(|m| m.dict_record("Nodes", &input.node_id).is_some())
        });
        if self.node_in_topic_map == Some(false) {
            self.gaps
                .insert("racing_node_not_found_in_static_maps".into());
        }
        self.gaps
            .insert("racing_node_stage_assignment_unverified".into());
        for (slot, racer) in self.slots.iter_mut().zip(&input.enemy_data_list) {
            let id = racer.enemy_key.as_str();
            ensure!(
                data.dict_record("RacerBasicInfo", id)
                    .is_some_and(|v| v.str("RacerId") == Some(id)),
                "unknown_racing_species:{id}"
            );
            ensure!(
                row.records("EnemyDbRefs")
                    .any(|entry| entry.str("Id") == Some(id)),
                "racing_enemy_outside_level:{id}"
            );
            match racer.talent_blackboards.as_deref() {
                None => {
                    self.gaps.insert("racing_talent_blackboards_unknown".into());
                }
                Some([]) => {}
                Some(_) => {
                    self.gaps.insert("racing_talents_not_simulated".into());
                }
            }
            slot.racer = Some(racer.clone());
        }
        Ok(())
    }
}

pub(crate) fn inspect(
    c: &Catalog,
    e: &Entry,
    row: Record<'_>,
    buf: &[u8],
    input: Option<&RacingInput>,
) -> Result<Option<Report>> {
    let mut waves = row
        .record_positions("Waves")
        .filter(|(_, w)| w.str("AdvancedWaveTag") == Some(DATA_WAVE));
    let Some((data_wave, _)) = waves.next() else {
        ensure!(input.is_none(), "racing_input_outside_race");
        return Ok(None);
    };
    ensure!(waves.next().is_none(), "multiple_racing_data_waves");
    ensure!(
        c.context.sandbox_battle.is_none() && c.context.rogue_battle.is_none(),
        "mixed_racing_battle_modes"
    );
    let mode = e
        .mode
        .as_ref()
        .filter(|v| v.kind == "SandboxV2StageData")
        .context("racing_requires_sandbox_v2_stage")?;
    let topic_id = mode
        .path
        .strip_prefix("sandbox_perm_table/Detail/SandboxV2TemplateData/")
        .and_then(|path| path.split_once("/Value/StageData/"))
        .map(|(id, _)| id)
        .context("missing_racing_topic")?;
    let stage_id = mode.stage_id.as_deref().context("missing_racing_stage")?;
    let topic = c
        .pkg
        .root("sandbox_perm_table")
        .and_then(|r| r.table("Detail"))
        .and_then(|r| r.dict_record("SandboxV2TemplateData", topic_id))
        .context("missing_racing_topic_data")?;
    let data = topic.table("RacingData").context("missing_racing_data")?;
    let mut report = Report {
        release: c.release.clone(),
        stage: e.id.clone(),
        asset: e.asset.clone(),
        level_hash: dtnext_data::resources::sha256(buf),
        client_verified: false,
        gaps: BTreeSet::from([
            "racing_motion_and_collisions_not_simulated".into(),
            "racing_items_and_recovery_not_simulated".into(),
            "racing_finish_and_ranking_not_simulated".into(),
        ]),
        sandbox_topic_id: topic_id.to_owned(),
        stage_id: stage_id.to_owned(),
        node_id: None,
        node_in_topic_map: None,
        required_input: "RacingInput { sandboxTopicId, nodeId, stageId, enemyDataList: [{ instId, isMine, enemyKey, maxRacingSpeed, racingAcceleration, maxRacingHp, endurance, massLevel, talentBlackboards }] }",
        scope: "仅核对起跑槽和开赛名单。槽号、路线号和动作下标从零起，坐标按行、列列出。属性保留 RacingEnemyData 原值，未应用天赋、局内修正和单位换算。静态地图仅能查节点是否出现，节点和赛道的实际绑定取决于本局存档。比赛按成绩排名，不能按消灭敌人或漏怪判胜。",
        data_wave,
        slots: Vec::new(),
        spawn_pause: None,
        random_actions: Vec::new(),
        constants: Constants::read(data)?,
    };
    report.read_actions(c, row, buf)?;
    if c.battle_seed.is_some() {
        report.gaps.insert("racing_battle_seed_not_applied".into());
    }
    if c.context.map_seed.is_some() {
        report.gaps.insert("racing_map_seed_not_applied".into());
    }
    if !c.context.conditions.is_empty() {
        report.gaps.insert("racing_conditions_not_applied".into());
    }
    if c.client_version.as_deref() != Some("2.8.01") {
        ensure!(
            input.is_none(),
            "racing_input_requires_matching_client_version"
        );
        report
            .gaps
            .insert("racing_client_version_unverified".into());
    }
    if let Some(input) = input {
        report.bind(topic, data, row, input)?;
    } else {
        report.gaps.insert("missing_sandbox_racing_input".into());
    }
    Ok(Some(report))
}

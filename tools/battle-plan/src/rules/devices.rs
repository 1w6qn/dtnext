use super::*;
pub(crate) mod fields;
use crate::map::{Facing, Mask, OBSTACLE_COST};
use serde::{Deserialize, Serialize};

const RELIC_CONTROLLER: &str = "trap_251_buftrp";

// 这三个资源版本的 btl_pfb_tokens_0、btl_pfb_tokens_1、btl_pfb_tokens_2 各自哈希及长度相同。
pub(super) fn known_token_bundle(pkg: &Package) -> bool {
    pkg.release.as_ref().is_some_and(|release| {
        release.client_version.as_deref() == Some("2.8.01")
            && matches!(
                release.res_version.as_deref(),
                Some(
                    "26-12-16-17-03-02-23582173"
                        | "26-12-17-13-47-37-69677923"
                        | "26-12-23-16-38-06-15908684"
                )
            )
    })
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub skill_id: String,
    pub ready: u32,
    pub cost: i32,
    pub effect: DeviceEffect,
}

#[derive(Clone, Debug)]
pub enum DeviceEffect {
    Emp { attack: i32, stun: u32, mask: Mask },
    Support { formation: Vec<crate::sim::Pick> },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DevicePlacement {
    pub(crate) id: String,
    alias: Option<String>,
    pub(crate) position: (i16, i16),
    pub(crate) skill: Option<String>,
    pub(crate) hidden: bool,
    model: Model,
    #[serde(skip_serializing_if = "Option::is_none")]
    blower: Option<Blower>,
    #[serde(skip_serializing_if = "Option::is_none")]
    highland: Option<Highland>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pollution: Option<pollution::Pollution>,
    ground_cost: Option<u64>,
    gaps: BTreeSet<String>,
}

impl DevicePlacement {
    pub(crate) fn is_tree(&self) -> bool {
        matches!(self.model, Model::Tree)
    }

    pub(crate) fn mechanism(&self) -> Option<&'static str> {
        match self.model {
            Model::Tree => Some("snow_tree"),
            Model::Active if self.id == "trap_346_msos" => Some("support_signal"),
            Model::Active => Some("emp"),
            Model::Obstacle => Some("destructible_obstacle"),
            Model::CityBarricade => Some("city_barricade"),
            Model::RelicController => Some("relic_controller"),
            Model::StaticObstacle => Some("static_obstacle"),
            Model::Blower => Some("blower"),
            Model::Highland => Some("highland"),
            Model::Pollution => Some("pollution"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Model {
    Hidden,
    Active,
    Roadblock,
    Obstacle,
    CityBarricade,
    RelicController,
    StaticObstacle,
    Tree,
    Blower,
    Highland,
    Pollution,
    Unsupported,
}

#[derive(Default)]
pub(super) struct Preplaced {
    pub characters: BTreeSet<String>,
    pub placements: Vec<DevicePlacement>,
    pub active: BTreeMap<u16, Device>,
    pub roadblocks: BTreeMap<u16, roadblock::Barrier>,
    pub obstacles: BTreeMap<u16, obstacle::Obstacle>,
    pub obstacle_presets: BTreeMap<String, obstacle::ObstaclePreset>,
    pub crate_card: Option<obstacle::CrateCard>,
    pub pollution: Option<pollution::Pollution>,
}

enum Placement {
    Active(Device),
    Roadblock(roadblock::Barrier),
    Obstacle(obstacle::Obstacle),
    RelicController,
    StaticObstacle,
    Tree,
    Blower(Blower),
    Highland(Highland),
    Pollution(pollution::Pollution),
}

pub(super) fn highland_override(m: &Modifier) -> Option<Highland> {
    if m.key != "char_talent_blackb_assign"
        || m.duplicate.is_some()
        || m.profession != 1023
        || m.tile != 3
        || m.targets.len() != 2
        || m.values.len() != 2
        || m.text("char").ok()? != "trap_103_ymdgct"
        || m.text("talent_key").ok()? != "1"
    {
        return None;
    }
    let up = m.num("ymdgct_damage_scale[up].damage_scale").ok()?;
    let down = m.num("ymdgct_damage_scale[down].damage_scale").ok()?;
    (up > 0. && up.is_finite() && down > 0. && down.is_finite()).then_some(Highland { up, down })
}

pub(super) fn load(
    pkg: &Package,
    preset: &crate::stage::presets::Presets<'_>,
    board: &mut Board,
    highland: Option<Highland>,
    changes: &obstacle::Adjustments,
    warnings: &mut BTreeSet<String>,
) -> Result<Preplaced> {
    let mut devices = Preplaced::default();
    let mut occupied = BTreeMap::new();
    let mut original_deploy = BTreeMap::new();
    let mut controllers = 0;
    devices.characters.extend(
        preset
            .character_insts
            .iter()
            .filter(|p| p.available())
            .map(|p| p.id.clone()),
    );
    for token in &preset.token_insts {
        let pos = token.position.context("missing_device_position")?;
        let position = (pos.row, pos.col);
        if !token.hidden && token.id != RELIC_CONTROLLER {
            *occupied.entry(position).or_insert(0usize) += 1;
            if token.id == pollution::ID {
                controllers += 1;
            }
        }
        if obstacle::supported(&token.id) {
            let cell = board
                .cell(pos.row, pos.col)
                .context("obstacle_out_of_bounds")?;
            original_deploy.insert(cell, board.tiles[usize::from(cell)].deploy);
        }
        devices.placements.push(DevicePlacement {
            id: token.id.clone(),
            alias: token.alias.clone(),
            position,
            skill: token.skill_id.clone(),
            hidden: token.hidden,
            model: if token.hidden {
                Model::Hidden
            } else {
                Model::Unsupported
            },
            ground_cost: None,
            blower: None,
            highland: None,
            pollution: None,
            gaps: token.gaps.clone(),
        });
    }
    let mut keys = BTreeMap::new();
    for item in preset
        .token_insts
        .iter()
        .chain(&preset.token_cards)
        .chain(&preset.character_insts)
        .chain(&preset.character_cards)
    {
        *keys.entry(item.key()).or_insert(0usize) += 1;
    }
    // 隐藏状态已按 level_predefines_enable 结算。动态装置保留原始地块，等脚本激活。
    for ((site, token), &unit) in devices
        .placements
        .iter_mut()
        .zip(&preset.token_insts)
        .zip(&preset.device_rows)
    {
        let id = site.id.as_str();
        if site.hidden && !obstacle::supported(id) {
            continue;
        }
        let cell = board.pos(unit, "Position")?;
        let placement = if id == RELIC_CONTROLLER {
            relic_controller(pkg, unit).map(|()| Placement::RelicController)
        } else if !site.hidden && occupied[&site.position] > 1 {
            Err(anyhow::anyhow!("overlapping_devices:{cell}"))
        } else if id == pollution::ID && controllers > 1 {
            Err(anyhow::anyhow!("multiple_pollution_controllers"))
        } else if obstacle::supported(id) {
            let tile = &board.tiles[usize::from(cell)];
            if tile.walk && !tile.hole {
                obstacle::placed(pkg, unit, id, original_deploy[&cell], changes)
                    .map(Placement::Obstacle)
            } else {
                Err(anyhow::anyhow!("unsupported_obstacle_terrain"))
            }
        } else {
            resolve(pkg, unit, id, board, cell)
        };
        if !site.hidden && id != RELIC_CONTROLLER && !matches!(placement, Ok(Placement::Tree)) {
            board.tiles[usize::from(cell)].deploy = 0;
        }
        match placement {
            Ok(Placement::Active(device)) => {
                site.model = Model::Active;
                devices.active.insert(cell, device);
            }
            Ok(Placement::Roadblock(barrier)) => {
                site.model = Model::Roadblock;
                board.tiles[usize::from(cell)].deploy = barrier.original_deploy;
                devices.roadblocks.insert(cell, barrier);
            }
            Ok(Placement::Obstacle(obstacle)) => {
                if keys[token.key()] == 1 {
                    devices.obstacle_presets.insert(
                        token.key().into(),
                        obstacle::ObstaclePreset {
                            cell,
                            hidden: site.hidden,
                            obstacle: obstacle.clone(),
                        },
                    );
                } else if site.hidden {
                    site.gaps.insert("ambiguous_obstacle_alias".into());
                    warnings.insert(format!("device:{id}:ambiguous_obstacle_alias"));
                }
                if !site.hidden {
                    if obstacle.reroutes {
                        site.model = Model::Obstacle;
                        board.tiles[usize::from(cell)].obstacle = true;
                        site.ground_cost = Some(OBSTACLE_COST);
                    } else {
                        site.model = Model::CityBarricade;
                    }
                    devices.obstacles.insert(cell, obstacle);
                }
            }
            Ok(Placement::RelicController) => site.model = Model::RelicController,
            Ok(Placement::Tree) => site.model = Model::Tree,
            Ok(Placement::Blower(wind)) => {
                site.model = Model::Blower;
                site.blower = Some(wind);
                let (row, col) = site.position;
                let (dr, dc) = wind.dir.rotate(0, 1);
                board.has_wind = true;
                for n in 1..=3 {
                    if let Some(target) = board.cell(row + dr * n, col + dc * n) {
                        let area = &mut board.tiles[usize::from(target)].blowers;
                        if !area.is_empty() {
                            warnings.insert("device:trap_013_blower:overlap_unverified".into());
                        }
                        area.push((cell, wind));
                    }
                }
                warnings.insert("device:trap_013_blower:polling_and_stacking_unverified".into());
            }
            Ok(Placement::Highland(base)) => {
                site.model = Model::Highland;
                let resolved = highland.unwrap_or(base);
                site.highland = Some(resolved);
                if board.highland.replace(resolved).is_some() {
                    warnings.insert("device:trap_103_ymdgct:multiple_controllers".into());
                }
                warnings.insert(
                    "device:trap_103_ymdgct:layer_mark_and_block_transition_unverified".into(),
                );
            }
            Ok(Placement::Pollution(effect)) => {
                site.model = Model::Pollution;
                site.pollution = Some(effect);
                devices.pollution = Some(effect);
            }
            Ok(Placement::StaticObstacle) => {
                site.model = Model::StaticObstacle;
                board.tiles[usize::from(cell)].obstacle = true;
                site.ground_cost = Some(OBSTACLE_COST);
                for reason in [
                    "obstacle_blocking_and_damage_not_simulated",
                    "obstacle_destruction_and_rerouting_not_simulated",
                ] {
                    site.gaps.insert(reason.into());
                    warnings.insert(format!("device:{id}:{reason}"));
                }
            }
            Err(reason) => {
                site.gaps.insert(format!("{reason:#}"));
                warnings.insert(format!("device:{id}:{reason:#}"));
            }
        }
    }
    if board.highland.is_none()
        && (highland.is_some() || board.tiles.iter().any(|t| t.fortification))
    {
        warnings.insert("terrain:tile_passable_wall:highland_controller_unresolved".into());
    }
    if devices.pollution.is_none() && board.tiles.iter().any(|t| t.terrain.pollution.is_some()) {
        warnings.insert("terrain:tile_toxic:pollution_controller_unresolved".into());
    }
    let mut cards = preset
        .token_cards
        .iter()
        .zip(&preset.device_card_rows)
        .filter(|(p, _)| p.id == obstacle::CRATE);
    if let Some((card, &row)) = cards.next() {
        if cards.next().is_some() || keys[card.key()] != 1 {
            warnings.insert(format!("device:{}:ambiguous_crate_card", card.id));
        } else {
            match obstacle::card(pkg, row, card.key(), card.hidden, changes) {
                Ok(data) => devices.crate_card = Some(data),
                Err(reason) => {
                    warnings.insert(format!("device:{}:{reason:#}", card.id));
                }
            }
        }
    }
    if preset
        .token_cards
        .iter()
        .any(|p| !p.hidden && (p.id != obstacle::CRATE || devices.crate_card.is_none()))
    {
        warnings.insert("predefined_cards_not_used".into());
    }
    Ok(devices)
}

// 遗物中枢默认只记录 sky_total_count，不攻击、不改地块。以它为目标的藏品效果
// 来自本局的 global_buff_normal，仍须由对应模式词条独立解析。
fn relic_controller(pkg: &Package, unit: Record<'_>) -> Result<()> {
    ensure!(
        known_token_bundle(pkg),
        "unverified_relic_controller_prefab"
    );
    let token = pkg
        .character(RELIC_CONTROLLER)
        .context("missing_device_definition")?;
    let inst = unit.table("Inst").context("missing_device_instance")?;
    ensure!(
        inst.str("CharacterKey") == Some(RELIC_CONTROLLER)
            && inst.i64("Phase") == Some(0)
            && inst.i64("Level") == Some(1)
            && inst.i64("PotentialRank") == Some(0)
            && token.i64("Profession") == Some(256)
            && token
                .records("Phases")
                .next()
                .and_then(|p| p.str("CharacterPrefabKey"))
                == Some(RELIC_CONTROLLER)
            && token.table("Trait").is_none()
            && token.records("Talents").next().is_none()
            && token.list("Skills").is_some_and(|v| v.is_empty())
            && unit.i64("SkillIndex") == Some(-1)
            && [
                "MasterInfos",
                "OverrideSkillBlackboard",
                "OverrideTalents",
                "UniEquipIds"
            ]
            .into_iter()
            .all(|key| unit.list(key).is_none_or(|list| list.is_empty())),
        "unsupported_relic_controller_configuration"
    );
    Ok(())
}

// 手动技能本身不能证明装置闲置时无影响。仍可能存在受击、占路、光环或脚本交互。
fn resolve(
    pkg: &Package,
    unit: Record<'_>,
    id: &str,
    board: &Board,
    cell: u16,
) -> Result<Placement> {
    let inst = unit.table("Inst").context("missing_device_instance")?;
    let token = pkg.character(id).context("missing_device_definition")?;
    let phase = token
        .list("Phases")
        .and_then(|rows| rows.table(inst.i64("Phase")?.try_into().ok()?))
        .context("missing_device_phase")?;
    ensure!(
        unit.records("OverrideTalents").next().is_none()
            && unit.records("UniEquipIds").next().is_none(),
        "device_overrides_not_simulated"
    );
    match id {
        "trap_013_blower" => return fields::blower(pkg, unit).map(Placement::Blower),
        "trap_103_ymdgct" => return fields::highland(pkg, unit).map(Placement::Highland),
        pollution::ID => return pollution::load(pkg, unit).map(Placement::Pollution),
        _ => {}
    }
    ensure!(
        token.table("Trait").is_none() && token.records("Talents").next().is_none(),
        "device_trait_or_talent_not_simulated"
    );
    let slots = token.list("Skills").context("unknown_device_interaction")?;
    ensure!(
        slots.len() == 1 && unit.i64("SkillIndex") == Some(0),
        "unresolved_device_skill_selection"
    );
    let slot = slots.table(0).context("missing_device_skill_slot")?;
    ensure!(
        slot.nonempty_str("OverridePrefabKey").is_none()
            && slot.nonempty_str("OverrideTokenKey").is_none(),
        "unresolved_device_skill_override"
    );
    let skill_id = slot
        .nonempty_str("SkillId")
        .context("missing_device_skill_id")?;
    let levels = pkg
        .skill(skill_id)
        .and_then(|skill| skill.list("Levels"))
        .context("missing_device_skill")?;
    let index = unit
        .i64("MainSkillLvl")
        .and_then(|level| usize::try_from(level - 1).ok())
        .context("missing_device_skill_level")?;
    let skill = levels.table(index).context("invalid_device_skill_level")?;
    match skill.enum_name("SkillType", "enum__Torappu_SkillType") {
        Some("MANUAL") => {}
        Some("PASSIVE") if id == roadblock::ID && skill_id == roadblock::SKILL => {
            let original_deploy = board.tiles[usize::from(cell)].deploy;
            return roadblock::load(pkg, unit, phase, skill, original_deploy)
                .map(Placement::Roadblock);
        }
        Some("PASSIVE") if (id, skill_id) == ("trap_106_smtree", "sktok_smtree") => {
            ensure!(
                inst.str("CharacterKey") == Some(id)
                    && index == 0
                    && skill
                        .nonempty_str("PrefabId")
                        .is_none_or(|key| key == skill_id)
                    && unit.records("OverrideSkillBlackboard").next().is_none()
                    && unit.records("MasterInfos").next().is_none(),
                "unsupported_tree_configuration"
            );
            return Ok(Placement::Tree);
        }
        Some("PASSIVE") => {
            let description = match (id, skill_id) {
                ("trap_044_duruin", "sktok_duruin") => "改变敌人的行进路线",
                _ => bail!("passive_skill_not_simulated:{skill_id}"),
            };
            let tile = &board.tiles[usize::from(cell)];
            ensure!(tile.walk && !tile.hole, "unsupported_obstacle_terrain");
            ensure!(
                inst.str("CharacterKey") == Some(id)
                    && unit.records("MasterInfos").next().is_none()
                    && unit.records("OverrideSkillBlackboard").next().is_none()
                    && skill.records("Blackboard").next().is_none()
                    && skill
                        .nonempty_str("PrefabId")
                        .is_none_or(|key| key == skill_id)
                    && skill.str("Description").is_some_and(|text| {
                        text.starts_with(description) && text.contains("敌人会破坏此")
                    }),
                "unsupported_obstacle_configuration"
            );
            return Ok(Placement::StaticObstacle);
        }
        Some("AUTO") => bail!("auto_skill_not_simulated:{skill_id}"),
        _ => bail!("unknown_device_trigger:{skill_id}"),
    }
    let data = phase.records("AttributesKeyFrames").collect::<Vec<_>>();
    ensure!(
        !data.is_empty()
            && data.iter().all(|row| row
                .table("Data")
                .is_some_and(|v| v.i64("BlockCnt") == Some(0) && v.i64("TauntLevel") == Some(0))),
        "device_block_or_targeting_not_simulated"
    );
    let sp = skill.table("SpData").context("missing_device_sp")?;
    ensure!(
        sp.enum_name("SpType", "enum__Torappu_SpType") == Some("INCREASE_WITH_TIME")
            && sp.i64("MaxChargeTime") == Some(1),
        "unsupported_device_charge"
    );
    let initial = sp.i64("InitSp").context("missing_device_initial_sp")?;
    let required = sp.i64("SpCost").context("missing_device_sp_cost")?;
    let increment = sp.f32("Increment").context("missing_device_sp_rate")?;
    ensure!(
        (0..=required).contains(&initial) && increment.is_finite() && increment > 0.,
        "invalid_device_charge"
    );
    let ready = frames((required - initial) as f32 / increment)?;
    match skill.nonempty_str("PrefabId") {
        Some("sktok_msos_1")
            if id == "trap_346_msos"
                && token.str("Description") == Some("不会受到攻击")
                && unit.records("OverrideSkillBlackboard").next().is_none()
                && data
                    .iter()
                    .all(|row| row.table("Data").and_then(|v| v.i64("Atk")) == Some(0)) =>
        {
            return Ok(Placement::Active(Device {
                id: id.to_owned(),
                skill_id: skill_id.to_owned(),
                ready,
                cost: 0,
                effect: DeviceEffect::Support {
                    formation: Vec::new(),
                },
            }));
        }
        Some("sktok_emp") if phase.nonempty_str("RangeId").is_none() => {}
        _ => bail!("manual_device_idle_effect_unknown:{skill_id}"),
    }
    let mut params = BTreeMap::new();
    for (source, field) in [(skill, "Blackboard"), (unit, "OverrideSkillBlackboard")] {
        let mut seen = BTreeSet::new();
        for argument in source.records(field) {
            let key = argument
                .nonempty_str("Key")
                .context("missing_device_parameter")?;
            ensure!(
                matches!(key, "cost" | "stun")
                    && seen.insert(key)
                    && argument.nonempty_str("ValueStr").is_none(),
                "unsupported_device_parameter:{key}"
            );
            params.insert(key, argument.f32("Value").context("missing_device_value")?);
        }
    }
    let cost = *params.get("cost").context("missing_activation_cost")?;
    ensure!(
        cost.fract() == 0. && (0.0..=i32::MAX as f32).contains(&cost),
        "invalid_activation_cost"
    );
    let stun = frames(*params.get("stun").context("missing_stun_duration")?)?;
    let level = inst.i64("Level").context("missing_device_level")?;
    let attack = attack(&data, level)?;
    let range = skill
        .nonempty_str("RangeId")
        .context("missing_device_range")?;
    Ok(Placement::Active(Device {
        id: id.to_owned(),
        skill_id: skill_id.to_owned(),
        ready,
        cost: cost as i32,
        effect: DeviceEffect::Emp {
            attack,
            stun,
            mask: area(pkg, range, board, cell)?,
        },
    }))
}

fn attack(rows: &[Record<'_>], level: i64) -> Result<i32> {
    let lower = rows
        .iter()
        .rev()
        .find(|r| r.i64("Level").is_some_and(|n| n <= level))
        .context("device_level_below_minimum")?;
    let upper = rows
        .iter()
        .find(|r| r.i64("Level").is_some_and(|n| n >= level))
        .context("device_level_above_maximum")?;
    let value = |r: &Record<'_>| -> Result<(i64, f64)> {
        let data = r.table("Data").context("missing_device_attributes")?;
        ensure!(
            data.f32("SpRecoveryPerSec") == Some(1.),
            "unsupported_device_sp_recovery"
        );
        Ok((
            r.i64("Level").context("missing_device_level")?,
            data.i64("Atk").context("missing_device_attack")? as f64,
        ))
    };
    let (lo, a) = value(lower)?;
    let (hi, b) = value(upper)?;
    Ok(if lo == hi {
        a
    } else {
        a + (b - a) * (level - lo) as f64 / (hi - lo) as f64
    }
    .round() as i32)
}

fn area(pkg: &Package, id: &str, board: &Board, cell: u16) -> Result<Mask> {
    #[derive(Deserialize)]
    struct Range {
        grids: Vec<Offset>,
    }
    #[derive(Deserialize)]
    struct Offset {
        row: i16,
        col: i16,
    }
    let ranges = pkg.cached_projection(|| -> Result<BTreeMap<String, Range>> {
        let bytes = pkg
            .table("range_table")
            .and_then(|t| t.json())
            .context("missing_range_table")?;
        Ok(dtnext_json::from_slice(bytes)?)
    });
    let range = ranges
        .as_ref()
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e:#}"))?
        .get(id)
        .context("unknown_device_range")?;
    let offsets = range
        .grids
        .iter()
        .map(|v| (v.row, v.col))
        .collect::<Vec<_>>();
    let mask = board.mask(cell, Facing::Right, &offsets);
    ensure!(
        !offsets.is_empty()
            && Facing::ALL
                .into_iter()
                .all(|dir| board.mask(cell, dir, &offsets) == mask),
        "unsupported_directional_device"
    );
    Ok(mask)
}

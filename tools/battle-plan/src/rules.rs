//! 按关卡难度筛选原生词条，再应用本局已经结算的额外条件。
use crate::{
    context::{BattleContext, Condition},
    map::Board,
    roster::{FPS, Operator},
    source::Entry,
    stage::{Enemy, frames},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record, record::strings};
use std::collections::{BTreeMap, BTreeSet};

mod devices;
pub(crate) mod environment;
mod modifier;
pub(crate) mod obstacle;
pub(crate) mod pollution;
pub(crate) mod roadblock;
pub(crate) use devices::fields::{Blower, Highland};
pub use devices::{Device, DeviceEffect};
use environment::{Environment, Inputs};
use modifier::{Action, Attributes, Modifier};

impl Condition {
    fn modifiers(&self, warnings: &mut BTreeSet<String>) -> Result<Vec<Modifier>> {
        ensure!(!self.id.trim().is_empty(), "empty_condition_id");
        let origin = format!("{}:{}", self.source, self.id);
        if self.runes.is_empty() {
            warnings.insert(format!("unresolved_condition:{origin}"));
        }
        self.runes
            .iter()
            .enumerate()
            .map(|(index, rune)| {
                Modifier::from_context(rune, format!("{origin}:{index}"))
                    .with_context(|| format!("condition:{origin}:{index}"))
            })
            .collect()
    }

    pub(crate) fn gaps(&self) -> Result<BTreeSet<String>> {
        let mut warnings = BTreeSet::new();
        let mut inputs = Inputs::default();
        for mut m in self.modifiers(&mut warnings)? {
            let _ = m.prepare(&mut inputs, &mut warnings)?;
        }
        Ok(warnings)
    }
}

#[derive(Clone, Debug)]
pub struct Rules {
    pub dp: i32,
    pub cap: i32,
    pub cap_ceiling: i32,
    pub(crate) pollution: Option<pollution::Pollution>,
    pub interval: u32,
    pub on_kill: i32,
    pub(crate) environment: Environment,
    pub(crate) no_manual_withdraw: bool,
    pub limit: usize,
    pub squad: usize,
    pub hp: i32,
    pub(crate) steering: bool,
    pub timeout: u32,
    pub devices: BTreeMap<u16, Device>,
    pub(crate) predefined_devices: Vec<devices::DevicePlacement>,
    pub(crate) roadblocks: BTreeMap<u16, roadblock::Barrier>,
    pub(crate) obstacles: BTreeMap<u16, obstacle::Obstacle>,
    pub(crate) obstacle_presets: BTreeMap<String, obstacle::ObstaclePreset>,
    pub(crate) crate_card: Option<obstacle::CrateCard>,
    hidden: BTreeMap<String, bool>,
    pub replace: BTreeMap<String, String>,
    mods: Vec<Modifier>,
}

impl Rules {
    pub(crate) fn scripted_only(
        opt: Record<'_>,
        preset: &crate::stage::presets::Presets<'_>,
    ) -> bool {
        // 关卡直接放置的角色和行动指令不消耗玩家部署位。只认原始零上限，不能由减员词条推断。
        opt.i64("CharacterLimit") == Some(0)
            && preset.fixed
            && !preset.selectable
            && preset.character_cards.is_empty()
    }

    pub(crate) fn group_enabled(&self, group: Option<&str>) -> bool {
        group.is_none_or(|key| self.hidden.get(key).copied().unwrap_or_default())
    }

    pub(crate) fn load(
        pkg: &Package,
        entry: &Entry,
        row: Record<'_>,
        buf: &[u8],
        roster: &[Operator],
        preset: &crate::stage::presets::Presets<'_>,
        context: &BattleContext,
        warnings: &mut BTreeSet<String>,
    ) -> Result<(Board, Vec<Operator>, Self)> {
        let mut board = Board::load(pkg, row, buf, warnings)?;
        let mut ops = roster.to_vec();
        let mut attributes = vec![Attributes::default(); ops.len()];
        let mut obstacles = obstacle::Adjustments::new(preset);
        let opt = row.table("Options").context("missing_options")?;
        let scripted_only = Self::scripted_only(opt, preset);
        if opt.i64("CharacterLimit") == Some(0)
            && entry.mode.as_ref().is_some_and(|mode| {
                mode.table() == "sandbox_perm_table" && mode.kind == "SandboxV2StageData"
            })
            && preset.character_cards.is_empty()
            && preset.character_insts.is_empty()
            && preset
                .token_insts
                .iter()
                .zip(&preset.device_rows)
                .any(|(token, row)| {
                    !token.hidden
                        && token.skill_id.as_deref() == Some("sktok_npccom")
                        && row.records("OverrideSkillBlackboard").any(|field| {
                            field.str("Key") == Some("dialogue_config_signal_key")
                                && field.nonempty_str("ValueStr").is_some()
                        })
                })
        {
            bail!("sandbox_dialogue_not_simulated");
        }
        let mut interval = opt.f32("CostIncreaseTime").context("missing_dp_period")?;
        let mut dp = opt.i64("InitialCost").context("missing_initial_dp")? as i32;
        let mut cap = opt.i64("MaxCost").context("missing_dp_cap")? as i32;
        let mut cap_ceiling = cap;
        let mut limit = opt.i64("CharacterLimit").context("missing_deploy_limit")? as i32;
        let mut hp = opt.i64("MaxLifePoint").context("missing_life")? as i32;
        let mut squad = entry.slots;
        let mut hidden = BTreeMap::new();
        let mut replace = BTreeMap::new();
        let mut mods = Vec::new();
        let mut excluded = strings(row.list("ExcludeCharIdList"))
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        ensure!(
            matches!(entry.difficulty, 1 | 2 | 4 | 8),
            "unsupported_difficulty"
        );
        let mut runes = row
            .records("Runes")
            .filter(|r| r.i64("DifficultyMask").unwrap_or_default() & entry.difficulty != 0)
            .filter(|r| {
                !matches!(
                    r.str("Key"),
                    Some(
                        "level_predefines_enable"
                            | "level_input_card_delete"
                            | "level_deck_cards_enable"
                    )
                )
            })
            .map(Modifier::read)
            .collect::<Result<Vec<_>>>()?;
        if entry.difficulty > 1 && runes.is_empty() {
            bail!("missing_difficulty_rules")
        }
        for condition in &context.conditions {
            runes.extend(condition.modifiers(warnings)?);
        }
        let mut inputs = Inputs::default();
        let mut highland = None;
        let mut no_manual_withdraw = false;
        for mut m in runes {
            if m.apply_reed(&mut board, warnings) {
                continue;
            }
            if let Some(value) = devices::highland_override(&m) {
                highland = Some(value);
                continue;
            }
            if obstacles.modify_count(&m)? {
                continue;
            }
            let Some(action) = m.prepare(&mut inputs, warnings)? else {
                continue;
            };
            match action {
                Action::Operators => m.apply_operators(
                    &mut ops,
                    &mut attributes,
                    &mut obstacles,
                    &mut excluded,
                    warnings,
                )?,
                Action::Enemies => mods.push(m),
                Action::NoManualWithdraw => no_manual_withdraw = true,
                Action::Forbid => restrict(&mut board, m.text("location")?, warnings)?,
                Action::SetLife => hp = m.integer("value")?,
                Action::AddLife => {
                    hp = hp
                        .checked_add(m.integer("value")?)
                        .context("invalid_life")?
                }
                Action::AddLimit => {
                    limit = limit
                        .checked_add(m.integer("value")?)
                        .context("invalid_limit")?
                }
                Action::Squad => squad = squad.min(m.integer("value")?.try_into()?),
                Action::Recovery => interval *= m.num("scale")?,
                Action::AddDp => dp = dp.checked_add(m.integer("value")?).context("invalid_dp")?,
                Action::SetDp => dp = m.integer("cost")?,
                Action::Cap => {
                    cap = m.integer("max_cost")?;
                    cap_ceiling = m.integer("max_cost_ceil")?;
                }
                Action::Group(enable) => {
                    hidden.insert(m.text("key")?.to_owned(), enable);
                }
                Action::Replace => {
                    replace.insert(m.text("key")?.to_owned(), m.text("value")?.to_owned());
                }
            }
        }
        if row.records("OptionalRunes").next().is_some() {
            warnings.insert("optional_modifiers_unselected".into());
        }
        let on_kill = global_buffs(row, &mut inputs, warnings)?;
        let preplaced = devices::load(pkg, preset, &mut board, highland, &obstacles, warnings)?;
        if opt
            .i64("DeployCostPostDelta")
            .context("missing_deploy_cost_delta")?
            != 0
        {
            bail!("dynamic_deployment_cost")
        }
        ensure!(
            (1..=10000).contains(&cap_ceiling) && (1..=cap_ceiling).contains(&cap),
            "invalid_stage_limits:dp_cap:{cap}:{cap_ceiling}"
        );
        ensure!(dp >= 0, "invalid_stage_limits:initial_dp:{dp}");
        ensure!(
            interval.is_finite() && interval > 0.,
            "invalid_stage_limits:dp_interval:{interval}"
        );
        ensure!(
            limit > 0 || limit == 0 && scripted_only,
            "invalid_stage_limits:deployment:{limit}"
        );
        ensure!(hp > 0, "invalid_stage_limits:life:{hp}");
        ensure!(squad > 0, "invalid_stage_limits:squad:{squad}");
        for (op, values) in ops.iter_mut().zip(attributes) {
            values.apply_operator(op)?;
            op.talents.apply(op)?;
        }
        ops.retain(|op| {
            let in_map = preplaced.characters.contains(&op.member.id);
            (in_map || !scripted_only && !excluded.contains(&op.member.id))
                && op.hp > 0
                && op.attack > 0
                && (in_map || (0..=cap_ceiling).contains(&op.cost))
        });
        let time = opt.f32("MaxPlayTime").context("missing_stage_time_limit")?;
        let timeout = match time {
            -1. => u32::MAX,
            seconds if seconds > 0. => frames(seconds)?,
            _ => bail!("invalid_stage_limits:time:{time}"),
        };
        let rules = Self {
            steering: opt.bool("SteeringEnabled").unwrap_or_default(),
            dp: dp.min(cap),
            cap,
            cap_ceiling,
            pollution: preplaced.pollution,
            interval: ((interval * FPS as f32).round() as u32).clamp(1, crate::stage::MAX_TIME + 1),
            on_kill,
            environment: inputs.environment,
            no_manual_withdraw,
            limit: limit as usize,
            squad,
            hp,
            timeout,
            devices: preplaced.active,
            predefined_devices: preplaced.placements,
            roadblocks: preplaced.roadblocks,
            obstacles: preplaced.obstacles,
            obstacle_presets: preplaced.obstacle_presets,
            crate_card: preplaced.crate_card,
            hidden,
            replace,
            mods,
        };
        Ok((board, ops, rules))
    }

    pub fn adjust(
        &self,
        e: &mut Enemy,
        attack_speed: &mut f32,
        level_type: i64,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        let mut attributes = Attributes::default();
        for modifier in &self.mods {
            modifier.adjust_enemy(e, &mut attributes, level_type, warnings)?;
        }
        attributes.apply_enemy(e, attack_speed);
        Ok(())
    }
}

fn global_buffs(
    row: Record<'_>,
    inputs: &mut Inputs,
    warnings: &mut BTreeSet<String>,
) -> Result<i32> {
    let mut on_kill = 0;
    for g in row.records("GlobalBuffs") {
        match g.str("PrefabKey").unwrap_or("unknown") {
            "kill_to_add_cost" => {
                let value = g
                    .records("Blackboard")
                    .find(|b| b.str("Key") == Some("cost"))
                    .and_then(|b| b.f32("Value"))
                    .context("missing_kill_income")?;
                ensure!(
                    value.fract() == 0. && (0.0..=999.0).contains(&value),
                    "invalid_kill_income"
                );
                on_kill += value as i32
            }
            name => inputs.global(name, g, warnings)?,
        }
    }
    Ok(on_kill)
}

fn restrict(board: &mut Board, list: &str, warnings: &mut BTreeSet<String>) -> Result<()> {
    for item in list.trim().trim_end_matches('|').split('|') {
        let (r, c) = item
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(','))
            .context("invalid_forbidden_tile")?;
        // 部分原表在末坐标多写了一个右括号，仍须禁用该格。
        let c = if let Some(col) = c.strip_suffix(')') {
            warnings.insert("normalized_forbidden_tile_delimiter".into());
            col
        } else {
            c
        };
        let i = board
            .cell(
                r.trim().parse().context("invalid_forbidden_tile")?,
                c.trim().parse().context("invalid_forbidden_tile")?,
            )
            .context("off_map_restriction")?;
        board.tiles[i as usize].deploy = 0;
    }
    Ok(())
}

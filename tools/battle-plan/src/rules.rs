//! Resolve only published masks, blackboards and roster data. An unsupported
//! configuration must not silently turn a restricted stage into an ordinary one.
use crate::{
    map::Board,
    roster::{FPS, Operator},
    source::Entry,
    stage::{Enemy, frames},
};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Record, record::strings};
use std::collections::{BTreeMap, BTreeSet};

mod modifier;
use modifier::Modifier;

#[derive(Clone, Debug)]
pub struct Rules {
    pub dp: i32,
    pub cap: i32,
    pub interval: u32,
    pub on_kill: i32,
    pub limit: usize,
    pub squad: usize,
    pub hp: i32,
    pub timeout: u32,
    hidden: BTreeMap<String, bool>,
    pub replace: BTreeMap<String, String>,
    mods: Vec<Modifier>,
}

impl Rules {
    pub(crate) fn group_enabled(&self, group: Option<&str>) -> bool {
        group.is_none_or(|key| self.hidden.get(key).copied().unwrap_or_default())
    }

    pub(crate) fn load(
        entry: &Entry,
        row: Record<'_>,
        roster: &[Operator],
        warnings: &mut BTreeSet<String>,
    ) -> Result<(Board, Vec<Operator>, Self)> {
        let mut board = Board::load(row, warnings)?;
        let mut ops = roster.to_vec();
        let opt = row.table("Options").context("missing_options")?;
        ensure!(
            !entry.predefined
                && !opt.bool("IsTrainingLevel").unwrap_or_default()
                && !opt.bool("IsHardTrainingLevel").unwrap_or_default(),
            "fixed_or_tutorial_roster"
        );
        let mut interval = opt.f32("CostIncreaseTime").context("missing_dp_period")?;
        let mut dp = opt.i64("InitialCost").unwrap_or_default() as i32;
        let mut cap = opt.i64("MaxCost").context("missing_dp_cap")? as i32;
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
        let mut active = 0;
        for r in row.records("Runes") {
            if r.i64("DifficultyMask").unwrap_or_default() & entry.difficulty == 0 {
                continue;
            }
            active += 1;
            let m = Modifier::read(r)?;
            let key = m.key.as_str();
            match key {
                "global_forbid_location" => restrict(&mut board, m.text("location")?, warnings)?,
                "global_lifepoint" | "gbuff_lifepoint" => hp = m.integer("value")?,
                "global_placable_char_num_add" | "gbuff_placable_char_num" => {
                    limit += m.integer("value")?
                }
                "global_squad_num_limit" => squad = squad.min(m.integer("value")?.try_into()?),
                "cbuff_cost_recovery" | "global_cost_recovery_mul" => interval *= m.num("scale")?,
                "global_initial_cost_add" => dp += m.integer("value")?,
                "cbuff_initial_cost" => dp = m.integer("cost")?,
                "cbuff_max_cost" => {
                    cap = m.integer("max_cost")?;
                    warnings.insert("variable_dp_cap".into());
                }
                "cbuff_excluded" | "char_exclude" | "cbuff_char_cost" | "char_cost_mul"
                | "char_cost_add" | "char_attribute_add" | "char_attribute_mul"
                | "cbuff_attribute" | "char_blockcnt_add" => {
                    m.apply_operators(&mut ops, &mut excluded, warnings)?;
                }
                "enemy_attribute_add"
                | "ebuff_attribute"
                | "enemy_attribute_mul"
                | "ebuff_attack_radius"
                | "enemy_attackradius_mul" => mods.push(m),
                "level_hidden_group_enable" | "level_hidden_group_disable" => {
                    hidden.insert(m.text("key")?.to_owned(), key.ends_with("_enable"));
                }
                "level_enemy_replace" => {
                    replace.insert(m.text("key")?.to_owned(), m.text("value")?.to_owned());
                }
                "char_respawntime_mul" | "char_respawntime_add" | "cbuff_respawn_time" => {}
                "level_deck_cards_enable"
                | "level_input_card_delete"
                | "level_predefines_enable" => bail!("dynamic_cards_or_predefines"),
                _ => {
                    warnings.insert(format!("rune:{key}"));
                }
            }
        }
        if entry.difficulty > 1 && active == 0 {
            bail!("missing_difficulty_rules")
        }
        if row.records("OptionalRunes").next().is_some() {
            warnings.insert("optional_modifiers_unselected".into());
        }
        let on_kill = kill_income(row, warnings)?;
        apply_predefines(entry, row, &mut board, warnings)?;
        if opt.i64("DeployCostPostDelta").unwrap_or_default() != 0 {
            bail!("dynamic_deployment_cost")
        }
        ensure!(
            (1..=10000).contains(&cap)
                && dp >= 0
                && interval.is_finite()
                && interval > 0.
                && limit > 0
                && hp > 0
                && squad > 0,
            "invalid_stage_limits"
        );
        ops.retain(|op| {
            !excluded.contains(&op.member.id)
                && op.hp > 0
                && op.attack > 0
                && op.cost >= 0
                && op.cost <= cap
        });
        let time = opt.f32("MaxPlayTime").unwrap_or_default();
        let timeout = if time > 0. { frames(time)? } else { u32::MAX };
        let rules = Self {
            dp: dp.min(cap),
            cap,
            interval: ((interval * FPS as f32).round() as u32).clamp(1, crate::stage::MAX_TIME + 1),
            on_kill,
            limit: limit as usize,
            squad,
            hp,
            timeout,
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
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        for modifier in &self.mods {
            modifier.adjust_enemy(e, attack_speed, warnings)?;
        }
        Ok(())
    }
}

fn kill_income(row: Record<'_>, warnings: &mut BTreeSet<String>) -> Result<i32> {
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
            name => {
                warnings.insert(format!("global:{name}"));
            }
        }
    }
    Ok(on_kill)
}

fn apply_predefines(
    entry: &Entry,
    row: Record<'_>,
    board: &mut Board,
    warnings: &mut BTreeSet<String>,
) -> Result<()> {
    if let Some(p) = row.table(
        if entry.difficulty > 1 && row.table("HardPredefines").is_some() {
            "HardPredefines"
        } else {
            "Predefines"
        },
    ) {
        if p.records("CharacterInsts")
            .any(|p| !p.bool("Hidden").unwrap_or_default())
        {
            bail!("predeployed_operators")
        }
        for i in p
            .records("TokenInsts")
            .filter(|p| !p.bool("Hidden").unwrap_or_default())
        {
            let at = board.pos(i, "Position")?;
            board.tiles[at as usize].deploy = 0;
            warnings.insert("preplaced_devices_not_activated".into());
        }
        if p.records("TokenCards").next().is_some() || p.records("CharacterCards").next().is_some()
        {
            warnings.insert("predefined_cards_not_used".into());
        }
    }
    Ok(())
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

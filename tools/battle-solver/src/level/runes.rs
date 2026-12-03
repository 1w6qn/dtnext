use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use serde_json::Value;

use super::{array, excluded_ids, Cell, DeploymentOptions};
use crate::input::StageInfo;
use crate::roster::Operator;

const DIFFICULTIES: &[&str] = &["NORMAL", "FOUR_STAR", "EASY", "SIX_STAR"];
const PROFESSIONS: &[&str] = &[
    "WARRIOR", "SNIPER", "TANK", "MEDIC", "SUPPORT", "CASTER", "SPECIAL", "TOKEN", "TRAP",
    "PIONEER",
];

fn mask(value: &Value, names: &[&str]) -> Result<u64> {
    if let Some(bits) = value.as_u64() {
        return Ok(bits);
    }
    let mut bits = 0;
    for name in value
        .as_str()
        .context("符文掩码应为枚举名或整数")?
        .split([',', '|'])
        .map(str::trim)
    {
        bits |= match name {
            "NONE" => 0,
            "ALL" => (1 << names.len()) - 1,
            _ => {
                1 << names
                    .iter()
                    .position(|&s| s == name)
                    .with_context(|| format!("未知符文掩码 {name}"))?
            }
        };
    }
    Ok(bits)
}

pub(super) fn applies(rune: &Value, difficulty: u64) -> Result<bool> {
    Ok(mask(&rune["difficultyMask"], DIFFICULTIES)? & difficulty != 0)
}

pub(super) struct Restrictions {
    pub excluded: BTreeSet<String>,
    pub squad_limit: usize,
    pub cost_scales: BTreeMap<String, f64>,
    pub native_rules: BTreeSet<String>,
}

fn field<'a>(board: &'a [Value], key: &str) -> Option<&'a Value> {
    board.iter().find(|entry| entry["key"] == key)
}

fn amount(board: &[Value]) -> Result<i32> {
    let value = field(board, "value")
        .and_then(|e| e["value"].as_f64())
        .context("符文缺少 value")?;
    ensure!(
        value.fract() == 0.0 && value >= i32::MIN as f64 && value <= i32::MAX as f64,
        "符文 value 应为整数"
    );
    Ok(value as i32)
}

fn forbid_locations(board: &[Value], occupied: &mut BTreeSet<Cell>) -> Result<()> {
    let cells = field(board, "location")
        .and_then(|v| v["valueStr"].as_str())
        .context("禁部署符文缺少坐标")?;
    // Some official levels terminate the coordinate list with one separator.
    let cells = cells.trim();
    for item in cells.strip_suffix('|').unwrap_or(cells).split('|') {
        let (row, col) = item
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(','))
            .context("无效的禁部署坐标")?;
        occupied.insert(Cell {
            row: row.trim().parse()?,
            col: col.trim().parse()?,
        });
    }
    Ok(())
}

pub(super) fn restrictions(
    pkg: &Package,
    level: &Value,
    stage: &StageInfo,
    roster: &[Operator],
    deployment: &mut DeploymentOptions,
    occupied: &mut BTreeSet<Cell>,
) -> Result<Restrictions> {
    let mut rules = Restrictions {
        excluded: excluded_ids(level)?,
        squad_limit: stage.squad_limit,
        cost_scales: BTreeMap::new(),
        native_rules: BTreeSet::new(),
    };
    for rune in array(&level["runes"])? {
        if !applies(rune, stage.difficulty)? {
            continue;
        }
        let board = array(&rune["blackboard"])?;
        match rune["key"].as_str().context("缺少符文 key")? {
            "global_lifepoint" | "gbuff_lifepoint" => {
                deployment.life_points = amount(board)?;
                ensure!(deployment.life_points > 0, "关卡生命上限无效");
            }
            "global_placable_char_num_add" | "gbuff_placable_char_num" => {
                deployment.deploy_limit = deployment
                    .deploy_limit
                    .saturating_add_signed(amount(board)? as isize);
            }
            "global_squad_num_limit" => {
                rules.squad_limit = rules
                    .squad_limit
                    .min(amount(board)?.try_into().context("编队上限不能为负数")?);
            }
            "global_forbid_location" => forbid_locations(board, occupied)?,
            "cbuff_excluded" | "char_exclude" | "cbuff_char_cost" | "char_cost_mul" => {
                let professions = mask(&rune["professionMask"], PROFESSIONS)?;
                let positions = mask(&rune["buildableMask"], &["MELEE", "RANGED"])?;
                let chars = field(board, "char")
                    .map(|e| e["valueStr"].as_str().context("符文干员名单应为字符串"))
                    .transpose()?;
                let scale = match rune["key"].as_str() {
                    Some("char_cost_mul" | "cbuff_char_cost") => {
                        let n = field(board, "scale")
                            .and_then(|e| e["value"].as_f64())
                            .context("部署费用符文缺少 scale")?;
                        ensure!(n.is_finite() && n >= 0.0, "部署费用倍率无效");
                        Some(n)
                    }
                    _ => None,
                };
                for op in roster {
                    if chars.is_some_and(|ids| !ids.split('|').any(|id| id.trim() == op.char_id)) {
                        continue;
                    }
                    // 符文筛选干员形态的原始部署位；钩索师、推击手可额外部署在高台。
                    let data = match op.tmpl_id.as_deref().filter(|&form| form != op.char_id) {
                        Some(form) => pkg.record("char_patch_table", "PatchChars", form),
                        None => pkg.record("character_table", "Characters", &op.char_id),
                    }
                    .context("内容包缺少当前干员形态")?;
                    let profession = data.i64("Profession").context("缺少职业位掩码")? as u64;
                    let position = data.i64("Position").context("缺少干员部署位掩码")? as u64;
                    if profession & professions == 0 || position & positions == 0 {
                        continue;
                    }
                    if let Some(n) = scale {
                        *rules.cost_scales.entry(op.char_id.clone()).or_insert(1.0) *= n;
                    } else {
                        rules.excluded.insert(op.char_id.clone());
                    }
                }
            }
            key => {
                rules.native_rules.insert(key.to_owned());
            }
        }
    }
    Ok(rules)
}

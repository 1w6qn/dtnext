use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use serde_json::Value;

use super::{array, excluded_ids, schedule_tag, Cell, DeploymentOptions, EnemyPanel};
use crate::input::StageInfo;
use crate::operator_data::{character, CharacterForm};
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

pub(super) struct Restrictions<'a> {
    pub excluded: BTreeSet<String>,
    pub squad_limit: usize,
    pub operators: BTreeMap<String, OperatorAdjustments>,
    pub hidden_groups: BTreeMap<String, bool>,
    pub replacements: BTreeMap<String, String>,
    pub exit_life_penalties: BTreeSet<String>,
    pub native_rules: BTreeSet<String>,
    enemy_adjustments: Vec<EnemyAdjustment<'a>>,
}

#[derive(Clone, Copy, Debug)]
struct Attribute {
    add: f64,
    mul: f64,
    additive_mul: f64,
}

impl Default for Attribute {
    fn default() -> Self {
        Self {
            add: 0.0,
            mul: 1.0,
            additive_mul: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
enum Change {
    Add,
    Mul,
    AdditiveMul,
}

impl Attribute {
    fn change(&mut self, change: Change, amount: f64) {
        match change {
            Change::Add => self.add += amount,
            Change::Mul => self.mul *= amount,
            Change::AdditiveMul => self.additive_mul += amount,
        }
    }

    fn apply(self, base: f64) -> f64 {
        (base + self.add) * self.mul * (1.0 + self.additive_mul)
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct OperatorAdjustments {
    cost: Attribute,
    atk: Attribute,
    hp: Attribute,
    def: Attribute,
    speed: Attribute,
    redeploy: Attribute,
}

impl OperatorAdjustments {
    pub fn apply(&self, op: &mut Operator) {
        op.cost = self.cost.apply(f64::from(op.cost)).floor().max(0.0) as i32;
        op.atk = self.atk.apply(op.atk).max(0.0);
        op.hp = self.hp.apply(op.hp).max(1.0);
        op.def = self.def.apply(op.def).max(0.0);
        let speed = self.speed.apply(op.attack_speed);
        op.attack_interval *= op.attack_speed.clamp(10.0, 600.0) / speed.clamp(10.0, 600.0);
        op.attack_speed = speed;
        op.redeploy = self.redeploy.apply(op.redeploy).max(0.0);
    }
}

struct EnemyAdjustment<'a> {
    change: Change,
    selector: &'a Value,
    board: &'a [Value],
    attack_radius_only: bool,
}

impl Restrictions<'_> {
    pub fn adjust_enemy(
        &self,
        id: &str,
        fields: &Value,
        panel: &mut EnemyPanel,
        speed_scale: f32,
    ) -> Result<()> {
        let mut atk = Attribute::default();
        let mut hp = Attribute::default();
        let mut def = Attribute::default();
        let mut res = Attribute::default();
        let mut speed = Attribute::default();
        let mut radius = Attribute::default();
        for rule in &self.enemy_adjustments {
            let level_type = if fields["levelType"].is_null() {
                "NORMAL"
            } else {
                schedule_tag(&fields["levelType"], &["NORMAL", "ELITE", "BOSS", "E_NUM"])?
            };
            if !matches_board(rule.board, "enemy", Some(id), fields["prefabKey"].as_str())?
                || !matches_board(rule.board, "enemy_level_type", Some(level_type), None)?
                || !matches_selector(
                    rule.selector,
                    "enemyIdFilter",
                    "enemyIdExcludeFilter",
                    id,
                    fields["prefabKey"].as_str(),
                )?
                || !matches_selector(
                    rule.selector,
                    "enemyLevelTypeFilter",
                    "enemyLevelTypeExcludeFilter",
                    level_type,
                    None,
                )?
            {
                continue;
            }
            if rule.attack_radius_only {
                radius.change(rule.change, scale(rule.board)?);
                continue;
            }
            for entry in rule.board {
                let attribute = match entry["key"].as_str() {
                    Some("atk") => &mut atk,
                    Some("max_hp") => &mut hp,
                    Some("def") => &mut def,
                    Some("magic_resistance") => &mut res,
                    Some("move_speed") => &mut speed,
                    _ => continue,
                };
                attribute.change(rule.change, attribute_amount(entry)?);
            }
        }
        panel.atk = atk.apply(f64::from(panel.atk)).max(0.0) as f32;
        panel.hp = hp.apply(f64::from(panel.hp)).max(1.0) as f32;
        panel.def = def.apply(f64::from(panel.def)) as f32;
        panel.res = res.apply(f64::from(panel.res)) as f32;
        panel.attack_radius = radius.apply(f64::from(panel.attack_radius)).max(0.0) as f32;
        panel.speed = (speed.apply(f64::from(panel.speed / speed_scale)) * f64::from(speed_scale))
            .max(0.0) as f32;
        Ok(())
    }
}

fn field<'a>(board: &'a [Value], key: &str) -> Option<&'a Value> {
    board.iter().find(|entry| entry["key"] == key)
}

fn text<'a>(board: &'a [Value], key: &str) -> Result<&'a str> {
    field(board, key)
        .and_then(|e| e["valueStr"].as_str())
        .filter(|s| !s.is_empty())
        .with_context(|| format!("符文缺少 {key} 字符串"))
}

fn scale(board: &[Value]) -> Result<f64> {
    let n = field(board, "scale").or_else(|| field(board, "range_scale"))
        .and_then(|e| e["value"].as_f64())
        .context("符文缺少 scale")?;
    ensure!(n.is_finite() && n >= 0.0, "符文倍率无效");
    Ok(n)
}

fn attribute_amount(entry: &Value) -> Result<f64> {
    entry["value"]
        .as_f64()
        .with_context(|| format!("属性符文缺少 {} 数值", entry["key"]))
}

fn matches_board(
    board: &[Value],
    key: &str,
    id: Option<&str>,
    alias: Option<&str>,
) -> Result<bool> {
    if field(board, key).is_none() {
        return Ok(true);
    }
    Ok(text(board, key)?
        .split('|')
        .map(str::trim)
        .any(|item| Some(item) == id || Some(item) == alias))
}

fn matches_selector(
    selector: &Value,
    include: &str,
    exclude: &str,
    id: &str,
    alias: Option<&str>,
) -> Result<bool> {
    let only = array(&selector[include])?;
    let omit = array(&selector[exclude])?;
    let matches_id = |value: &Value| {
        let key = value.as_str();
        key.is_some_and(|key| key == id || Some(key) == alias)
    };
    Ok((only.is_empty() || only.iter().any(matches_id)) && !omit.iter().any(matches_id))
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

pub(super) fn crate_rules(
    level: &Value,
    difficulty: u64,
    id: &str,
    data: dtnext_data::Record<'_>,
    base: f64,
    occupied: &mut BTreeSet<Cell>,
) -> Result<Option<i32>> {
    let profession = data.i64("Profession").context("障碍物缺少职业掩码")? as u64;
    // PC 2.8.01 的 trap_001_crate 省略 Position。只生成地面放置，按地面掩码筛选。
    let position = data.i64("Position").unwrap_or(1) as u64;
    let mut cost = Attribute::default();
    for rune in array(&level["runes"])? {
        if !applies(rune, difficulty)? {
            continue;
        }
        let rule = rune["key"].as_str();
        match rule {
            Some("cbuff_token_initial_cnt") => return Ok(None),
            Some("global_forbid_location") => {
                forbid_locations(array(&rune["blackboard"])?, occupied)?;
                continue;
            }
            Some("cbuff_char_cost" | "char_cost_mul" | "cbuff_excluded" | "char_exclude") => {}
            _ => continue,
        }
        if profession & mask(&rune["professionMask"], PROFESSIONS)? == 0
            || position & mask(&rune["buildableMask"], &["MELEE", "RANGED"])? == 0
        {
            continue;
        }
        let board = array(&rune["blackboard"])?;
        if matches_board(board, "char", Some(id), None)?
            && matches_selector(rune, "charIdFilter", "charIdExcludeFilter", id, None)?
        {
            if matches!(rule, Some("cbuff_excluded" | "char_exclude")) {
                return Ok(None);
            }
            cost.change(Change::Mul, scale(board)?);
        }
    }
    Ok(Some(cost.apply(base).floor().max(0.0) as i32))
}

fn forbid_locations(board: &[Value], occupied: &mut BTreeSet<Cell>) -> Result<()> {
    let cells = text(board, "location")?;
    // 发布数据可能在末尾多一个分隔符，ACT12SIDE EX07 的最后一个坐标还多一个右括号。
    let cells = cells.trim();
    let cells = cells.strip_suffix('|').unwrap_or(cells);
    let cells = if cells.ends_with("))") { &cells[..cells.len() - 1] } else { cells };
    for item in cells.split('|') {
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

enum OperatorRule {
    Exclude,
    Cost(Change, f64),
    Redeploy(Change, f64),
    Attributes(Change),
}

fn global_defense_multiplier(rune: &Value, board: &[Value]) -> Result<bool> {
    Ok(mask(&rune["professionMask"], PROFESSIONS)? == (1 << PROFESSIONS.len()) - 1
        && mask(&rune["buildableMask"], &["MELEE", "RANGED"])? == 3
        && array(&rune["charIdFilter"])?.is_empty()
        && array(&rune["charIdExcludeFilter"])?.is_empty()
        && matches!(board, [entry] if entry["key"] == "def"
            && entry["value"].as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)))
}

fn apply_operator_rule(
    pkg: &Package,
    roster: &[Operator],
    rules: &mut Restrictions<'_>,
    selector: &Value,
    board: &[Value],
    rule: OperatorRule,
    packed: bool,
) -> Result<()> {
    let professions = mask(&selector["professionMask"], PROFESSIONS)?;
    let positions = mask(&selector["buildableMask"], &["MELEE", "RANGED"])?;
    for op in roster {
        let form = op.tmpl_id.as_deref().unwrap_or(&op.char_id);
        if !matches_board(board, "char", Some(&op.char_id), Some(form))?
            || !matches_selector(
                selector,
                "charIdFilter",
                "charIdExcludeFilter",
                &op.char_id,
                Some(form),
            )?
        {
            continue;
        }
        // 部署位按当前形态在内容表里的值筛选。钩索师和推击手的额外高台部署权不改这个值。
        let data = character(pkg, op, CharacterForm::Current).context("内容包缺少当前干员形态")?;
        let profession = data.i64("Profession").context("缺少职业位掩码")? as u64;
        let position = data.i64("Position").context("缺少干员部署位掩码")? as u64;
        if (profession & professions == 0 && !(packed && professions == 0))
            || (position & positions == 0 && !(packed && positions == 0))
        {
            continue;
        }
        match rule {
            OperatorRule::Exclude => {
                rules.excluded.insert(op.char_id.clone());
            }
            OperatorRule::Cost(change, amount) => {
                rules
                    .operators
                    .entry(op.char_id.clone())
                    .or_default()
                    .cost
                    .change(change, amount);
            }
            OperatorRule::Redeploy(change, amount) => {
                rules
                    .operators
                    .entry(op.char_id.clone())
                    .or_default()
                    .redeploy
                    .change(change, amount);
            }
            OperatorRule::Attributes(change) => {
                let stats = rules.operators.entry(op.char_id.clone()).or_default();
                for entry in board {
                    let attribute = match entry["key"].as_str() {
                        Some("atk") => &mut stats.atk,
                        Some("max_hp") => &mut stats.hp,
                        Some("def") => &mut stats.def,
                        Some("attack_speed") => &mut stats.speed,
                        _ => continue,
                    };
                    attribute.change(change, attribute_amount(entry)?);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn restrictions<'a>(
    pkg: &Package,
    level: &'a Value,
    stage: &StageInfo,
    roster: &[Operator],
    deployment: &mut DeploymentOptions,
    occupied: &mut BTreeSet<Cell>,
    packed_runes: &'a [Value],
) -> Result<Restrictions<'a>> {
    let mut rules = Restrictions {
        excluded: excluded_ids(level)?,
        squad_limit: stage.squad_limit,
        operators: BTreeMap::new(),
        hidden_groups: BTreeMap::new(),
        replacements: BTreeMap::new(),
        exit_life_penalties: BTreeSet::new(),
        native_rules: BTreeSet::new(),
        enemy_adjustments: Vec::new(),
    };
    let mut active = Vec::new();
    for rune in array(&level["runes"])? {
        if applies(rune, stage.difficulty)? {
            active.push((rune, rune, false));
        }
    }
    for group in packed_runes {
        for rune in array(&group["runes"])? {
            active.push((rune, &rune["selector"], true));
        }
    }
    for (rune, selector, packed) in active {
        let board = array(&rune["blackboard"])?;
        let key = rune["key"].as_str().context("缺少符文 key")?;
        let adjustment = |change, attack_radius_only| EnemyAdjustment {
            change,
            selector,
            board,
            attack_radius_only,
        };
        match key {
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
            "global_cost_recovery_mul" | "cbuff_cost_recovery" => {
                let interval = scale(board)?;
                deployment.dp_interval *= interval as f32;
                ensure!(deployment.dp_interval.is_finite(), "费用回复间隔超出范围");
            }
            "cbuff_excluded" | "char_exclude" => {
                apply_operator_rule(
                    pkg,
                    roster,
                    &mut rules,
                    selector,
                    board,
                    OperatorRule::Exclude,
                    packed,
                )?;
            }
            "cbuff_char_cost" | "char_cost_mul" => {
                let rule = OperatorRule::Cost(Change::Mul, scale(board)?);
                apply_operator_rule(pkg, roster, &mut rules, selector, board, rule, packed)?;
            }
            "char_cost_add" if packed => {
                let rule = OperatorRule::Cost(Change::Add, f64::from(amount(board)?));
                apply_operator_rule(pkg, roster, &mut rules, selector, board, rule, packed)?;
            }
            "char_respawntime_add" | "char_respawntime_mul" if packed => {
                let (change, amount) = if key == "char_respawntime_add" {
                    (Change::Add, f64::from(amount(board)?))
                } else {
                    (Change::Mul, scale(board)?)
                };
                apply_operator_rule(
                    pkg,
                    roster,
                    &mut rules,
                    selector,
                    board,
                    OperatorRule::Redeploy(change, amount),
                    packed,
                )?;
            }
            "char_attribute_add" | "char_attribute_mul" | "char_attribute_additive_mul"
                if packed
                    || (key == "char_attribute_mul"
                        && global_defense_multiplier(rune, board)?) =>
            {
                let change = match key {
                    "char_attribute_add" => Change::Add,
                    "char_attribute_mul" => Change::Mul,
                    _ => Change::AdditiveMul,
                };
                apply_operator_rule(
                    pkg,
                    roster,
                    &mut rules,
                    selector,
                    board,
                    OperatorRule::Attributes(change),
                    packed,
                )?;
            }
            "enemy_attribute_add" if packed => {
                rules.enemy_adjustments.push(adjustment(Change::Add, false));
            }
            "enemy_attribute_mul" | "ebuff_attribute" => {
                rules.enemy_adjustments.push(adjustment(Change::Mul, false));
            }
            "enemy_attribute_additive_mul" if packed => {
                rules
                    .enemy_adjustments
                    .push(adjustment(Change::AdditiveMul, false));
            }
            "enemy_attackradius_mul" | "ebuff_attack_radius" => {
                rules.enemy_adjustments.push(adjustment(Change::Mul, true));
            }
            "level_hidden_group_enable" if !packed_runes.is_empty() => {
                rules
                    .hidden_groups
                    .insert(text(board, "key")?.to_owned(), true);
            }
            "level_hidden_group_disable" if !packed_runes.is_empty() => {
                rules
                    .hidden_groups
                    .insert(text(board, "key")?.to_owned(), false);
            }
            "level_enemy_replace" if packed => {
                rules.replacements.insert(
                    text(board, "key")?.to_owned(),
                    text(board, "value")?.to_owned(),
                );
            }
            "env_gbuff_new_with_verify"
                if packed
                    && field(board, "key")
                        .is_some_and(|b| b["valueStr"] == "extra_life_point_on_exit") =>
            {
                if amount(board)? > 0 {
                    rules
                        .exit_life_penalties
                        .extend(text(board, "enemy")?.split('|').map(str::to_owned));
                    rules.native_rules.insert(key.to_owned());
                }
            }
            key => {
                rules.native_rules.insert(key.to_owned());
            }
        }
    }
    Ok(rules)
}

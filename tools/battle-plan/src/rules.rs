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
    pub hidden: BTreeMap<String, bool>,
    pub replace: BTreeMap<String, String>,
    mods: Vec<Modifier>,
}

#[derive(Clone, Debug)]
struct Modifier {
    key: String,
    profession: u32,
    tile: u8,
    values: BTreeMap<String, f32>,
    targets: BTreeMap<String, String>,
}

impl Modifier {
    fn read(row: Record<'_>) -> Result<Self> {
        let key = row.str("Key").context("missing_rune_key")?.to_owned();
        let mut values = BTreeMap::new();
        let mut targets = BTreeMap::<String, String>::new();
        for b in row.records("Blackboard") {
            let k = b
                .str("Key")
                .context("missing_modifier")?
                .to_ascii_lowercase();
            if let Some(v) = b.str("ValueStr").filter(|s| !s.is_empty()) {
                // A rune may carry one pipe-separated list or several entries
                // with the same key. Apply the union, not only the last cell.
                if key == "global_forbid_location" && k == "location" {
                    let dest = targets.entry(k).or_default();
                    if !dest.is_empty() && !dest.ends_with('|') {
                        dest.push('|')
                    }
                    dest.push_str(v);
                } else {
                    targets.insert(k, v.to_owned());
                }
            } else {
                let value = b.f32("Value").unwrap_or_default();
                ensure!(value.is_finite(), "invalid_modifier");
                values.insert(k, value);
            }
        }
        Ok(Self {
            key,
            profession: row.i64("ProfessionMask").unwrap_or_default().try_into()?,
            tile: row.i64("BuildableMask").unwrap_or_default().try_into()?,
            values,
            targets,
        })
    }
    fn num(&self, k: &str) -> Result<f32> {
        self.values
            .get(k)
            .copied()
            .with_context(|| format!("missing_modifier:{}:{k}", self.key))
    }
    fn integer(&self, k: &str) -> Result<i32> {
        let x = self.num(k)?;
        ensure!(
            x.fract() == 0. && x.abs() < 1000000.,
            "non_integer_modifier"
        );
        Ok(x as i32)
    }
    fn text(&self, key: &str) -> Result<&str> {
        self.targets
            .get(key)
            .map(String::as_str)
            .context("missing_modifier_target")
    }
    fn matches(&self, id: &str, prefix: &str) -> bool {
        let t = self
            .targets
            .get(prefix)
            .or_else(|| self.targets.get(&format!("{prefix}_id")));
        t.is_none_or(|s| s.split('|').any(|k| k.trim() == id))
    }
    fn edit(&self, field: &str, x: f32, add: bool) -> f32 {
        let Some(v) = self.values.get(field) else {
            return x;
        };
        if add { x + v } else { x * v }
    }
}

fn restrict(board: &mut Board, list: &str, warnings: &mut BTreeSet<String>) -> Result<()> {
    for item in list.trim().trim_end_matches('|').split('|') {
        let (r, c) = item
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once(','))
            .context("invalid_forbidden_tile")?;
        // Some published lists close the final pair twice. Keep the
        // conservative restriction; reject any other malformed syntax.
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

impl Rules {
    pub fn load(
        entry: &Entry,
        row: Record<'_>,
        board: &mut Board,
        ops: &mut Vec<Operator>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Self> {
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
        let mut on_kill = 0;
        let mut hidden = BTreeMap::new();
        let mut replace = BTreeMap::new();
        let mut mods = Vec::new();
        let mut excluded = strings(row.string_list("ExcludeCharIdList"))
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
                "global_forbid_location" => restrict(board, m.text("location")?, warnings)?,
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
                    for op in ops.iter_mut().filter(|op| {
                        op.profession & m.profession != 0
                            && op.tile & m.tile != 0
                            && m.matches(&op.member.id, "char")
                    }) {
                        match key {
                            "cbuff_excluded" | "char_exclude" => {
                                excluded.insert(op.member.id.clone());
                            }
                            "char_cost_mul" | "cbuff_char_cost" => {
                                op.cost = (op.cost as f32 * m.num("scale")?).ceil() as i32
                            }
                            "char_cost_add" => op.cost += m.integer("value")?,
                            "char_blockcnt_add" => {
                                op.block =
                                    (i32::from(op.block) + m.integer("value")?).clamp(0, 16) as u8
                            }
                            _ => {
                                let add = key == "char_attribute_add";
                                op.hp = m.edit("max_hp", op.hp as f32, add).round() as i32;
                                op.attack = m.edit("atk", op.attack as f32, add).round() as i32;
                                op.defense = m.edit("def", op.defense as f32, add).round() as i32;
                                op.res =
                                    m.edit("magic_resistance", op.res as f32, add).round() as i32;
                                op.block =
                                    m.edit("block_cnt", op.block as f32, add)
                                        .round()
                                        .clamp(0., 16.) as u8;
                                op.attack_speed = m.edit("attack_speed", op.attack_speed, add);
                                ensure!(op.attack_speed.is_finite(), "invalid_attack_speed");
                                op.interval = crate::roster::period(
                                    op.base_attack_time,
                                    op.attack_speed.max(20.),
                                )?;
                                if m.values.keys().any(|k| {
                                    !matches!(
                                        k.as_str(),
                                        "max_hp"
                                            | "atk"
                                            | "def"
                                            | "magic_resistance"
                                            | "block_cnt"
                                            | "attack_speed"
                                    )
                                }) {
                                    warnings.insert("unmodeled_operator_modifier".into());
                                }
                            }
                        }
                    }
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
            if p.records("TokenCards").next().is_some()
                || p.records("CharacterCards").next().is_some()
            {
                warnings.insert("predefined_cards_not_used".into());
            }
        }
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
        Ok(Self {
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
        })
    }
    pub fn adjust(
        &self,
        e: &mut Enemy,
        attack_speed: &mut f32,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        for m in self.mods.iter().filter(|m| m.matches(&e.id, "enemy")) {
            match m.key.as_str() {
                "enemy_attackradius_mul" => e.radius *= m.num("scale")?,
                "ebuff_attack_radius" => e.radius *= m.num("range_scale")?,
                _ => {
                    let add = m.key.ends_with("_add");
                    e.hp = m.edit("max_hp", e.hp as f32, add).round() as i32;
                    e.attack = m.edit("atk", e.attack as f32, add).round() as i32;
                    e.defense = m.edit("def", e.defense as f32, add).round() as i32;
                    e.res = m.edit("magic_resistance", e.res as f32, add).round() as i32;
                    e.speed = m.edit("move_speed", e.speed, add);
                    *attack_speed = m.edit("attack_speed", *attack_speed, add);
                    if m.values.keys().any(|k| {
                        !matches!(
                            k.as_str(),
                            "max_hp"
                                | "atk"
                                | "def"
                                | "magic_resistance"
                                | "move_speed"
                                | "attack_speed"
                        )
                    }) {
                        warnings.insert("unmodeled_enemy_modifier".into());
                    }
                }
            }
        }
        Ok(())
    }
}

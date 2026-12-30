use super::{BTreeMap, BTreeSet, Enemy, FPS, Inputs, Operator, Record, frames};
use crate::{context::Rune, roster::Skill};
use anyhow::{Context, Result, ensure};

pub(super) enum Action {
    Operators,
    Enemies,
    NoManualWithdraw,
    Forbid,
    SetLife,
    AddLife,
    AddLimit,
    Squad,
    Recovery,
    AddDp,
    SetDp,
    Cap,
    Group(bool),
    Replace,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Modifier {
    pub(super) key: String,
    pub(super) origin: Option<String>,
    named_buff: bool,
    pub(super) profession: u32,
    pub(super) tile: u8,
    pub(super) values: BTreeMap<String, f32>,
    pub(super) targets: BTreeMap<String, String>,
    pub(super) duplicate: Option<String>,
}

#[derive(Clone, Debug)]
struct Change {
    stage_add: f32,
    stage_scale: f32,
    extra_add: f32,
    extra_ratio: f32,
    scale: f32,
    final_add: f32,
}

impl Default for Change {
    fn default() -> Self {
        Self {
            stage_add: 0.,
            stage_scale: 1.,
            extra_add: 0.,
            extra_ratio: 0.,
            scale: 1.,
            final_add: 0.,
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Attributes(BTreeMap<String, Change>);

impl Attributes {
    fn add(&mut self, m: &Modifier, name: &str, value: f32) {
        let change = self.0.entry(name.into()).or_default();
        let additive = m.key.ends_with("_add");
        match (m.named_buff, m.origin.is_some(), additive) {
            (true, _, true) => change.final_add += value,
            (true, _, false) => change.scale *= value,
            (_, false, true) => change.stage_add += value,
            (_, false, false) => change.stage_scale *= value,
            (_, true, true) => change.extra_add += value,
            (_, true, false)
                if matches!(m.key.as_str(), "char_attribute_mul" | "enemy_attribute_mul") =>
            {
                change.extra_ratio += value
            }
            (_, true, false) => change.scale *= value,
        }
    }

    fn collect(&mut self, m: &Modifier) {
        for (name, &value) in &m.values {
            self.add(m, name, value);
        }
    }

    pub(super) fn edit(&self, field: &str, base: f32) -> f32 {
        let Some(c) = self.0.get(field) else {
            return base;
        };
        // 关卡先加后乘。集成战略等模式再叠固定值、合并百分比、乘独立倍率，最后处理面板加值。
        let stage = (base + c.stage_add) * c.stage_scale;
        (stage + c.extra_add) * (1. + c.extra_ratio) * c.scale + c.final_add
    }

    fn edit_stats(&self, hp: &mut i32, attack: &mut i32, defense: &mut i32, res: &mut i32) {
        *hp = self.edit("max_hp", *hp as f32).round() as i32;
        *attack = self.edit("atk", *attack as f32).round() as i32;
        *defense = self.edit("def", *defense as f32).round() as i32;
        *res = self.edit("magic_resistance", *res as f32).round() as i32;
    }

    pub(super) fn apply_operator(&self, op: &mut Operator) -> Result<()> {
        self.edit_stats(&mut op.hp, &mut op.attack, &mut op.defense, &mut op.res);
        op.cost = self.edit("cost", op.cost as f32).ceil().max(0.) as i32;
        op.block = self
            .edit("block_cnt", op.block as f32)
            .round()
            .clamp(0., 16.) as u8;
        if matches!(op.kind.as_str(), "centurion" | "crusher" | "pusher") {
            op.hits = op.block.max(1);
        }
        op.attack_speed = self.edit("attack_speed", op.attack_speed);
        ensure!(op.attack_speed.is_finite(), "invalid_attack_speed");
        if let Some(current) = op.respawn_frames
            && self.0.contains_key("respawn_time")
        {
            let seconds = self.edit("respawn_time", current as f32 / FPS as f32);
            op.respawn_frames = Some(frames(seconds.max(0.))?);
        }
        Ok(())
    }

    pub(super) fn apply_enemy(&self, e: &mut Enemy, attack_speed: &mut f32) {
        self.edit_stats(&mut e.hp, &mut e.attack, &mut e.defense, &mut e.res);
        e.speed = self.edit("move_speed", e.speed);
        *attack_speed = self.edit("attack_speed", *attack_speed);
    }
}

fn parts(s: &str) -> impl Iterator<Item = &str> {
    s.split(['|', ',']).map(str::trim)
}

fn profession_mask(s: &str) -> Option<u32> {
    parts(s).try_fold(0, |mask, name| {
        let bit = match name.to_ascii_lowercase().as_str() {
            "warrior" => 1,
            "sniper" => 2,
            "tank" => 4,
            "medic" => 8,
            "support" => 16,
            "caster" => 32,
            "special" => 64,
            "pioneer" => 512,
            _ => return None,
        };
        Some(mask | bit)
    })
}

impl Modifier {
    fn is_environment(&self) -> bool {
        matches!(self.key.as_str(), "env_system_new" | "env_gbuff_new")
    }

    pub(super) fn read(row: Record<'_>) -> Result<Self> {
        Self {
            key: row
                .nonempty_str("Key")
                .context("missing_rune_key")?
                .to_owned(),
            profession: row.i64("ProfessionMask").unwrap_or_default().try_into()?,
            tile: row.i64("BuildableMask").unwrap_or_default().try_into()?,
            ..Self::default()
        }
        .with_blackboard(row)
    }

    pub(super) fn global(key: &str, row: Record<'_>) -> Result<Self> {
        Self {
            key: key.to_owned(),
            ..Self::default()
        }
        .with_blackboard(row)
    }

    fn with_blackboard(mut self, row: Record<'_>) -> Result<Self> {
        for b in row.records("Blackboard") {
            self.insert(
                b.str("Key").context("missing_modifier")?,
                b.f32("Value"),
                b.str("ValueStr"),
            )?;
        }
        Ok(self)
    }

    pub(super) fn from_context(rune: &Rune, origin: String) -> Result<Self> {
        ensure!(!rune.key.trim().is_empty(), "missing_rune_key:{origin}");
        let mut modifier = Self {
            key: rune.key.clone(),
            origin: Some(origin),
            profession: u32::MAX,
            tile: 3,
            ..Self::default()
        };
        for p in &rune.blackboard {
            modifier.insert(
                &p.key,
                p.value.as_ref().and_then(|n| n.as_f64()).map(|v| v as f32),
                p.value_str.as_deref(),
            )?;
        }
        Ok(modifier)
    }

    fn insert(&mut self, name: &str, number: Option<f32>, text: Option<&str>) -> Result<()> {
        ensure!(!name.trim().is_empty(), "missing_modifier");
        let lower = name.to_ascii_lowercase();
        let key = match lower.as_str() {
            "selector.char" | "char_id" => "char",
            "selector.enemy" | "enemy_id" => "enemy",
            "selector.enemy_exclude" => "enemy_exclude",
            "selector.profession" => "profession",
            "selector.enemy_level_type" | "selector.level_type" => "enemy_level_type",
            k => k,
        };
        let location = self.key == "global_forbid_location" && key == "location";
        if !location && (self.values.contains_key(key) || self.targets.contains_key(key)) {
            ensure!(
                self.origin.is_none() || self.is_environment(),
                "duplicate_modifier:{}:{key}",
                self.key
            );
            self.duplicate = Some(key.to_owned());
        }
        if let Some(text) = text.filter(|s| !s.is_empty()) {
            if location {
                let dest = self.targets.entry(key.into()).or_default();
                if !dest.is_empty() && !dest.ends_with('|') {
                    dest.push('|');
                }
                dest.push_str(text);
            } else {
                self.targets.insert(key.into(), text.to_owned());
            }
        } else {
            let value = number.with_context(|| format!("missing_modifier:{}:{key}", self.key))?;
            ensure!(value.is_finite(), "invalid_modifier");
            self.values.insert(key.into(), value);
        }
        Ok(())
    }

    fn warn(&self, warnings: &mut BTreeSet<String>, reason: &str) {
        let msg = format!("{reason}:{}", self.key);
        warnings.insert(match &self.origin {
            Some(origin) => format!("condition:{origin}:{msg}"),
            None => msg,
        });
    }

    pub(super) fn apply_reed(
        &self,
        board: &mut crate::map::Board,
        warnings: &mut BTreeSet<String>,
    ) -> bool {
        use crate::map::terrain::Reed;

        let add = match self.key.as_str() {
            "map_tile_blackb_assign" => false,
            "map_tile_blackb_add" => true,
            _ => return false,
        };
        let mut cells = BTreeSet::new();
        if let Some(tiles) = self.targets.get("tile") {
            let names: BTreeSet<_> = tiles.split('|').collect();
            if !names.iter().all(|key| Reed::key(key).is_some()) {
                return false;
            }
            for (index, tile) in board.tiles.iter().enumerate() {
                if tile.terrain.reed.is_some_and(|r| names.contains(r.tile)) {
                    cells.insert(index);
                }
            }
        } else if let Some(list) = self.targets.get("location") {
            for item in list.split('|') {
                let Some(cell) = item
                    .trim()
                    .strip_prefix('(')
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.split_once(','))
                    .and_then(|(r, c)| board.cell(r.trim().parse().ok()?, c.trim().parse().ok()?))
                else {
                    return false;
                };
                let index = usize::from(cell);
                if board.tiles[index].terrain.reed.is_none() || !cells.insert(index) {
                    return false;
                }
            }
        }
        if cells.is_empty() {
            return false;
        }
        let valid = self.origin.is_none()
            && self.profession == 1023
            && self.tile == 3
            && self.duplicate.is_none()
            && self.targets.len() == 1
            && !self.values.is_empty();
        // 多格覆盖只能整体生效。无法确定开局模式时也不能回退为未点燃。
        let updated = cells
            .iter()
            .map(|&i| {
                let mut reed = board.tiles[i].terrain.reed?;
                (valid
                    && self
                        .values
                        .iter()
                        .all(|(key, &value)| reed.apply(key, value, add)))
                .then_some((i, reed))
            })
            .collect::<Option<Vec<_>>>();
        let Some(updated) = updated else {
            if self.values.contains_key("mode") || self.targets.contains_key("mode") {
                for i in cells {
                    if let Some(reed) = &mut board.tiles[i].terrain.reed {
                        reed.invalidate_mode();
                    }
                }
                self.warn(warnings, "unresolved_reed_initial_mode");
            }
            return false;
        };
        for (index, reed) in updated {
            board.tiles[index].terrain.reed = Some(reed);
        }
        true
    }

    pub(super) fn prepare(
        &mut self,
        inputs: &mut Inputs,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Option<Action>> {
        if self.is_environment() {
            if self.origin.is_none()
                && self.key == "env_gbuff_new"
                && self.profession == 1023
                && self.tile == 3
                && self.duplicate.is_none()
                && self.values.is_empty()
                && self.targets.len() == 1
                && self
                    .targets
                    .get("key")
                    .is_some_and(|s| s == "character_not_withdrawable")
            {
                return Ok(Some(Action::NoManualWithdraw));
            }
            inputs.rune(self, warnings);
            return Ok(None);
        }
        if self.key == "global_buff_normal" {
            let effect = self.targets.remove("key").context("missing_buff_key")?;
            let (field, operation) = match effect.as_str() {
                "enemy_atk_down" => ("atk", "enemy_attribute_mul"),
                "enemy_max_hp_down" => ("max_hp", "enemy_attribute_mul"),
                "enemy_def_down" => ("def", "enemy_attribute_mul"),
                "enemy_move_speed_down" => ("move_speed", "enemy_attribute_mul"),
                "enemy_attack_speed_down" => ("attack_speed", "enemy_attribute_add"),
                _ => {
                    self.warn(warnings, &format!("unsupported_buff:{effect}"));
                    return Ok(None);
                }
            };
            if self.values.len() != 1 || !self.values.contains_key(field) {
                self.warn(warnings, &format!("unsupported_buff_parameters:{effect}"));
                return Ok(None);
            }
            self.key = operation.into();
            self.named_buff = true;
        } else if self.key == "global_buff_stack" {
            let effect = self.targets.remove("key").context("missing_buff_key")?;
            if effect != "modify_sp[born]" {
                self.warn(warnings, &format!("unsupported_buff:{effect}"));
                return Ok(None);
            }
        }
        let (action, numbers): (Action, &[&str]) = match self.key.as_str() {
            "char_attribute_add" | "char_attribute_mul" | "cbuff_attribute" => (
                Action::Operators,
                &[
                    "max_hp",
                    "atk",
                    "def",
                    "magic_resistance",
                    "attack_speed",
                    "block_cnt",
                    "cost",
                    "respawn_time",
                ],
            ),
            "enemy_attribute_add" | "enemy_attribute_mul" | "ebuff_attribute" => (
                Action::Enemies,
                &[
                    "max_hp",
                    "atk",
                    "def",
                    "magic_resistance",
                    "attack_speed",
                    "move_speed",
                ],
            ),
            "char_exclude" | "cbuff_excluded" => (Action::Operators, &[]),
            "char_respawntime_add" | "char_cost_add" | "char_blockcnt_add" => {
                (Action::Operators, &["value"])
            }
            "char_cost_mul"
            | "cbuff_char_cost"
            | "char_respawntime_mul"
            | "cbuff_respawn_time"
            | "char_skill_cd_mul"
            | "char_skill_cost_mul" => (Action::Operators, &["scale"]),
            "global_buff_stack" => (Action::Operators, &["sp"]),
            "enemy_attackradius_mul" => (Action::Enemies, &["scale"]),
            "ebuff_attack_radius" | "ebuff_skill_radius" => (Action::Enemies, &["range_scale"]),
            "global_lifepoint" | "gbuff_lifepoint" => (Action::SetLife, &["value"]),
            "level_life_point_add" => (Action::AddLife, &["value"]),
            "level_char_limit_add" | "global_placable_char_num_add" | "gbuff_placable_char_num" => {
                (Action::AddLimit, &["value"])
            }
            "global_squad_num_limit" => (Action::Squad, &["value"]),
            "global_initial_cost_add" | "level_init_cost_add" => (Action::AddDp, &["value"]),
            "global_cost_recovery_mul" | "cbuff_cost_recovery" => (Action::Recovery, &["scale"]),
            "cbuff_initial_cost" => (Action::SetDp, &["cost"]),
            "cbuff_max_cost" => (Action::Cap, &["max_cost", "max_cost_ceil"]),
            "global_forbid_location" => (Action::Forbid, &[]),
            "level_hidden_group_enable" => (Action::Group(true), &[]),
            "level_hidden_group_disable" => (Action::Group(false), &[]),
            "level_enemy_replace" => (Action::Replace, &[]),
            _ => {
                self.warn(warnings, "rune");
                return Ok(None);
            }
        };
        let labels: &[&str] = match action {
            Action::Operators => &["char", "profession"],
            Action::Enemies => &["enemy", "enemy_exclude", "enemy_level_type", "profession"],
            Action::Forbid => &["location"],
            Action::Group(_) => &["key"],
            Action::Replace => &["key", "value"],
            _ => &[],
        };
        // 未识别的条件可能限定作用对象或触发时机，不能把其余参数当成无条件加成。
        let unknown = self
            .values
            .keys()
            .filter(|key| !numbers.contains(&key.as_str()))
            .chain(
                self.targets
                    .keys()
                    .filter(|key| !labels.contains(&key.as_str())),
            );
        let mut supported = true;
        for name in unknown {
            self.warn(warnings, &format!("unsupported_parameter:{name}"));
            supported = false;
        }
        if !supported {
            return Ok(None);
        }
        ensure!(
            numbers.is_empty() || !self.values.is_empty(),
            "missing_modifier:{}",
            self.key
        );
        if let Some(name) = self.targets.get("profession") {
            if let Some(mask) =
                profession_mask(name).filter(|_| matches!(action, Action::Operators))
            {
                self.profession &= mask;
            } else if !matches!(action, Action::Enemies) || !name.eq_ignore_ascii_case("none") {
                self.warn(warnings, &format!("unsupported_profession:{name}"));
                return Ok(None);
            }
        }
        if matches!(action, Action::Operators) && (self.profession == 0 || self.tile == 0) {
            self.warn(warnings, "empty_operator_selector");
            return Ok(None);
        }
        if let Some(level) = self.targets.get("enemy_level_type") {
            if !parts(level).all(|item| matches!(item, "NORMAL" | "ELITE" | "BOSS")) {
                self.warn(warnings, &format!("unsupported_enemy_level:{level}"));
                return Ok(None);
            }
        }
        Ok(Some(action))
    }
    pub(super) fn num(&self, k: &str) -> Result<f32> {
        self.values
            .get(k)
            .copied()
            .with_context(|| format!("missing_modifier:{}:{k}", self.key))
    }
    pub(super) fn integer(&self, k: &str) -> Result<i32> {
        let x = self.num(k)?;
        ensure!(
            x.fract() == 0. && x.abs() < 1000000.,
            "non_integer_modifier"
        );
        Ok(x as i32)
    }
    pub(super) fn text(&self, key: &str) -> Result<&str> {
        self.targets
            .get(key)
            .map(String::as_str)
            .context("missing_modifier_target")
    }
    pub(super) fn matches(&self, id: &str, prefix: &str) -> bool {
        self.targets
            .get(prefix)
            .is_none_or(|s| parts(s).any(|k| k == id))
    }
    pub(super) fn apply_attributes(&self, attrs: &mut Attributes) -> Result<bool> {
        match self.key.as_str() {
            "char_cost_mul" | "cbuff_char_cost" => attrs.add(self, "cost", self.num("scale")?),
            "char_cost_add" => attrs.add(self, "cost", self.integer("value")? as f32),
            "char_blockcnt_add" => attrs.add(self, "block_cnt", self.integer("value")? as f32),
            "char_respawntime_mul" | "cbuff_respawn_time" => {
                attrs.add(self, "respawn_time", self.num("scale")?)
            }
            "char_respawntime_add" => attrs.add(self, "respawn_time", self.num("value")?),
            "char_attribute_add" | "char_attribute_mul" | "cbuff_attribute" => attrs.collect(self),
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub(super) fn apply_operators(
        &self,
        ops: &mut [Operator],
        attributes: &mut [Attributes],
        obstacles: &mut super::obstacle::Adjustments,
        excluded: &mut BTreeSet<String>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        let mut matched = obstacles.apply(self)?;
        for (op, attrs) in ops.iter_mut().zip(attributes).filter(|(op, _)| {
            op.profession & self.profession != 0
                && op.tile & self.tile != 0
                && self.matches(&op.member.id, "char")
        }) {
            matched = true;
            if op.respawn_frames.is_none()
                && (self.values.contains_key("respawn_time")
                    || matches!(
                        self.key.as_str(),
                        "char_respawntime_mul" | "char_respawntime_add" | "cbuff_respawn_time"
                    ))
            {
                self.warn(warnings, "missing_base_respawn_time");
            }
            match self.key.as_str() {
                "cbuff_excluded" | "char_exclude" => {
                    excluded.insert(op.member.id.clone());
                }
                "char_skill_cost_mul" | "char_skill_cd_mul" | "global_buff_stack" => {
                    self.adjust_skill(op, warnings)?;
                }
                _ => {
                    self.apply_attributes(attrs)?;
                }
            }
        }
        if !matched && self.origin.is_some() {
            self.warn(warnings, "no_matching_operator");
        }
        Ok(())
    }

    fn adjust_skill(&self, op: &mut Operator, warnings: &mut BTreeSet<String>) -> Result<()> {
        let adjust = |cost: &mut u32, initial: &mut u32, unit: u32, charges: u32| -> Result<()> {
            if self.key == "global_buff_stack" {
                *initial = initial.saturating_add_signed(self.integer("sp")? * unit as i32);
            } else {
                let scaled = *cost as f32 * self.num("scale")?;
                ensure!(
                    scaled > 0. && scaled <= crate::stage::MAX_TIME as f32,
                    "invalid_skill_cost"
                );
                *cost = if unit == 1 {
                    scaled.ceil()
                } else {
                    scaled.round().max(1.)
                } as u32;
            }
            *initial = (*initial).min(cost.saturating_mul(charges));
            Ok(())
        };
        let timed = |charge: &mut u32, first: &mut u32| -> Result<()> {
            let mut initial = *charge - *first;
            adjust(charge, &mut initial, FPS, 1)?;
            *first = *charge - initial;
            Ok(())
        };
        if let Some(income) = &mut op.income {
            timed(&mut income.every, &mut income.first)?;
        } else {
            match &mut op.skill {
                Some(Skill::Window {
                    on_deploy: true, ..
                }) => {}
                Some(Skill::Window {
                    charge_kind: Some(kind),
                    ..
                }) => {
                    let (initial, required) = kind.amounts();
                    adjust(required, initial, 1, 1)?;
                }
                Some(
                    Skill::Window { charge, first, .. }
                    | Skill::Toggle { charge, first, .. }
                    | Skill::SelfHeal { charge, first, .. },
                ) => timed(charge, first)?,
                Some(Skill::Strike {
                    required,
                    initial,
                    time_charge,
                    max_charges,
                    charge_frames,
                    ..
                }) => {
                    let old = *required;
                    adjust(required, initial, 1, u32::from(*max_charges))?;
                    if *time_charge && old != *required {
                        *charge_frames = u32::try_from(
                            (u64::from(*charge_frames) * u64::from(*required))
                                .div_ceil(u64::from(old)),
                        )?;
                    }
                }
                None if self.targets.contains_key("char")
                    || op.member.skill_level.is_some_and(|level| level > 0) =>
                {
                    self.warn(warnings, "unmodeled_skill_modifier");
                }
                None => {}
            }
        }
        Ok(())
    }

    pub(super) fn adjust_enemy(
        &self,
        e: &mut Enemy,
        attributes: &mut Attributes,
        level_type: i64,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        if !self.matches(&e.id, "enemy")
            || self
                .targets
                .get("enemy_exclude")
                .is_some_and(|list| parts(list).any(|id| id == e.id))
        {
            return Ok(());
        }
        if self.targets.contains_key("enemy_level_type") {
            let level = match level_type {
                0 => "NORMAL",
                1 => "ELITE",
                2 => "BOSS",
                _ => {
                    self.warn(warnings, "unknown_enemy_level");
                    return Ok(());
                }
            };
            if !self.matches(level, "enemy_level_type") {
                return Ok(());
            }
        }
        match self.key.as_str() {
            "enemy_attackradius_mul" => e.radius *= self.num("scale")?,
            "ebuff_attack_radius" => e.radius *= self.num("range_scale")?,
            "ebuff_skill_radius" => {
                let scale = self.num("range_scale")?;
                if let Some(blast) = &mut e.abilities.blast {
                    blast.radius *= scale;
                }
                if e.abilities.seal.is_some() || e.abilities.blast.is_some() {
                    warnings.insert(format!("enemy:{}:skill_area_multiplier_unverified", e.id));
                }
            }
            _ => attributes.collect(self),
        }
        Ok(())
    }
}

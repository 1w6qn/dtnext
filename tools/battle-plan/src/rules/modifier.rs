use super::{BTreeMap, BTreeSet, Enemy, Operator, Record};
use anyhow::{Context, Result, ensure};

#[derive(Clone, Debug)]
pub(super) struct Modifier {
    pub(super) key: String,
    profession: u32,
    tile: u8,
    values: BTreeMap<String, f32>,
    targets: BTreeMap<String, String>,
}

impl Modifier {
    pub(super) fn read(row: Record<'_>) -> Result<Self> {
        let key = row.str("Key").context("missing_rune_key")?.to_owned();
        let mut values = BTreeMap::new();
        let mut targets = BTreeMap::<String, String>::new();
        for b in row.records("Blackboard") {
            let k = b
                .str("Key")
                .context("missing_modifier")?
                .to_ascii_lowercase();
            if let Some(v) = b.str("ValueStr").filter(|s| !s.is_empty()) {
                // 禁用格可能分多行或用竖线分隔，需合并所有同名字段。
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
    fn matches(&self, id: &str, prefix: &str) -> bool {
        let t = self
            .targets
            .get(prefix)
            .or_else(|| self.targets.get(&format!("{prefix}_id")));
        t.is_none_or(|s| s.split('|').any(|k| k.trim() == id))
    }
    fn edit(&self, field: &str, x: f32) -> f32 {
        let Some(v) = self.values.get(field) else {
            return x;
        };
        if self.key.ends_with("_add") {
            x + v
        } else {
            x * v
        }
    }
    fn edit_stats(&self, hp: &mut i32, attack: &mut i32, defense: &mut i32, res: &mut i32) {
        *hp = self.edit("max_hp", *hp as f32).round() as i32;
        *attack = self.edit("atk", *attack as f32).round() as i32;
        *defense = self.edit("def", *defense as f32).round() as i32;
        *res = self.edit("magic_resistance", *res as f32).round() as i32;
    }
    fn has_unknown_stat(&self, extra: &str) -> bool {
        self.values.keys().any(|k| {
            k != extra
                && !matches!(
                    k.as_str(),
                    "max_hp" | "atk" | "def" | "magic_resistance" | "attack_speed"
                )
        })
    }

    pub(super) fn apply_operators(
        &self,
        ops: &mut [Operator],
        excluded: &mut BTreeSet<String>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        for op in ops.iter_mut().filter(|op| {
            op.profession & self.profession != 0
                && op.tile & self.tile != 0
                && self.matches(&op.member.id, "char")
        }) {
            match self.key.as_str() {
                "cbuff_excluded" | "char_exclude" => {
                    excluded.insert(op.member.id.clone());
                }
                "char_cost_mul" | "cbuff_char_cost" => {
                    op.cost = (op.cost as f32 * self.num("scale")?).ceil() as i32
                }
                "char_cost_add" => op.cost += self.integer("value")?,
                "char_blockcnt_add" => {
                    op.block = (i32::from(op.block) + self.integer("value")?).clamp(0, 16) as u8
                }
                _ => {
                    self.adjust_operator(op, warnings)?;
                }
            }
        }
        Ok(())
    }

    fn adjust_operator(&self, op: &mut Operator, warnings: &mut BTreeSet<String>) -> Result<()> {
        self.edit_stats(&mut op.hp, &mut op.attack, &mut op.defense, &mut op.res);
        op.block = self
            .edit("block_cnt", op.block as f32)
            .round()
            .clamp(0., 16.) as u8;
        op.attack_speed = self.edit("attack_speed", op.attack_speed);
        ensure!(op.attack_speed.is_finite(), "invalid_attack_speed");
        op.interval = crate::roster::period(op.base_attack_time, op.attack_speed.max(20.))?;
        if self.has_unknown_stat("block_cnt") {
            warnings.insert("unmodeled_operator_modifier".into());
        }
        Ok(())
    }

    pub(super) fn adjust_enemy(
        &self,
        e: &mut Enemy,
        attack_speed: &mut f32,
        warnings: &mut BTreeSet<String>,
    ) -> Result<()> {
        if !self.matches(&e.id, "enemy") {
            return Ok(());
        }
        match self.key.as_str() {
            "enemy_attackradius_mul" => e.radius *= self.num("scale")?,
            "ebuff_attack_radius" => e.radius *= self.num("range_scale")?,
            _ => {
                self.edit_stats(&mut e.hp, &mut e.attack, &mut e.defense, &mut e.res);
                e.speed = self.edit("move_speed", e.speed);
                *attack_speed = self.edit("attack_speed", *attack_speed);
                if self.has_unknown_stat("move_speed") {
                    warnings.insert("unmodeled_enemy_modifier".into());
                }
            }
        }
        Ok(())
    }
}

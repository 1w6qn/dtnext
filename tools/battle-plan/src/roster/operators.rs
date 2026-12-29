use super::skills::{Ability, selected_skill};
use super::*;

impl OperatorPool {
    pub fn load(pkg: &Package, roster: Roster) -> Result<Self> {
        let table = pkg
            .table("range_table")
            .and_then(|table| table.json())
            .context("missing_range_table")?;
        let ranges: BTreeMap<String, Range> = dtnext_json::from_slice(table)?;
        let max_base = matches!(roster, Roster::MaxBase);
        let maxed = matches!(roster, Roster::Maxed);
        let trial = maxed.then(|| maxed::Maxed::load(pkg)).transpose()?;
        let mut requested = BTreeMap::new();
        match roster {
            Roster::MaxBase | Roster::Maxed => {
                for id in pkg
                    .keys("character_table", "Characters")
                    .context("missing_character_table")?
                {
                    let row = pkg.character(&id).context("invalid_character")?;
                    if !row.is_obtainable_operator(&id) {
                        continue;
                    }
                    let phases = row.list("Phases").context("missing_phases")?;
                    let phase = phases.len().checked_sub(1).context("empty_phases")?;
                    let level = phases
                        .table(phase)
                        .and_then(|r| r.i64("MaxLevel"))
                        .context("missing_level")?;
                    requested.insert(
                        id.clone(),
                        Member {
                            id,
                            phase: phase.try_into()?,
                            level: level.try_into()?,
                            skill_level: row.records("Skills").next().map(|_| 7),
                            skill: None,
                            potential_rank: None,
                            module: None,
                            favor_points: None,
                        },
                    );
                }
            }
            Roster::Selected(members) => {
                let mut bases = BTreeSet::new();
                for m in members {
                    ensure!(
                        bases.insert(character::base_char_id(&m.id).to_owned()),
                        "同一干员不能同时编入多个职业：{}",
                        m.id
                    );
                    requested.insert(m.id.clone(), m);
                }
            }
        }
        let mut omitted = BTreeMap::new();
        let mut ops = Vec::new();
        for (id, mut m) in requested {
            let row = pkg.character_or_patch(&id)
                .with_context(|| format!("未知干员: {id}"))?;
            ensure!(
                row.is_obtainable_operator(&id),
                "不可用的干员: {id}"
            );
            if let Some(trial) = &trial {
                trial
                    .apply(row, &mut m)
                    .with_context(|| format!("满配试算配置不完整: {id}"))?;
            }
            if !max_base {
                validate_slot(pkg, &row, &m).with_context(|| format!("技能配置无效: {id}"))?
            }
            match build(pkg, row, m, &ranges) {
                Ok(op) => ops.push(op),
                Err(err) if max_base || err.to_string().starts_with("unsupported_archetype") => {
                    omitted.insert(id, err.to_string());
                }
                Err(err) => return Err(err.context(format!("干员配置无效: {id}"))),
            }
        }
        ensure!(!ops.is_empty() && ops.len() <= 2048, "没有能建模的可选干员");
        let hash = if maxed {
            sha256(&serde_json::to_vec(&("maxed", &ops, &omitted))?)
        } else {
            sha256(&serde_json::to_vec(&(max_base, &ops, &omitted))?)
        };
        Ok(Self {
            ops,
            omitted,
            hash,
            max_base,
            maxed,
        })
    }
}

pub(super) fn eligible(slot: &Record<'_>, m: &Member) -> bool {
    character::skill_unlock_requirement(slot)
        .is_some_and(|required| (i64::from(m.phase), i64::from(m.level)) >= required)
}

fn validate_slot(pkg: &Package, row: &Record<'_>, m: &Member) -> Result<()> {
    let grade = (i64::from(m.phase), i64::from(m.level));
    if let Some(rank) = m.potential_rank {
        let cap = character::max_potential_rank(row).context("缺少潜能上限")?;
        ensure!(i64::from(rank) <= cap, "潜能等级超出干员上限");
    }
    if let Some(module) = &m.module {
        let (info, entry) = equipment::lookup(pkg, &module.id).context("所选模组不在当前发布中")?;
        ensure!(info.template_id == m.id, "所选模组与干员职业不符");
        ensure!(grade.0 >= info.show_phase, "干员未达到模组开放阶段");
        if module.advanced(pkg)? {
            ensure!(
                grade.0 >= info.unlock_phase && grade.1 >= info.unlock_level,
                "干员未达到所选模组的解锁等级"
            );
            if let Some(points) = m.favor_points {
                let level = module.level.to_string();
                let need = entry.records("UnlockFavors")
                    .find(|r| r.str("Key") == Some(level.as_str()))
                    .and_then(|r| r.i64("Value"))
                    .context("所选模组缺少对应等级信赖要求")?;
                ensure!(i64::from(points) >= need, "干员未达到所选模组的信赖要求");
            }
        }
    }
    let rank = m.skill_level.unwrap_or_default();
    ensure!(rank <= 10, "技能等级必须为 0–10");
    if rank == 0 {
        ensure!(m.skill.is_none(), "指定 skill 时也请提供正的 skill_level");
        return Ok(());
    }
    let index = m.skill.unwrap_or(1);
    ensure!((1..=3).contains(&index), "skill 应为从 1 开始的技能序号");
    let slot = row
        .records("Skills")
        .nth(usize::from(index - 1))
        .context("没有此技能槽")?;
    ensure!(eligible(&slot, m), "所选技能尚未解锁");
    let key = slot.str("SkillId").context("技能槽未绑定技能")?;
    ensure!(
        pkg.skill(key)
            .and_then(|s| s.list("Levels"))
            .and_then(|s| s.table(usize::from(rank - 1)))
            .is_some(),
        "技能等级不存在"
    );
    let main = character::main_skill_cap(*row, grade).context("技能培养条件缺失")?;
    let mastery = character::unlocked_upgrades(slot.records("SpecializeLevelUpData"), grade)
        .context("技能专精条件缺失")?;
    ensure!(
        i64::from(rank.min(7)) <= main && i64::from(rank.saturating_sub(7)) <= mastery,
        "所需培养阶段未解锁"
    );
    Ok(())
}

#[derive(Default)]
struct NormalAttackTypes(BTreeMap<String, Effect>);

impl NormalAttackTypes {
    pub(super) fn load(pkg: &Package) -> Self {
        let Some(table) = pkg.root("gamedata_const") else {
            return Self::default();
        };
        Self(
            table
                .records("SubProfessionDamageTypePairs")
                .filter_map(|row| {
                    let id = row.nonempty_str("Key")?;
                    let effect = match row.enum_name("Value", "enum__Torappu_SubProfessionAttackType")? {
                        "PHYSICAL" => Effect::Physical,
                        "MAGICAL" => Effect::Arts,
                        "HEAL" => Effect::Heal,
                        // A baseline NONE does not make this branch an attack model.
                        _ => return None,
                    };
                    Some((id.to_owned(), effect))
                })
                .collect(),
        )
    }
}

fn build(
    pkg: &Package,
    row: Record<'_>,
    member: Member,
    ranges: &BTreeMap<String, Range>,
) -> Result<Operator> {
    let phase = row
        .list("Phases")
        .and_then(|p| p.table(member.phase as usize))
        .context("精英阶段不匹配")?;
    let level = i64::from(member.level);
    ensure!(
        level > 0 && level <= phase.i64("MaxLevel").unwrap_or(0),
        "等级超出精英阶段范围"
    );
    ensure!(
        member.skill_level.is_none_or(|l| l <= 10),
        "技能等级必须为 0–10"
    );
    let kind = row.str("SubProfessionId").context("没有分支职业")?;
    // Baseline damage classification does not establish targeting mechanics.
    // Retain the original positive list of modelled branches.
    let (air, aoe) = match kind {
        "fastshot" | "longrange" | "closerange" | "siegesniper" | "lord" | "corecaster"
        | "slower" | "underminer" | "primcaster" | "funnel" => (true, false),
        "bombarder" => (false, true),
        "aoesniper" | "splashcaster" => (true, true),
        "artsfghter" | "physician" | "ringhealer" | "wandermedic" | "healer" | "centurion"
        | "fighter" | "fearless" | "sword" | "protector" | "guardian" | "pioneer" | "charger"
        | "artsprotector" | "agent" | "shotprotector" | "primguard" | "primprotector"
        | "instructor" | "crusher" => (false, false),
        _ => bail!("unsupported_archetype:{kind}"),
    };
    let effect = pkg
        .cached_projection(|| NormalAttackTypes::load(pkg))
        .0
        .get(kind)
        .copied()
        .with_context(|| format!("unsupported_normal_attack_type:{kind}"))?;
    let tile: u8 = row.i64("Position").unwrap_or_default().try_into()?;
    ensure!((1..=3).contains(&tile), "unsupported_position");
    let frames: Vec<_> = phase.records("AttributesKeyFrames").collect();
    let (lo, hi) = (
        frames
            .iter()
            .rev()
            .find(|f| f.i64("Level").unwrap_or_default() <= level)
            .context("缺少属性下界")?,
        frames
            .iter()
            .find(|f| f.i64("Level").unwrap_or_default() >= level)
            .context("缺少属性上界")?,
    );
    let l = lo.i64("Level").unwrap_or_default();
    let h = hi.i64("Level").unwrap_or_default();
    let a = lo.table("Data").context("缺少属性")?;
    let b = hi.table("Data").context("缺少属性")?;
    let mix = |x: f64, y: f64| {
        if l == h {
            x
        } else {
            x + (y - x) * (level - l) as f64 / (h - l) as f64
        }
    };
    let int = |key| {
        mix(
            a.i64(key).unwrap_or_default() as f64,
            b.i64(key).unwrap_or_default() as f64,
        )
        .round() as i32
    };
    let float = |key| {
        mix(
            a.f32(key).unwrap_or_default() as f64,
            b.f32(key).unwrap_or_default() as f64,
        ) as f32
    };
    let bonus = stats::Bonus::read(pkg, row, &member)?;
    let hp = int("MaxHp").checked_add(bonus.hp).context("生命值超限")?;
    let attack = int("Atk").checked_add(bonus.attack).context("攻击力超限")?;
    let defense = int("Def")
        .checked_add(bonus.defense)
        .context("防御力超限")?;
    let cost = int("Cost").checked_add(bonus.cost).context("费用超限")?;
    let block = u8::try_from(
        int("BlockCnt")
            .checked_add(bonus.block)
            .context("阻挡数超限")?,
    )?;
    let base_attack_time = float("BaseAttackTime");
    let attack_speed = float("AttackSpeed") + bonus.speed as f32;
    let interval = period(base_attack_time, attack_speed)?;
    ensure!(
        hp > 0 && attack > 0 && defense >= 0 && cost >= 0 && block <= 16,
        "invalid_base_stats"
    );
    let range_id = phase.str("RangeId").context("missing_range")?;
    let mut range = ranges
        .get(range_id)
        .context("missing_range_entry")?
        .grids
        .iter()
        .map(|x| (x.row, x.col))
        .collect::<BTreeSet<_>>();
    ensure!(
        range.len() <= 256
            && range
                .iter()
                .all(|(r, c)| r.unsigned_abs() <= 128 && c.unsigned_abs() <= 128),
        "invalid_range"
    );
    if tile & 1 != 0 {
        range.insert((0, 0));
    }
    ensure!(!range.is_empty(), "empty_range");
    let (income, skill) = match selected_skill(pkg, row, &member) {
        Some(Ability::Income(income)) => (Some(income), None),
        Some(Ability::Combat(skill)) => (None, Some(skill)),
        None => (None, None),
    };
    let traits = Traits::load(row, &member)?;
    Ok(Operator {
        member,
        name: row.str("Name").unwrap_or("?").to_owned(),
        kind: kind.to_owned(),
        profession: row.i64("Profession").unwrap_or_default().try_into()?,
        tile,
        hp,
        attack,
        defense,
        cost,
        block,
        interval,
        base_attack_time,
        attack_speed,
        effect,
        air,
        aoe,
        air_first: kind == "fastshot",
        res: (float("MagicResistance").round() as i32)
            .checked_add(bonus.res)
            .context("法抗超限")?,
        hits: match kind {
            "centurion" | "crusher" => block.max(1),
            "ringhealer" => 3,
            _ => 1,
        },
        range: range.into_iter().collect(),
        income,
        skill,
        traits,
        taunt: int("TauntLevel"),
    })
}

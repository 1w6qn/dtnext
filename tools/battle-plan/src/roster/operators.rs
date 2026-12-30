use super::skills::{Ability, selected_skill};
use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RosterIdentity {
    max_base: bool,
    maxed: bool,
    members: Vec<Member>,
}

pub(super) struct OperatorLoader<'a> {
    pub(super) pkg: &'a Package,
    ranges: BTreeMap<String, Range>,
    attacks: BTreeMap<&'a str, Effect>,
    favor_phases: BTreeMap<u32, i64>,
}

impl<'a> OperatorLoader<'a> {
    pub(super) fn new(pkg: &'a Package) -> Result<Self> {
        let table = pkg
            .table("range_table")
            .and_then(|table| table.json())
            .context("missing_range_table")?;
        Ok(Self {
            pkg,
            ranges: dtnext_json::from_slice(table)?,
            attacks: normal_attack_types(pkg)?,
            favor_phases: BTreeMap::new(),
        })
    }

    pub(super) fn build(&mut self, row: Record<'_>, member: Member) -> Result<Operator> {
        use std::collections::btree_map::Entry;
        let favor_phase = match member.favor_points {
            Some(points) => Some(match self.favor_phases.entry(points) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => *entry.insert(favor(self.pkg, points)?.1),
            }),
            None => None,
        };
        build(
            self.pkg,
            row,
            member,
            favor_phase,
            &self.ranges,
            &self.attacks,
        )
    }
}

pub(super) fn maximum_grade(row: Record<'_>) -> Result<(u8, u16)> {
    let phases = row.list("Phases").context("missing_phases")?;
    let phase = phases.len().checked_sub(1).context("empty_phases")?;
    let level = phases
        .table(phase)
        .and_then(|r| r.i64("MaxLevel"))
        .context("missing_level")?;
    Ok((phase.try_into()?, level.try_into()?))
}

impl OperatorPool {
    pub(crate) fn from_presets(
        pkg: &Package,
        preset: &crate::stage::presets::Presets<'_>,
        no_characters: bool,
    ) -> Result<Self> {
        let mut members = preset.members()?;
        ensure!(
            no_characters || !members.is_empty(),
            "predefined_roster_empty"
        );
        members.sort_by(|(_, a), (_, b)| a.id.cmp(&b.id));
        let mut loader = OperatorLoader::new(pkg)?;
        let mut ops = Vec::with_capacity(members.len());
        for &(key, member) in &members {
            let row = pkg
                .character_or_patch(&member.id)
                .with_context(|| format!("未知预置干员: {key}"))?;
            validate_slot(pkg, &row, member, true)
                .with_context(|| format!("预置技能配置无效: {key}"))?;
            let mut op = loader
                .build(row, member.clone())
                .with_context(|| format!("预置干员配置无效: {key}"))?;
            op.predefined_key = Some(key.to_owned());
            ops.push(op);
        }
        Ok(Self {
            hash: sha256(&serde_json::to_vec(&members)?),
            ops,
            omitted: BTreeMap::new(),
            max_base: false,
            maxed: false,
        })
    }

    pub fn load(pkg: &Package, roster: Roster) -> Result<Self> {
        let mut loader = OperatorLoader::new(pkg)?;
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
                    let (phase, level) = maximum_grade(row)?;
                    requested.insert(
                        id.clone(),
                        Member {
                            id,
                            phase,
                            level,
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
        let mut identity = RosterIdentity {
            max_base,
            maxed,
            members: Vec::with_capacity(requested.len()),
        };
        for (id, mut m) in requested {
            let row = pkg
                .character_or_patch(&id)
                .with_context(|| format!("未知干员: {id}"))?;
            ensure!(row.is_obtainable_operator(&id), "不可用的干员: {id}");
            if let Some(trial) = &trial {
                trial
                    .apply(row, &mut m)
                    .with_context(|| format!("满配试算配置不完整: {id}"))?;
            }
            if !max_base {
                validate_slot(pkg, &row, &m, false)
                    .with_context(|| format!("技能配置无效: {id}"))?
            }
            identity.members.push(m.clone());
            match loader.build(row, m) {
                Ok(op) => ops.push(op),
                Err(err) if max_base || err.to_string().starts_with("unsupported_archetype") => {
                    omitted.insert(id, err.to_string());
                }
                Err(err) => return Err(err.context(format!("干员配置无效: {id}"))),
            }
        }
        ensure!(
            !ops.is_empty(),
            "没有能建模的可选干员，首个缺口为 {:?}",
            omitted.first_key_value()
        );
        ensure!(ops.len() <= 2048, "干员数量过多");
        let hash = sha256(&serde_json::to_vec(&identity)?);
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

pub(super) fn validate_slot(
    pkg: &Package,
    row: &Record<'_>,
    m: &Member,
    predefined: bool,
) -> Result<()> {
    let grade = (i64::from(m.phase), i64::from(m.level));
    if !predefined {
        let max = row
            .list("Phases")
            .and_then(|phases| phases.table(m.phase as usize))
            .and_then(|phase| phase.i64("MaxLevel"))
            .context("精英阶段不匹配")?;
        ensure!((1..=max).contains(&grade.1), "等级超出精英阶段范围");
    }
    if !predefined && let Some(rank) = m.potential_rank {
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
            if !predefined && let Some(points) = m.favor_points {
                let level = module.level.to_string();
                let need = entry
                    .records("UnlockFavors")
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
        .list("Skills")
        .and_then(|skills| skills.table(usize::from(index - 1)))
        .context("没有此技能槽")?;
    ensure!(eligible(&slot, m), "所选技能尚未解锁");
    let key = slot.nonempty_str("SkillId").context("技能槽未绑定技能")?;
    ensure!(
        pkg.skill(key)
            .and_then(|s| s.list("Levels"))
            .and_then(|s| s.table(usize::from(rank - 1)))
            .is_some(),
        "技能等级不存在"
    );
    // 关卡指定的技能按实际档位和槽位解锁条件装载，不经过玩家培养流程。
    if predefined {
        return Ok(());
    }
    let main = character::main_skill_cap(*row, grade).context("技能培养条件缺失")?;
    let mastery = character::unlocked_upgrades(slot.records("SpecializeLevelUpData"), grade)
        .context("技能专精条件缺失")?;
    ensure!(
        i64::from(rank.min(7)) <= main && i64::from(rank.saturating_sub(7)) <= mastery,
        "所需培养阶段未解锁"
    );
    Ok(())
}

fn normal_attack_types(pkg: &Package) -> Result<BTreeMap<&str, Effect>> {
    let root = pkg
        .root("gamedata_const")
        .context("missing_gamedata_const")?;
    let mut effects = BTreeMap::new();
    for row in root.records("SubProfessionDamageTypePairs") {
        let id = row
            .nonempty_str("Key")
            .context("missing_attack_type_branch")?;
        let ty = row
            .i64("Value")
            .and_then(|value| pkg.enum_name("enum__Torappu_SubProfessionAttackType", value));
        let effect = match ty {
            Some("PHYSICAL") => Effect::Physical,
            Some("MAGICAL") => Effect::Arts,
            Some("HEAL") => Effect::Heal,
            Some("NONE") => Effect::None,
            _ => bail!("unknown_normal_attack_type:{id}"),
        };
        effects.insert(id, effect);
    }
    ensure!(
        !effects.is_empty(),
        "missing_gamedata_const:SubProfessionDamageTypePairs"
    );
    Ok(effects)
}

pub(crate) struct Attributes<'a> {
    lower: Record<'a>,
    upper: Record<'a>,
    weight: f32,
}

impl<'a> Attributes<'a> {
    pub(crate) fn read(phase: Record<'a>, level: i64) -> Result<Self> {
        Self::keyframes(phase, "AttributesKeyFrames", level)
    }

    pub(super) fn keyframes(owner: Record<'a>, key: &str, level: i64) -> Result<Self> {
        // KeyFrames.TryGetData 对越界输入取端点。保留关卡原始等级，其他解锁判断仍需使用它。
        let mut frames = owner.records(key);
        let mut lower = frames
            .next()
            .with_context(|| format!("缺少属性关键帧 {key}"))?;
        let mut lo = lower.i64("Level").context("缺少属性关键帧等级")?;
        for upper in frames {
            if level <= lo {
                break;
            }
            let hi = upper.i64("Level").context("缺少属性关键帧等级")?;
            ensure!(hi >= lo, "属性关键帧等级倒序");
            if level < hi {
                return Ok(Self {
                    lower: lower.table("Data").context("缺少属性下界")?,
                    upper: upper.table("Data").context("缺少属性上界")?,
                    weight: (level - lo) as f32 / (hi - lo) as f32,
                });
            }
            lower = upper;
            lo = hi;
        }
        let data = lower.table("Data").context("缺少端点属性")?;
        Ok(Self {
            lower: data,
            upper: data,
            weight: 0.,
        })
    }

    fn mix(&self, x: f32, y: f32) -> f32 {
        x + (y - x) * self.weight
    }

    pub(crate) fn integer(&self, key: &str) -> Option<i32> {
        // AttributesData.Lerp 使用单精度，WriteAttributesField 对整数中点取偶数。
        Some(
            self.mix(self.lower.i64(key)? as f32, self.upper.i64(key)? as f32)
                .round_ties_even() as i32,
        )
    }

    pub(crate) fn float(&self, key: &str) -> Option<f32> {
        Some(self.mix(self.lower.f32(key)?, self.upper.f32(key)?))
    }
}

fn build(
    pkg: &Package,
    row: Record<'_>,
    member: Member,
    favor_phase: Option<i64>,
    ranges: &BTreeMap<String, Range>,
    attacks: &BTreeMap<&str, Effect>,
) -> Result<Operator> {
    let phase = row
        .list("Phases")
        .and_then(|p| p.table(member.phase as usize))
        .context("精英阶段不匹配")?;
    let attributes = Attributes::read(phase, i64::from(member.level))?;
    ensure!(
        member.skill_level.is_none_or(|l| l <= 10),
        "技能等级必须为 0–10"
    );
    let kind = row.str("SubProfessionId").context("没有分支职业")?;
    let text = description(row.str("Description").unwrap_or_default());
    let mut gaps = Vec::new();
    let (air, aoe) = match kind {
        "fastshot" | "longrange" | "closerange" | "siegesniper" | "lord" | "corecaster"
        | "slower" | "underminer" | "primcaster" | "funnel" | "blastcaster" | "summoner"
        | "soulcaster" | "ritualist" | "traper" | "tactician" | "supportiveranger" | "agent"
        | "shotprotector" | "hookmaster" | "blessing" | "reaperrange" => (true, false),
        "bombarder" | "hammer" | "fortress" => (false, true),
        "incantationmedic" | "phalanx" | "chain" | "mystic" => (true, false),
        "loopshooter" if text == "持有回旋投射物时才能够攻击（投射物需要时间回收）" => {
            (true, false)
        }
        "alchemist" if text == "可以投掷炼金单元协助作战" => (true, false),
        "geek" if text == "自身生命会不断流失" => (true, false),
        "hunter" if text.starts_with("攻击时需要消耗子弹且攻击力提升至") => {
            (true, false)
        }
        "skywalker" if text == "起飞后能够阻挡2个飞行敌人" => (true, false),
        "skybreaker"
            if text == "部署后起飞，起飞后只攻击空中敌人；技能开启时降落且攻击造成群体物理伤害"
                && row
                    .records("Talents")
                    .filter_map(|t| talents::active(t, &member))
                    .any(|t| {
                        t.bool("IsHideTalent") == Some(true) && t.str("PrefabKey") == Some("-1")
                    }) =>
        {
            (true, false)
        }
        "mechanizedrifleman"
            if text == "可以在自身周围部署射击机关，并转向射击机关以其攻击范围进行攻击" =>
        {
            (true, false)
        }
        "watchman" if text == "恢复友方单位生命，并且可以起飞" => (false, false),
        "dollkeeper" if row.str("Description") == Some(doll::TRAIT) => (false, false),
        "aoesniper" | "splashcaster" => (true, true),
        "artsfghter" | "physician" | "ringhealer" | "wandermedic" | "healer" | "centurion"
        | "fighter" | "fearless" | "sword" | "protector" | "guardian" | "pioneer" | "charger"
        | "artsprotector" | "primguard" | "primprotector" | "instructor" | "crusher" | "musha"
        | "unyield" | "reaper" | "pusher" | "craftsman" | "counsellor" | "bearer" | "duelist"
        | "dispatcher" | "mercenary" | "stalker" | "merchant" | "bard" | "librator"
        | "chainhealer" => (false, false),
        "executor"
            if text == "再部署时间大幅度减少"
                || text == "不进行攻击，且不受部署数量限制，但再部署时间极长" =>
        {
            (false, false)
        }
        _ => bail!("unsupported_archetype:{kind}"),
    };
    match kind {
        "summoner" | "soulcaster" | "tactician" => gaps.push(format!("trait:{kind}:summon")),
        "alchemist" => gaps.push("trait:alchemist:alchemy_unit".into()),
        "ritualist" | "primcaster" | "primguard" | "primprotector" => {
            gaps.push(format!("trait:{kind}:elemental"))
        }
        "traper" | "craftsman" => gaps.push(format!("trait:{kind}:device")),
        "mechanizedrifleman" => gaps.push("trait:mechanizedrifleman:shooting_device".into()),
        "supportiveranger" | "counsellor" | "mercenary" => {
            gaps.push(format!("trait:{kind}:support"))
        }
        _ => {}
    }
    let effect = attacks
        .get(kind)
        .copied()
        .with_context(|| format!("unsupported_normal_attack_type:{kind}"))?;
    let effect = if kind == "phalanx" && effect == Effect::None {
        Effect::Arts
    } else {
        effect
    };
    let position: u8 = row.i64("Position").unwrap_or_default().try_into()?;
    let tile: u8 = if matches!(kind, "pusher" | "hookmaster") && text.contains("可以放置于远程位")
    {
        3
    } else {
        position
    };
    ensure!((1..=3).contains(&tile), "unsupported_position");
    let int = |key| attributes.integer(key).unwrap_or_default();
    let float = |key| attributes.float(key).unwrap_or_default();
    let module = member
        .module
        .as_ref()
        .map(|m| m.phase(pkg))
        .transpose()?
        .flatten();
    let bonus = stats::Bonus::read(pkg, row, &member, module, favor_phase, &mut gaps)?;
    let mut singing = None;
    let passives = if kind == "bard" {
        singing = Some(bard::load(pkg, row, &member, &mut gaps)?);
        talents::Passives::default()
    } else {
        talents::Passives::load(pkg, row, &member, module, kind, &mut gaps)
    };
    let hp = int("MaxHp").checked_add(bonus.hp).context("生命值超限")?;
    let attack = int("Atk").checked_add(bonus.attack).context("攻击力超限")?;
    let defense = int("Def")
        .checked_add(bonus.defense)
        .context("防御力超限")?;
    let cost = int("Cost").checked_add(bonus.cost).context("费用超限")?;
    let respawn_frames = (attributes.lower.has("RespawnTime")
        || attributes.upper.has("RespawnTime"))
    .then(|| int("RespawnTime").saturating_add(bonus.respawn).max(0) as u32 * FPS);
    let block = u8::try_from(
        int("BlockCnt")
            .checked_add(bonus.block)
            .and_then(|b| b.checked_add(passives.flight_block))
            .context("阻挡数超限")?,
    )?;
    let base_attack_time = float("BaseAttackTime");
    let attack_speed = float("AttackSpeed") + bonus.speed as f32;
    let interval = if kind == "bard" {
        u32::MAX
    } else {
        period(base_attack_time, attack_speed)?
    };
    ensure!(
        hp > 0 && attack > 0 && defense >= 0 && cost >= 0 && block <= 16,
        "invalid_base_stats"
    );
    let range_id = passives
        .range
        .or_else(|| phase.str("RangeId"))
        .context("missing_range")?;
    let range = ranges
        .get(range_id)
        .context("missing_range_entry")?
        .offsets(tile & 1 != 0 && kind != "fortress")?;
    let mut skill_id = None;
    let mut ability = None;
    if let Some(rank) = member.skill_level.filter(|&v| v > 0) {
        let index = member
            .skill
            .unwrap_or(1)
            .checked_sub(1)
            .context("invalid_skill_slot")?;
        let slot = row
            .list("Skills")
            .and_then(|skills| skills.table(index as usize))
            .context("missing_skill_slot")?;
        let key = slot.nonempty_str("SkillId").context("missing_skill_id")?;
        skill_id = Some(key.to_owned());
        let before = gaps.len();
        if !eligible(&slot, &member) {
            gaps.push(format!("skill:{key}:locked"));
        } else if let Some((_, skill)) = &mut singing {
            ability = skill.take().map(Ability::Combat);
        } else if kind == "alchemist" {
            gaps.push(format!("skill:{key}:alchemy_unit"));
        } else if matches!(kind, "watchman" | "dollkeeper") {
            let reason = if kind == "dollkeeper" {
                "substitute_skill_interaction"
            } else {
                "flight_and_healing"
            };
            gaps.push(format!("skill:{key}:{reason}"));
            if let Some(token) = slot.nonempty_str("OverrideTokenKey") {
                gaps.push(format!("skill:{key}:override_token:{token}"));
            }
        } else if matches!(kind, "skywalker" | "skybreaker") {
            // 起降会改变阻挡方式和索敌。不能仅从增益文字构造普通的属性窗口。
            let effect = if kind == "skywalker" {
                "takeoff"
            } else {
                "landing_and_splash"
            };
            gaps.push(format!("skill:{key}:{effect}"));
        } else if kind == "dispatcher"
            || (kind == "bearer" && text != "技能发动期间阻挡数变为0")
            || (kind == "duelist" && text != "只有阻挡敌人时才能够回复技力")
        {
            gaps.push(format!("skill:{key}:unsupported_archetype:{kind}"));
        } else {
            ability = selected_skill(
                pkg,
                slot,
                kind,
                key,
                rank,
                base_attack_time,
                ranges,
                &mut gaps,
            );
            if let Some(Ability::Combat(Skill::Window {
                shadow, zero_block, ..
            })) = &mut ability
            {
                *zero_block |= kind == "bearer";
                let token_key = slot.nonempty_str("OverrideTokenKey");
                match (token_key, *shadow, passives.shadow.as_ref()) {
                    (Some(id), Some(cast), Some(token))
                        if token.id == id
                            && token.capacity == 3
                            && cast.first_sp <= token.cost
                            && passives.afterimage.is_some() => {}
                    (None, None, _) => {}
                    _ => {
                        let id = token_key.unwrap_or("missing");
                        gaps.push(format!("skill:{key}:override_token:{id}"));
                        *shadow = None;
                    }
                }
            }
        }
        if ability.is_none() && gaps.len() == before {
            gaps.push(format!("skill:{key}:unsupported_template"));
        }
    }
    let (income, mut skill, hunter_window) = match ability {
        Some(Ability::Income(income)) => (Some(income), None, None),
        Some(Ability::Combat(skill)) => (None, Some(skill), None),
        Some(Ability::Hunter(skill, window)) => (None, Some(skill), Some(window)),
        None => (None, None, None),
    };
    let (mut traits, hits) = Traits::load(kind, &text, &passives, block, ranges, &mut gaps)?;
    if kind == "dollkeeper" {
        traits.doll = doll::load(row, &passives, ranges, &mut gaps);
        if doll::hologram(row) && traits.doll.as_ref().and_then(|d| d.hologram).is_none() {
            bail!("unsupported_archetype:dollkeeper:hologram_on_hit")
        }
        if traits.doll.is_none() {
            gaps.push("trait:dollkeeper:substitute_mode".into());
        }
    }
    if kind == "hunter" {
        let mut spec = passives
            .trait_data
            .and_then(|row| hunter::load(row, base_attack_time))
            .context("unsupported_archetype:hunter:trait")?;
        spec.window = hunter_window;
        traits.hunter = Some(spec);
    }
    if kind == "geek" {
        // 该分支的基础 trait 均绑定 periodic_damage_by_hp_ratio[skip_modifier_fix][undeadable]。
        let mut data = passives
            .trait_data
            .filter(|r| {
                r.nonempty_str("OverrideDescripton").is_none()
                    && r.nonempty_str("RangeId").is_none()
            })
            .and_then(blackboard)
            .context("unsupported_archetype:geek:trait")?;
        traits.geek_loss = Some(
            data.remove("hp_ratio")
                .filter(|&ratio| ratio > 0. && ratio <= 1.)
                .context("unsupported_archetype:geek:hp_ratio")?,
        );
        gaps.push("trait:geek:first_pulse_and_nonlethal_floor".into());
        gaps.extend(data.into_keys().map(|key| format!("trait:geek:{key}")));
    }
    if let Some(scale) = passives.adjacent_scale {
        // narant_e_001 的 CheckTargetInRange 使用 x-4，范围包括自身所在格。
        let adjacent = ranges
            .get("x-4")
            .context("missing_trait_range:loopshooter")?
            .offsets(false)?;
        traits.near_damage = Some((adjacent, scale));
    }
    if kind == "ritualist" && traits.deploy.element_aura.is_some() {
        gaps.retain(|g| g != "trait:ritualist:elemental");
    }
    let effect = if traits.specialty.no_attack
        || traits.doll.as_ref().is_some_and(|d| d.hologram.is_some())
    {
        Effect::None
    } else {
        effect
    };
    if let Some((source, _)) = singing {
        traits.free_slot |= source.free_slot;
        traits.bard = Some(source);
    }
    if kind == "blessing"
        && let Some(Skill::Window { effect, .. }) = &mut skill
    {
        *effect = Some(Effect::Heal);
    }
    Ok(Operator {
        member,
        predefined_key: None,
        name: row.str("Name").unwrap_or("?").to_owned(),
        kind: kind.to_owned(),
        profession: row.i64("Profession").unwrap_or_default().try_into()?,
        tile,
        position,
        hp,
        attack,
        defense,
        cost,
        respawn_frames,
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
        hits,
        range,
        income,
        skill_id,
        skill,
        traits,
        taunt: int("TauntLevel"),
        gaps,
        talents: passives.bonuses,
    })
}

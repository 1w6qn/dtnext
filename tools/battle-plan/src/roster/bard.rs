use super::{FPS, Member, Skill, blackboard, description, operators, talents::active};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
use serde::Serialize;

const RECOVERY: &str = "attack@atk_to_hp_recovery_ratio";

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Bard {
    pub free_slot: bool,
    pub recovery: f32,
    pub attack_ratio: f32,
    pub defense_ratio: f32,
    pub allies_bonus: Option<(usize, f32)>,
    pub inspire: Option<Inspire>,
    zone_sp: Option<(String, f32)>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct Inspire {
    pub attack: f32,
    pub defense: f32,
    pub hp: f32,
    pub block: i8,
    pub recovery: f32,
}

impl Bard {
    pub(crate) fn stage_gaps(&self, pkg: &Package, stage_id: &str) -> Option<String> {
        let (chapter, _) = self.zone_sp.as_ref()?;
        let zone = pkg
            .stage(stage_id)
            .and_then(|s| s.nonempty_str("ZoneId"))
            .and_then(|id| pkg.record("zone_table", "Zones", id))
            .and_then(|z| z.nonempty_str("ZoneNameSecond"));
        match zone {
            Some(name) if name != chapter => None,
            Some(_) => Some(format!("bard:zone_sp_not_simulated:{chapter}")),
            None => Some(format!("bard:zone_sp_condition_unknown:{chapter}")),
        }
    }

    fn from_trait(row: Record<'_>, member: &Member) -> Option<Self> {
        let data = active(row.table("Trait")?, member)?;
        let vars = blackboard(data)?;
        let recovery = *vars
            .get(RECOVERY)
            .or_else(|| vars.get("atk_to_hp_recovery_ratio"))?;
        if vars.len() != 1
            || !(0.0..=1.0).contains(&recovery)
            || data.nonempty_str("RangeId").is_some()
        {
            return None;
        }
        let text = description(row.str("Description")?);
        let base = format!(
            "不攻击，持续恢复范围内所有友军生命（每秒恢复相当于自身攻击力{:.0}%的生命），自身不受鼓舞影响",
            recovery * 100.0
        );
        let free_slot = match text.strip_prefix(&base)? {
            "" => false,
            "，且不受部署数量限制，但再部署时间极长" => true,
            _ => return None,
        };
        Some(Self {
            recovery,
            free_slot,
            ..Self::default()
        })
    }

    fn talent(&mut self, row: Record<'_>, slot: Option<u8>) -> Option<()> {
        let text = description(
            row.nonempty_str("UpgradeDescription")
                .or_else(|| row.nonempty_str("Description"))?,
        );
        let vars = blackboard(row)?;
        if row.nonempty_str("RangeId").is_some() || row.nonempty_str("TokenKey").is_some() {
            return None;
        }
        if let (Some(&atk), Some(&def)) = (vars.get("atk"), vars.get("def"))
            && vars.len() == 2
            && text
                == format!(
                    "装备技能1时，攻击范围内友方单位攻击力+{:.0}%；装备技能2时，攻击范围内友方单位防御力+{:.0}%",
                    atk * 100.,
                    def * 100.
                )
        {
            match slot? {
                1 => self.attack_ratio = atk,
                2 => self.defense_ratio = def,
                _ => return None,
            }
            return Some(());
        }
        if let Some(&speed) = vars.get("sp_recovery_per_sec")
            && vars.len() == 1
            && speed > 0.
            && let Some((chapter, suffix)) = text.strip_prefix("在【")?.split_once("】中，")
            && !chapter.is_empty()
            && suffix == format!("攻击范围内所有友方干员技力自然回复速度+{speed}/秒")
        {
            self.zone_sp = Some((chapter.to_owned(), speed));
            return Some(());
        }
        None
    }

    fn module<'a>(
        &mut self,
        pkg: &'a Package,
        phase: Record<'a>,
        member: &Member,
        talents: &mut [Option<Record<'a>>],
        gaps: &mut Vec<String>,
    ) {
        let target =
            |part: Record<'_>| pkg.enum_name("enum__Torappu_UniEquipTarget", part.i64("Target")?);
        let display = phase.records("Parts").find_map(|part| {
            if target(part)? != "DISPLAY" {
                return None;
            }
            let t = active(part.table("OverrideTraitDataBundle")?, member)?;
            Some(description(t.nonempty_str("AdditionalDescription")?))
        });
        if phase.records("TokenAttributeBlackboard").next().is_some() {
            gaps.push("module:token_attributes".into());
        }
        for (index, part) in phase.records("Parts").enumerate() {
            let kind = target(part);
            if matches!(kind, Some("DISPLAY" | "NONE")) {
                continue;
            }
            if kind == Some("TALENT")
                && part.bool("IsToken") == Some(false)
                && part.nonempty_str("ValidInGameTag").is_none()
                && part.nonempty_str("ValidInMapTag").is_none()
                && let Some(data) = part
                    .table("AddOrOverrideTalentDataBundle")
                    .and_then(|v| active(v, member))
                && data.nonempty_str("TokenKey").is_none()
                && data
                    .list("ValidModeIndices")
                    .is_none_or(|ids| ids.is_empty())
            {
                if data.i64("TalentIndex") == Some(-1)
                    && data.bool("IsHideTalent") == Some(true)
                    && let Some(vars) = blackboard(data)
                    && let (Some(&cnt), Some(&atk)) = (vars.get("cnt"), vars.get("atk"))
                    && vars.len() == 2
                    && (1.0..=32.0).contains(&cnt)
                    && cnt.fract() == 0.
                    && display.as_ref().is_some_and(|s| {
                        *s == format!(
                            "攻击范围内存在{cnt}名及以上其他干员时，攻击力+{:.0}%（不受技能影响）",
                            atk * 100.
                        )
                    })
                {
                    self.allies_bonus = Some((cnt as usize, atk));
                    continue;
                }
                if let Some(i) = data
                    .i64("TalentIndex")
                    .and_then(|v| usize::try_from(v).ok())
                    && let Some(Some(base)) = talents.get_mut(i)
                    && data.nonempty_str("PrefabKey").is_some()
                    && data.nonempty_str("PrefabKey") == base.nonempty_str("PrefabKey")
                {
                    *base = data;
                    continue;
                }
            }
            gaps.push(format!("module:part:{index}:{}", kind.unwrap_or("unknown")));
        }
    }
}

fn inspire(data: Record<'_>, name: &str, recovery: f32) -> Option<Inspire> {
    let mut vars = blackboard(data)?;
    let text = description(data.str("Description")?)
        .replace(&format!("相当于{name}"), "相当于{source}")
        .replace("\\n", "，")
        .replace('\n', "，");
    let mut bonus = Inspire {
        recovery,
        ..Inspire::default()
    };
    match text.as_str() {
        "攻击范围内所有友方单位阻挡数-3，获得相当于{source}{atk:0%}攻击力的鼓舞效果"
            if vars.remove("block_cnt") == Some(-3.) && vars.remove(RECOVERY) == Some(recovery) =>
        {
            bonus.block = -3;
            bonus.attack = vars.remove("atk")?;
        }
        "攻击范围内所有友方单位阻挡数+1，并获得相当于{source}{def:0%}防御力和{max_hp:0%}生命值上限的鼓舞效果，自身特性效果提高至{attack@atk_to_hp_recovery_ratio:0%}"
            if vars.remove("block_cnt") == Some(1.) =>
        {
            bonus.block = 1;
            bonus.defense = vars.remove("def")?;
            bonus.hp = vars.remove("max_hp")?;
            bonus.recovery = vars.remove(RECOVERY)?;
        }
        "攻击范围内所有其他友方单位获得相当于{source}{atk:0%}攻击力的鼓舞效果" =>
        {
            bonus.attack = vars.remove("atk")?;
        }
        "攻击范围内所有其他友方单位获得相当于{source}{atk:0%}攻击力与防御力的鼓舞效果，自身特性效果提高至{attack@atk_to_hp_recovery_ratio:0%}，持续时间无限"
            if data.f32("Duration") == Some(-1.) =>
        {
            bonus.attack = vars.remove("atk")?;
            bonus.defense = vars.remove("def")?;
            bonus.recovery = vars.remove(RECOVERY)?;
        }
        _ => return None,
    }
    (vars.is_empty()
        && [bonus.attack, bonus.defense, bonus.hp, bonus.recovery]
            .into_iter()
            .all(|v| (0.0..=3.0).contains(&v)))
    .then_some(bonus)
}

fn window(
    pkg: &Package,
    row: Record<'_>,
    member: &Member,
    rank: u8,
    bard: &mut Bard,
) -> Result<Skill> {
    let index = member
        .skill
        .unwrap_or(1)
        .checked_sub(1)
        .context("invalid_slot")?;
    let slot = row
        .list("Skills")
        .and_then(|list| list.table(index.into()))
        .context("missing_slot")?;
    ensure!(operators::eligible(&slot, member), "locked");
    ensure!(
        slot.nonempty_str("OverrideTokenKey").is_none()
            && slot.nonempty_str("OverridePrefabKey").is_none(),
        "skill_override"
    );
    let id = slot.nonempty_str("SkillId").context("missing_skill_id")?;
    let level = pkg
        .skill(id)
        .and_then(|r| r.list("Levels"))
        .and_then(|rows| rows.table(usize::from(rank - 1)))
        .context("missing_skill_level")?;
    let mode = |r: Record<'_>, name: &str, key: &str| pkg.enum_name(key, r.i64(name)?);
    let automatic = match mode(level, "SkillType", "enum__Torappu_SkillType") {
        Some("MANUAL") => false,
        Some("AUTO") => true,
        _ => bail!("trigger"),
    };
    let sp = level.table("SpData").context("missing_sp")?;
    ensure!(
        level.nonempty_str("RangeId").is_none()
            && mode(level, "DurationType", "enum__Torappu_SkillDurationType") == Some("NONE")
            && mode(sp, "SpType", "enum__Torappu_SpType") == Some("INCREASE_WITH_TIME")
            && sp.i64("MaxChargeTime") == Some(1)
            && sp.f32("Increment") == Some(1.),
        "unsupported_bard_settings"
    );
    let cost = u32::try_from(sp.i64("SpCost").context("missing_sp_cost")?)?;
    let initial = u32::try_from(sp.i64("InitSp").context("missing_init_sp")?)?;
    ensure!(
        (1..=600).contains(&cost) && initial <= cost,
        "invalid_sp_cost"
    );
    let duration = match level.f32("Duration").context("missing_duration")? {
        -1.0 if automatic => u32::MAX,
        t if t > 0. && !automatic => crate::stage::frames(t)?,
        _ => bail!("unsupported_duration"),
    };
    bard.inspire = Some(
        inspire(
            level,
            row.nonempty_str("Name").context("missing_name")?,
            bard.recovery,
        )
        .context("unsupported_inspire")?,
    );
    // 技能窗口只维护发动和充能。范围属性由吟游者的光环统一计算。
    Ok(Skill::Window {
        id: id.into(),
        first: (cost - initial) * FPS,
        charge: cost * FPS,
        duration,
        automatic,
        on_deploy: false,
        charge_kind: None,
        range: None,
        ammo: None,
        shadow: None,
        execute_scale: None,
        execute_damage: 0,
        can_stop: false,
        attack: 0.,
        attack_scale: 1.,
        defense: 0.,
        speed: 0.,
        attack_time: 0.,
        dp: 0,
        dp_per_attack: 0,
        periodic_dp: None,
        all_targets: false,
        can_hit_air: false,
        hp: 0.,
        stop_attack: true,
        zero_block: false,
        block: 0,
        regen_ratio: 0.,
        attacks_by_block: false,
        ammo_cost: 1,
        ignore_ranged_penalty: false,
        camouflage: false,
        physical_dodge: 0.,
        arts_dodge: 0.,
        forward_extend: 0,
        sluggish: 0,
        targets: None,
        times: None,
        effect: None,
        near_all: false,
    })
}

pub(crate) fn load<'a>(
    pkg: &'a Package,
    row: Record<'a>,
    member: &Member,
    gaps: &mut Vec<String>,
) -> Result<(Bard, Option<Skill>)> {
    let mut bard = Bard::from_trait(row, member).context("unsupported_archetype:bard:trait")?;
    let mut talents = row
        .records("Talents")
        .map(|t| active(t, member))
        .collect::<Vec<_>>();
    if let Some(module) = &member.module
        && let Some(phase) = module.phase(pkg)?
    {
        bard.module(pkg, phase, member, &mut talents, gaps);
    }
    let rank = member.skill_level.filter(|&n| n > 0);
    let slot = rank.map(|_| member.skill.unwrap_or(1));
    for (index, t) in talents.into_iter().enumerate() {
        if let Some(data) = t
            && bard.talent(data, slot).is_none()
        {
            gaps.push(format!(
                "talent:{index}:{}",
                data.nonempty_str("Name").unwrap_or("unknown")
            ));
        }
    }
    let skill = rank.and_then(|r| match window(pkg, row, member, r, &mut bard) {
        Ok(skill) => Some(skill),
        Err(reason) => {
            let id = slot
                .and_then(|v| v.checked_sub(1))
                .and_then(|n| row.list("Skills")?.table(n.into())?.nonempty_str("SkillId"))
                .unwrap_or("unknown");
            gaps.push(format!("skill:{id}:{reason:#}"));
            None
        }
    });
    Ok((bard, skill))
}

use super::*;
mod strikes;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChargeKind {
    Hit { initial: u32, required: u32 },
    Hurt { initial: u32, required: u32 },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Skill {
    SelfHeal {
        id: String,
        first: u32,
        charge: u32,
        ratio: f32,
    },
    Toggle {
        id: String,
        first: u32,
        charge: u32,
        attack: f32,
        defense: f32,
        block: i8,
        range: Vec<(i16, i16)>,
        attacks_by_block: bool,
        regen_ratio: f32,
        speed: f32,
        physical_dodge: f32,
    },
    Window {
        id: String,
        first: u32,
        charge: u32,
        duration: u32,
        automatic: bool,
        on_deploy: bool,
        charge_kind: Option<ChargeKind>,
        range: Option<Vec<(i16, i16)>>,
        ammo: Option<u32>,
        shadow: Option<ShadowCast>,
        execute_scale: Option<f32>,
        execute_damage: i32,
        can_stop: bool,
        attack: f32,
        attack_scale: f32,
        defense: f32,
        speed: f32,
        attack_time: f32,
        dp: i32,
        dp_per_attack: i32,
        periodic_dp: Option<(u32, f32)>,
        all_targets: bool,
        can_hit_air: bool,
        hp: f32,
        stop_attack: bool,
        zero_block: bool,
        block: i8,
        regen_ratio: f32,
        attacks_by_block: bool,
        ammo_cost: u8,
        ignore_ranged_penalty: bool,
        camouflage: bool,
        physical_dodge: f32,
        arts_dodge: f32,
        forward_extend: u8,
        sluggish: u32,
        targets: Option<u8>,
        times: Option<u8>,
        effect: Option<Effect>,
        near_all: bool,
    },
    Strike {
        id: String,
        initial: u32,
        required: u32,
        time_charge: bool,
        hurt_charge: bool,
        max_charges: u8,
        charge_frames: u32,
        range: Option<Vec<(i16, i16)>>,
        all_targets: bool,
        heal_below: Option<f32>,
        effect: Option<Effect>,
        sluggish: u32,
        stun: u32,
        scale: f32,
        times: u8,
        targets: u8,
        dp: i32,
        self_heal_ratio: f32,
        self_heal: i32,
    },
}

impl Skill {
    pub fn id(&self) -> &str {
        match self {
            Self::SelfHeal { id, .. }
            | Self::Window { id, .. }
            | Self::Strike { id, .. }
            | Self::Toggle { id, .. } => id,
        }
    }
    pub fn dps_factor(&self) -> f32 {
        match *self {
            Self::SelfHeal { .. } => 1.,
            Self::Toggle { attack, speed, .. } => (1. + attack) * (1. + speed / 100.),
            Self::Window {
                charge,
                duration,
                attack,
                attack_scale,
                speed,
                times,
                ..
            } => {
                let fraction = duration as f32 / (duration as f32 + charge as f32);
                1. + ((1. + attack)
                    * attack_scale
                    * (1. + speed / 100.)
                    * f32::from(times.unwrap_or(1))
                    - 1.)
                    * fraction
            }
            Self::Strike {
                required,
                scale,
                times,
                ..
            } => 1. + (scale * f32::from(times) - 1.) / (required + 1) as f32,
        }
    }
}

pub(super) enum Ability {
    Income(Income),
    Combat(Skill),
    Hunter(Skill, hunter::HunterWindow),
}

pub(super) fn bounded_integer(value: f32, max: u32) -> Option<u32> {
    (value.fract() == 0. && (1. ..=max as f32).contains(&value)).then_some(value as u32)
}

// 关键词只分类尚未结算的部分。实际生效的参数必须匹配下方完整效果或独立条款。
pub(super) fn unsupported(key: &str, text: &str, fallback: &str, gaps: &mut Vec<String>) {
    let before = gaps.len();
    for (mechanism, names) in [
        ("trap", &["陷阱", "迎宾踏垫", "共振装置"][..]),
        ("overcharge", &["蓄力额外效果", "过载"]),
        (
            "multi_stage",
            &["第二次", "后续开启", "再次开启", "每使用过一次", "阶段"],
        ),
        ("activation_limit", &["最多使用", "次后技能"]),
        ("target_priority", &["优先", "不再以", "不会选择", "仅治疗"]),
        ("random_target", &["随机"]),
        ("talent_change", &["天赋"]),
        (
            "summon",
            &[
                "召唤",
                "援军",
                "浮游单元",
                "机动盾牌",
                "战术点",
                "狼群",
                "眠兽",
            ],
        ),
        (
            "displacement",
            &["推动", "推开", "拖拽", "牵引", "击退", "突进"],
        ),
        (
            "crowd_control",
            &["浮空", "束缚", "恐惧", "沉睡", "寒冷", "冻结", "战栗"],
        ),
        ("stun", &["晕眩"]),
        ("sluggish", &["停顿"]),
        ("dodge", &["闪避"]),
        ("guard", &["格挡"]),
        ("silence", &["特殊能力", "沉默"]),
        ("invisibility", &["隐匿"]),
        ("camouflage", &["迷彩"]),
        (
            "damage_reduction",
            &["抵挡", "庇护", "伤害降低", "受到的伤害"],
        ),
        ("shield", &["屏障", "护盾"]),
        (
            "counter_damage",
            &["每次受到攻击时对目标", "每次受到攻击对目标"],
        ),
        ("hp_loss", &["流失"]),
        ("decay", &["持续衰减", "逐渐衰减"]),
        ("respawn_change", &["再部署时间"]),
        ("enemy_attack_change", &["攻击力-"]),
        ("splash", &["溅射", "爆炸", "周围的敌人"]),
        ("chain", &["跳跃", "弹射"]),
        ("aftershock", &["余震"]),
        ("periodic_dp", &["逐渐获得", "逐渐回复", "回复总共"]),
        ("dp_change", &["点部署费用", "点费用", "部署费用-"]),
        ("sp_change", &["技力"]),
        ("damage_over_time", &["每秒受到", "持续受到", "每秒损失"]),
        ("periodic_healing", &["每秒恢复", "每秒回复", "持续恢复"]),
        ("healing", &["治疗", "回复生命值", "恢复生命值", "恢复自身"]),
        ("elemental", &["元素", "损伤"]),
        ("enemy_defense_change", &["防御力-", "法术抗性-"]),
        ("movement_speed", &["移动速度"]),
        (
            "attack_range",
            &["攻击范围扩大", "攻击范围增加", "攻击距离"],
        ),
        ("attack_interval", &["攻击间隔"]),
        ("attack_speed", &["攻击速度"]),
        ("block_change", &["阻挡数", "不阻挡"]),
        ("suspend_attack", &["停止攻击", "不再攻击", "无法攻击"]),
        ("true_damage", &["真实伤害", "变为真实"]),
        (
            "additional_damage",
            &["额外造成", "额外对", "附加", "追加", "额外选择"],
        ),
        ("damage_share", &["分摊", "转移", "延后"]),
        ("forced_exit", &["退出战场", "强制撤退", "自动撤退"]),
        ("resistance", &["获得抵抗"]),
        ("stacking", &["叠加", "偷取"]),
        (
            "aura",
            &["所有友方", "友方单位", "周围友军", "其他友方干员"],
        ),
        ("hp_condition", &["生命值低于", "生命低于", "生命值高于"]),
        ("projectile", &["子弹", "弹道"]),
        (
            "defense_penetration",
            &["无视目标防御", "无视目标{def_penetrate", "无视敌人"],
        ),
        ("ammo_recovery", &["补充{recover_cnt}", "补弹"]),
        ("ammo_scaling", &["每消耗1颗弹药"]),
        ("end_effect", &["技能结束后", "技能结束时"]),
        ("trait_change", &["特性的回复", "特性效果", "触发的特性"]),
        ("conditional_proc", &["概率", "几率", "仅攻击到"]),
    ] {
        if names.iter().any(|name| text.contains(*name)) {
            gaps.push(format!("skill:{key}:{mechanism}"));
        }
    }
    if text.contains("费用") && (text.contains("击败") || text.contains("击杀")) {
        gaps.push(format!("skill:{key}:dp_on_kill"));
    }
    if gaps.len() == before {
        gaps.push(format!("skill:{key}:{fallback}"));
    }
}

fn toggle(
    text: &str,
    id: &str,
    first: u32,
    charge: u32,
    range: &Range,
    mut vars: BTreeMap<&str, f32>,
) -> Option<Skill> {
    let mut attack = 0.;
    let mut defense = 0.;
    let mut block = 0;
    let mut regen_ratio = 0.;
    let mut speed = 0.;
    let mut physical_dodge = 0.;
    let attacks_by_block = match text.strip_prefix("可以在下列状态和初始状态间切换：，")?
    {
        "防御力-{-def:0%}，攻击距离缩短，攻击力+{atk:0%}，阻挡数+{block_cnt}，同时攻击阻挡的所有敌人，每秒恢复最大生命的{HP_RECOVERY_PER_SEC_BY_MAX_HP_RATIO:0.0%}" =>
        {
            attack = vars.remove("atk")?;
            defense = vars.remove("def")?;
            block = bounded_integer(vars.remove("block_cnt")?, 16)? as i8;
            regen_ratio = vars.remove("hp_recovery_per_sec_by_max_hp_ratio")?;
            true
        }
        "攻击范围缩小，防御力+{def:0%}，每秒恢复最大生命的{HP_RECOVERY_PER_SEC_BY_MAX_HP_RATIO:0.0%}" =>
        {
            defense = vars.remove("def")?;
            regen_ratio = vars.remove("hp_recovery_per_sec_by_max_hp_ratio")?;
            false
        }
        "攻击范围改为自身周围4格，获得{prob:0%}的物理闪避，同时攻击阻挡的所有敌人"
        | "攻击范围改为自身周围4格，攻击速度+{attack_speed}，获得{prob:0%}的物理闪避，同时攻击阻挡的所有敌人" =>
        {
            speed = vars.remove("attack_speed")?;
            physical_dodge = vars.remove("prob")?;
            true
        }
        _ => return None,
    };
    if !vars.is_empty()
        || !(0.0..=10.).contains(&attack)
        || !(-1.0..=10.).contains(&defense)
        || !(0.0..=1.).contains(&regen_ratio)
        || !(0.0..=1.).contains(&physical_dodge)
        || !(0.0..=500.).contains(&speed)
    {
        return None;
    }
    Some(Skill::Toggle {
        id: id.to_owned(),
        first,
        charge,
        attack,
        defense,
        block,
        range: range.offsets(false).ok()?,
        attacks_by_block,
        regen_ratio,
        speed,
        physical_dodge,
    })
}

pub(super) fn selected_skill(
    pkg: &Package,
    slot: Record<'_>,
    kind: &str,
    key: &str,
    skill_level: u8,
    base_attack_time: f32,
    ranges: &BTreeMap<String, Range>,
    gaps: &mut Vec<String>,
) -> Option<Ability> {
    if let Some(prefab) = slot.nonempty_str("OverridePrefabKey") {
        gaps.push(format!("skill:{key}:override_prefab:{prefab}"));
        if !key.starts_with("skcom_") || pkg.skill(prefab).is_some() {
            return None;
        }
    }
    let def = pkg
        .skill(key)?
        .list("Levels")?
        .table(skill_level.checked_sub(1)? as usize)?;
    let ammo = match pkg.enum_name("enum__Torappu_SkillDurationType", def.i64("DurationType")?)? {
        "NONE" => false,
        "AMMO" => true,
        value => {
            gaps.push(format!("skill:{key}:duration_type:{value}"));
            return None;
        }
    };
    if !ammo && let Some(token) = slot.nonempty_str("OverrideTokenKey") {
        gaps.push(format!("skill:{key}:override_token:{token}"));
        return None;
    }
    let trigger = pkg.enum_name("enum__Torappu_SkillType", def.i64("SkillType")?)?;
    let Some(sp) = def.table("SpData") else {
        gaps.push(format!("skill:{key}:missing_sp_data"));
        return None;
    };
    let Some(mut vars) = blackboard(def) else {
        gaps.push(format!("skill:{key}:unsupported_parameters"));
        return None;
    };
    if vars.is_empty() {
        gaps.push(format!("skill:{key}:empty_parameters"));
        return None;
    }
    let duration = def.f32("Duration")?;
    let text = description(def.str("Description")?)
        .replace("\\n", "，")
        .replace('\n', "，");
    if kind == "loopshooter"
        && !matches!(
            text.as_str(),
            "下次攻击的攻击力提高至{atk_scale:0%}"
                | "攻击力+{atk:0%}，每次攻击额外发射1个回旋投射物"
        )
    {
        // 弹射、附着和返程伤害会改变回收时机，不能只套用普通强化击倍率。
        gaps.push(format!("skill:{key}:returning_projectile_pattern"));
        unsupported(key, &text, "projectile", gaps);
        return None;
    }
    let range_id = def.nonempty_str("RangeId");
    let range = match range_id {
        Some(id) => {
            let Some(range) = ranges.get(id) else {
                gaps.push(format!("skill:{key}:missing_range:{id}"));
                return None;
            };
            Some(range)
        }
        None => None,
    };
    let sp_type = sp.i64("SpType")?;
    if trigger == "PASSIVE" {
        // 此版本的被动技能使用表内枚举未命名的 8，不能按自动回复技力处理。
        if ammo || sp_type != 8 || sp.i64("SpCost")? != 0 || sp.i64("InitSp")? != 0 {
            gaps.push(format!("skill:{key}:passive_sp"));
            return None;
        }
        let skill = windows::Window {
            key,
            automatic: true,
            on_deploy: true,
            charge_kind: None,
            first: 0,
            charge: 0,
            duration,
            ammo,
            range,
            base_attack_time,
        }
        .deployment(&text, vars, gaps);
        if skill.is_none() {
            gaps.push(format!("skill:{key}:passive"));
            unsupported(key, &text, "passive_trigger", gaps);
        }
        return skill.map(Ability::Combat);
    }
    let charge_mode = pkg.enum_name("enum__Torappu_SpType", sp_type)?;
    let cost = u32::try_from(sp.i64("SpCost")?).ok()?;
    let init = u32::try_from(sp.i64("InitSp")?).ok()?;
    let charges = u8::try_from(sp.i64("MaxChargeTime")?).ok()?;
    if cost == 0 || cost > 600 || charges == 0 || init > cost * u32::from(charges) {
        gaps.push(format!("skill:{key}:invalid_charge_limits"));
        return None;
    }
    if sp.f32("Increment")? != 1. {
        gaps.push(format!("skill:{key}:sp_increment"));
        return None;
    }
    let automatic = trigger == "AUTO";
    let mode = (trigger, charge_mode);
    if !ammo
        && automatic
        && matches!(
            charge_mode,
            "INCREASE_WITH_TIME" | "INCREASE_WHEN_ATTACK" | "INCREASE_WHEN_TAKEN_DAMAGE"
        )
        && matches!(duration, -1. | 0.)
        && (text.starts_with("下次") || text.starts_with("下一次"))
    {
        let charge = strikes::Charge {
            initial: init,
            required: cost,
            max_charges: charges,
            time_charge: charge_mode == "INCREASE_WITH_TIME",
            hurt_charge: charge_mode == "INCREASE_WHEN_TAKEN_DAMAGE",
        };
        let skill = charge.parse(key, &text, vars, range, gaps);
        if skill.is_none() {
            unsupported(key, &text, "next_attack", gaps);
        }
        return skill.map(Ability::Combat);
    }
    if charges != 1 {
        gaps.push(format!("skill:{key}:stored_charges"));
        unsupported(key, &text, "charged_cast", gaps);
        return None;
    }
    let charge_kind = match charge_mode {
        "INCREASE_WITH_TIME" => None,
        "INCREASE_WHEN_ATTACK" => Some(ChargeKind::Hit {
            initial: init,
            required: cost,
        }),
        "INCREASE_WHEN_TAKEN_DAMAGE" => Some(ChargeKind::Hurt {
            initial: init,
            required: cost,
        }),
        _ => {
            gaps.push(format!("skill:{key}:charge:{charge_mode}"));
            return None;
        }
    };
    let first = (cost - init) * FPS;
    let charge = cost * FPS;
    if automatic
        && charge_kind.is_none()
        && !ammo
        && matches!(duration, -1. | 0.)
        && let Some(extra) = text.strip_prefix("立即获得{cost}点部署费用")
    {
        let amount = bounded_integer(vars.remove("cost")?, 99)? as i32;
        match extra {
            "" if vars.is_empty() && range_id.is_none() => {}
            "，并闪避下次物理攻击" => gaps.push(format!("skill:{key}:dodge")),
            "，并增加一只“狼影”" => gaps.push(format!("skill:{key}:summon")),
            "，并使当前待部署区最右边的{cnt}名干员部署费用{value}" => {
                gaps.push(format!("skill:{key}:bench_cost_change"));
                gaps.push(format!("skill:{key}:instant_dp_timing"));
            }
            s if s.starts_with("，并使狼群下次攻击的攻击力提升至") => {
                gaps.push(format!("skill:{key}:summon_attack_and_recovery"));
                gaps.push(format!("skill:{key}:summon_kill_dp"));
            }
            _ => return None,
        }
        return Some(Ability::Income(Income {
            amount,
            first,
            every: charge,
            skill_level,
        }));
    }
    let instant_dp = trigger == "MANUAL"
        && !ammo
        && matches!(duration, -1. | 0.)
        && text.starts_with("立即获得{cost}点");
    if automatic || ammo || duration > 0. || instant_dp || text.contains("持续时间无限") {
        let window = windows::Window {
            key,
            automatic,
            on_deploy: false,
            charge_kind,
            first,
            charge,
            duration,
            ammo,
            range,
            base_attack_time,
        };
        if kind == "hunter" && vars.contains_key("reload_interval") {
            let ability = hunter::window(window, &text, vars, gaps);
            if ability.is_none() {
                unsupported(key, &text, "hunter_window", gaps);
            }
            return ability.map(|(skill, spec)| Ability::Hunter(skill, spec));
        }
        let skill = window.build(&text, vars, gaps);
        if skill.is_none() {
            let reason = if ammo {
                "ammo"
            } else if duration > 0. {
                "window"
            } else if text.contains("持续时间无限") {
                "permanent"
            } else if instant_dp {
                "instant_dp"
            } else {
                "automatic_cast"
            };
            unsupported(key, &text, reason, gaps);
        }
        return skill.map(Ability::Combat);
    }
    if mode == ("MANUAL", "INCREASE_WITH_TIME") && duration == 0. {
        if let Some(range) = range
            && text.starts_with("可以在下列状态和初始状态间切换")
        {
            return toggle(&text, key, first, charge, range, vars).map(Ability::Combat);
        }
        if range.is_none() && text == "立即恢复最大生命的{heal_scale:0%}" {
            let ratio = vars.remove("heal_scale")?;
            if !vars.is_empty() || ratio <= 0. || ratio > 1. {
                return None;
            }
            return Some(Ability::Combat(Skill::SelfHeal {
                id: key.into(),
                first,
                charge,
                ratio,
            }));
        }
    }
    unsupported(key, &text, "manual_cast", gaps);
    None
}

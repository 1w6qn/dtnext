use super::skills::{ChargeKind, bounded_integer};
use super::*;
mod clauses;
mod deployment;

#[derive(Clone, Copy)]
pub(super) struct Window<'a> {
    pub key: &'a str,
    pub automatic: bool,
    pub on_deploy: bool,
    pub charge_kind: Option<ChargeKind>,
    pub first: u32,
    pub charge: u32,
    pub duration: f32,
    pub ammo: bool,
    pub range: Option<&'a Range>,
    pub base_attack_time: f32,
}

impl Window<'_> {
    pub(super) fn build(
        self,
        text: &str,
        vars: BTreeMap<&str, f32>,
        gaps: &mut Vec<String>,
    ) -> Option<Skill> {
        self.exact(text, vars.clone(), gaps)
            .or_else(|| self.combination(text, vars, gaps))
    }

    fn exact(
        self,
        text: &str,
        mut vars: BTreeMap<&str, f32>,
        gaps: &mut Vec<String>,
    ) -> Option<Skill> {
        let Self {
            key,
            first,
            charge,
            duration,
            automatic,
            on_deploy,
            charge_kind,
            ammo,
            range,
            base_attack_time,
        } = self;
        let has_range = range.is_some();
        let range = match range {
            Some(r) => Some(r.offsets(false).ok()?),
            None => None,
        };
        let mut attack_scale = 1.;
        let mut can_stop = false;
        let mut rounds = None;
        let mut shadow = None;
        let mut execute_scale = None;
        let mut execute_damage = 0;
        let mut missing = Vec::new();
        for (field, placeholder) in [
            ("atk", "{atk:"),
            ("def", "{def:"),
            ("attack_speed", "{attack_speed}"),
            ("attack_speed", "{-attack_speed}"),
        ] {
            if text.contains(placeholder) && !vars.contains_key(field) {
                return None;
            }
        }
        let attack = vars.remove("atk").unwrap_or_default();
        let mut defense = vars.remove("def").unwrap_or_default();
        let speed = vars.remove("attack_speed").unwrap_or_default();
        let mut dp = 0;
        let mut dp_per_attack = 0;
        let mut camouflage = false;
        let mut forward_extend = 0;
        let mut arts_dodge = 0.;
        let mut targets = None;
        let mut times = None;
        let mut effect = None;
        let mut attack_time = 0.;
        let mut near_all = false;

        let duration = if ammo {
            if automatic || !matches!(duration, -1. | 0.) || has_range {
                return None;
            }
            let text = text.strip_suffix("，攻击装有{attack@trigger_time}发弹药，打完后结束（可随时停止技能）")
                .or_else(|| text.strip_suffix("，攻击装有{attack@trigger_time}发弹药，打完后技能结束（期间可随时停止技能）"))?;
            rounds = Some(bounded_integer(vars.remove("attack@trigger_time")?, 10000)?);
            can_stop = true;
            match text {
                "立刻在攻击范围内召唤{max_cnt}个魂灵之影（最多存在3个，技能结束后保留），攻击力+{atk:0%}，攻击间隔大幅增大，攻击时攻击力提升至{attack@atk_scale_3:0%}，溅射范围大幅扩大且第一天赋的发动概率提高至{attack@prob:0%}" =>
                {
                    attack_time = vars.remove("base_attack_time")?;
                    attack_scale = vars.remove("attack@atk_scale_3")?;
                    let prob = vars.remove("attack@prob")?;
                    if !(0.0..=1.).contains(&prob) {
                        return None;
                    }
                    shadow = Some(ShadowCast {
                        count: bounded_integer(vars.remove("max_cnt")?, 3)? as u8,
                        first_sp: bounded_integer(vars.remove("sp")?, 600)?,
                        // 黑板未单列溅射半径，取 PRTS 对该弹药技能的记录。
                        radius: 2.5,
                        prob,
                    });
                }
                "攻击力+{atk:0%}，攻击速度+{attack_speed}，自身获得迷彩，每次攻击时获得{cost}点部署费用。" =>
                {
                    dp_per_attack = bounded_integer(vars.remove("cost")?, 99)? as i32;
                    camouflage = true;
                }
                "攻击距离+{ability_range_forward_extend}，攻击力+{atk:0%}，攻击速度+{attack_speed}" =>
                {
                    forward_extend =
                        bounded_integer(vars.remove("ability_range_forward_extend")?, 128)? as u8;
                }
                "攻击力+{atk:0%}，攻击间隔略微缩短，优先攻击使用远程武器的敌人并且不容易成为敌人的攻击目标" =>
                {
                    attack_time = vars.remove("base_attack_time")?;
                    missing.extend(["ranged_priority", "taunt"]);
                }
                "攻击间隔稍微延长，发射龙矢对敌人造成相当于攻击力{attack@atk_scale:0%}的物理伤害，击中目标后稍微延迟爆炸，对目标以及周围敌人造成相当于攻击力{attack@splash_atk_scale:0%}的物理伤害" =>
                {
                    attack_time = vars.remove("base_attack_time")?;
                    attack_scale = vars.remove("attack@atk_scale")?;
                    vars.remove("attack@splash_atk_scale")?;
                    vars.remove("attack@splash_projectile_delay_time")?;
                    missing.push("delayed_splash");
                }
                "攻击力+{atk:0%}，防御力+{def:0%}，技能期间若受到致命伤害，立即消耗{ammo_cost}发弹药抵挡这次伤害" =>
                {
                    vars.remove("ammo_cost")?;
                    missing.push("lethal_ammo_guard");
                }
                _ => return None,
            }
            u32::MAX
        } else if matches!(duration, -1. | 0.) {
            // 部分无限技能以 0 表示持续时间；-1 也用于强化下次攻击，均需匹配完整描述。
            if automatic {
                match text.strip_suffix("，持续时间无限")? {
                    "攻击力+{atk:0%}，防御力+{def:0%}，攻击距离加长"
                    | "攻击范围扩大，攻击力+{atk:0%}，攻击速度+{attack_speed}"
                    | "攻击速度略微降低，但攻击力+{atk:0%}，攻击范围扩大"
                        if has_range => {}
                    "攻击力+{atk:0%}，攻击变为{attack@times}连击" if !has_range => {
                        times = Some(bounded_integer(vars.remove("attack@times")?, 16)? as u8);
                    }
                    "攻击力+{atk:0%}，可以同时攻击{attack@max_target}个敌方单位" if !has_range =>
                    {
                        targets =
                            Some(bounded_integer(vars.remove("attack@max_target")?, 16)? as u8);
                    }
                    "攻击范围扩大，攻击力+{atk:0%}，使攻击范围内生命值低于逻各斯攻击力{attack@kill_atk_scale:0%}的敌人立刻倒下、并对另一个随机目标造成与倒下单位生命值相等的法术伤害"
                        if has_range =>
                    {
                        let scale = vars.remove("attack@kill_atk_scale")?;
                        if scale <= 0. {
                            return None;
                        }
                        execute_scale = Some(scale);
                        execute_damage =
                            bounded_integer(vars.remove("attack@kill_damage")?, i32::MAX as u32)?
                                .try_into()
                                .ok()?;
                    }
                    "攻击力+{atk:0%}，每次可额外治疗一名单位，攻击范围内所有友方单位每秒回复纯烬艾雅法拉攻击力{agoat2_s_1[aura].ep_heal_ratio:0%}的元素损伤"
                        if !has_range =>
                    {
                        vars.remove("agoat2_s_1[aura].ep_heal_ratio")?;
                        targets = Some(2);
                        missing.push("elemental_recovery_aura");
                    }
                    "攻击力+{atk:0%}，攻击目标失去特殊能力{attack@silence}秒" if !has_range =>
                    {
                        vars.remove("attack@silence")?;
                        missing.push("silence");
                    }
                    "攻击力+{atk:0%}，优先攻击当前生命百分比最低的敌人" if !has_range => {
                        missing.push("hp_priority")
                    }
                    "攻击力+{atk:0%}，并获得{prob:0%}的法术闪避" if !has_range => {
                        arts_dodge = vars.remove("prob")?;
                        if !(0.0..=1.).contains(&arts_dodge) {
                            return None;
                        }
                    }
                    "攻击力+{atk:0%}，天赋的伤害加成提升至{scale_delta_to_one:0.0}倍"
                        if !has_range =>
                    {
                        vars.remove("scale_delta_to_one")?;
                        missing.push("talent_scale");
                    }
                    _ => return None,
                }
            } else if text == "攻击力+{atk:0%}，技能持续时间无限，可主动关闭技能" && !has_range
            {
                can_stop = true;
            } else {
                return None;
            }
            u32::MAX
        } else if (0.1..=600.).contains(&duration) && !has_range {
            if automatic {
                match text {
                    "攻击变为{attack@times}连射，技能会自动开启"
                    | "攻击变为{attack@times}连射，攻击间隔略微缩短，技能会自动开启"
                    | "攻击变为{attack@times}连射，攻击间隔少量缩短，技能会自动开启"
                    | "攻击变为{attack@times}连射，攻击间隔少量缩短，攻击力提升至{attack@atk_scale:0%}，技能会自动开启"
                    | "攻击变为{attack@times}连射，攻击间隔一定程度缩短，攻击力提升至{attack@atk_scale:0%}，技能会自动开启" =>
                    {
                        attack_time = vars.remove("base_attack_time")?;
                        times = Some(bounded_integer(vars.remove("attack@times")?, 16)? as u8);
                        attack_scale = vars.remove("attack@atk_scale")?;
                    }
                    "攻击力+{atk:0%}，攻击速度+{attack_speed}，技能自动开启"
                    | "攻击速度+{attack_speed}" => {}
                    "防御力+{def:0%}，天赋效果提升至{talent_scale:0%}，技能自动开启" =>
                    {
                        vars.remove("talent_scale")?;
                        missing.push("talent_scale");
                    }
                    _ => return None,
                }
            } else {
                match text {
                    "攻击力+{atk:0%}"
                    | "防御力+{def:0%}"
                    | "攻击速度+{attack_speed}"
                    | "攻击力和防御力各+{atk:0%}"
                    | "攻击力+{atk:0%}，防御力+{def:0%}"
                    | "防御力+{def:0%}，攻击力+{atk:0%}"
                    | "攻击力+{atk:0%}，攻击速度+{attack_speed}"
                    | "攻击速度+{attack_speed}，防御力+{def:0%}"
                    | "攻击速度-{-attack_speed}，攻击力+{atk:0%}" => {}
                    "攻击力+{atk:0%}，立刻回收玛丽·安并刷新其再部署时间"
                        if charge_kind.is_none() && attack > 0. && defense == 0. && speed == 0. =>
                    {
                        missing.push("shooting_device_recall");
                    }
                    "攻击力+{atk:0%}，攻击速度+{attack_speed}，同时攻击{attack@max_target}个目标，玛丽·安在场时，自身攻击使目标防御力{attack@def:0%}，持续{attack@buff_duration}秒"
                        if charge_kind.is_none() && attack > 0. && defense == 0. && speed > 0. =>
                    {
                        targets =
                            Some(bounded_integer(vars.remove("attack@max_target")?, 16)? as u8);
                        if !(-1. ..0.).contains(&vars.remove("attack@def")?)
                            || vars.remove("attack@buff_duration")? <= 0.
                        {
                            return None;
                        }
                        missing.push("shooting_device_defense_reduction");
                    }
                    "攻击力+{atk:0%}，攻击变为2连射" => times = Some(2),
                    "攻击力+{atk:0%}，每次攻击额外发射1个回旋投射物"
                        if matches!(charge_kind, Some(ChargeKind::Hit { .. }))
                            && attack > 0.
                            && defense == 0.
                            && speed == 0.
                            && vars.remove("cnt") == Some(2.) =>
                    {
                        times = Some(2);
                        // 两个视角的 Begin 片长不同，命中与回收分别由弹体处理。
                        missing.push("directional_begin_timing");
                    }
                    "普通攻击变为二连击，且攻击间隔略微缩短"
                    | "普通攻击变为二连击，且攻击间隔少量缩短"
                    | "普通攻击变为二连击，且攻击间隔一定程度缩短"
                    | "普通攻击变为二连击，且攻击间隔较大幅度缩短" => {
                        times = Some(2);
                        attack_time = vars.remove("base_attack_time")?;
                    }
                    "攻击力+{atk:0%}，攻击时对攻击范围内的所有敌人应用特性加成" =>
                    {
                        if attack <= 0. || defense != 0. || speed != 0. {
                            return None;
                        }
                        near_all = true
                    }
                    "攻击力+{atk:0%}，普通攻击的伤害类型变为法术"
                    | "攻击力+{atk:0%}，普通攻击造成法术伤害"
                    | "防御力+{def:0%}，攻击力+{atk:0%}，普通攻击造成法术伤害" => {
                        effect = Some(Effect::Arts)
                    }
                    "攻击力+{atk:0%}，普通攻击改为治疗友方单位" => {
                        effect = Some(Effect::Heal)
                    }
                    "防御力降至0，攻击力+{atk:0%}" => defense = -1.,
                    "攻击力+{atk:0%}，治疗目标数-1" | "攻击力+{atk:0%}，每次可额外治疗一名单位" => {
                        targets = Some(2)
                    }
                    "攻击力+{atk:0%}，每次攻击额外攻击1个目标"
                    | "攻击力+{atk:0%}，额外攻击一个目标"
                    | "攻击力+{atk:0%}，可以额外攻击一个敌人" => {
                        targets =
                            Some(bounded_integer(vars.remove("attack@max_target")?, 16)? as u8);
                    }
                    "立即获得{cost}点部署费用，攻击力+{atk:0%}"
                    | "获得{cost}点部署费用，攻击力+{atk:0%}" => {
                        dp = bounded_integer(vars.remove("cost")?, 99)? as i32;
                    }
                    "攻击间隔减小"
                    | "攻击间隔较大幅度减小"
                    | "攻击间隔大幅度减小"
                    | "攻击间隔缩短"
                    | "攻击间隔较大幅度缩短"
                    | "攻击间隔大幅度缩短"
                    | "攻击间隔极大幅度缩短"
                    | "攻击间隔增大，攻击力+{atk:0%}"
                    | "攻击间隔略微增大，攻击力+{atk:0%}" => {
                        attack_time = vars.remove("base_attack_time")?;
                    }
                    _ => return None,
                }
            }
            (duration * FPS as f32).round() as u32
        } else {
            return None;
        };
        if !vars.is_empty()
            || !(0.0..=10.).contains(&attack)
            || !(0.1..=10.).contains(&attack_scale)
            || !(-1.0..=10.).contains(&defense)
            || !(-100.0..=500.).contains(&speed)
            || base_attack_time + attack_time <= 0.
        {
            return None;
        }
        gaps.extend(
            missing
                .into_iter()
                .map(|name| format!("skill:{key}:{name}")),
        );
        Some(Skill::Window {
            id: key.into(),
            first,
            charge,
            duration,
            automatic,
            on_deploy,
            charge_kind,
            range,
            ammo: rounds,
            shadow,
            execute_scale,
            execute_damage,
            can_stop,
            attack_scale,
            attack,
            defense,
            speed,
            dp,
            dp_per_attack,
            periodic_dp: None,
            all_targets: false,
            can_hit_air: false,
            hp: 0.,
            stop_attack: false,
            zero_block: false,
            block: 0,
            regen_ratio: 0.,
            attacks_by_block: false,
            ammo_cost: 1,
            ignore_ranged_penalty: false,
            camouflage,
            physical_dodge: 0.,
            arts_dodge,
            forward_extend,
            sluggish: 0,
            effect,
            attack_time,
            targets,
            times,
            near_all,
        })
    }
}

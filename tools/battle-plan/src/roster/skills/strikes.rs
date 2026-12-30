use super::*;
use crate::stage::frames;

pub(super) struct Charge {
    pub initial: u32,
    pub required: u32,
    pub max_charges: u8,
    pub time_charge: bool,
    pub hurt_charge: bool,
}

impl Charge {
    fn description<'a>(&self, text: &'a str, vars: &mut BTreeMap<&str, f32>) -> Option<&'a str> {
        let text = text
            .strip_prefix("下次")
            .or_else(|| text.strip_prefix("下一次"))?;
        if let Some((action, suffix)) = text.rsplit_once(['，', '；'])
            && let Some(count) = suffix
                .strip_prefix("可充能")
                .or_else(|| suffix.strip_prefix("可以充能"))
            && let Some(count) = count.strip_suffix('次')
        {
            let count = match count {
                "{cnt}" | "{ct}" => {
                    bounded_integer(vars.remove(&count[1..count.len() - 1])?, 255)? as u8
                }
                _ => count.parse::<u8>().ok()?,
            };
            return (count == self.max_charges).then_some(action.trim_end_matches('；'));
        }
        (self.max_charges == 1).then_some(text)
    }

    pub(super) fn parse(
        self,
        id: &str,
        text: &str,
        mut vars: BTreeMap<&str, f32>,
        range: Option<&Range>,
        gaps: &mut Vec<String>,
    ) -> Option<Skill> {
        let text = self.description(text, &mut vars)?;
        let mut times = 1;
        let mut targets = 1;
        let mut all_targets = false;
        let mut use_range = false;
        let mut heal_below = None;
        let mut dp = 0;
        let mut self_heal = 0;
        let mut self_heal_ratio = 0.;
        let mut sluggish = 0;
        let mut stun = 0;
        let mut effect = None;
        let mut scale_key = "atk_scale";
        let mut missing = Vec::new();
        let (primary, mut extra) = text.split_once('，').unwrap_or((text, ""));
        match primary {
            "攻击的攻击力提高至{atk_scale:0%}"
            | "攻击的攻击力提升至{atk_scale:0%}"
            | "攻击时攻击力提升至{atk_scale:0%}"
            | "的攻击力提升至{atk_scale:0%}" => {}
            "攻击时攻击力提升至{pasngr_s_1.atk_scale:0%}"
                if extra == "最多在{pasngr_s_1.max_target}个目标间跳跃，攻击造成的停顿时间延长至{pasngr_s_1.sluggish}秒" =>
            {
                scale_key = "pasngr_s_1.atk_scale";
                sluggish = frames(vars.remove("pasngr_s_1.sluggish")?).ok()?;
                missing.push("chain");
                extra = "";
            }
            "攻击变为攻击力{atk_scale:0%}的二连击" => times = 2,
            "攻击变为三连击" if extra.starts_with("每次造成相当于{atk_scale:0%}攻击力的物理伤害，") => {
                times = 3;
                effect = Some(Effect::Physical);
                extra = extra.split_once('，')?.1;
            }
            "攻击时回复自身{hp_ratio:0%}的最大生命"
                if self.hurt_charge && extra.starts_with("对周围所有地面敌人造成") => {
                gaps.push(format!("skill:{id}:instant_hurt_trigger"));
                return None;
            }
            "攻击变为{times}连射" if extra == "每次射击造成相当于攻击力{atk_scale:0%}的伤害" =>
            {
                times = bounded_integer(vars.remove("times")?, 16)? as u8;
                extra = "";
            }
            "攻击时连续射击{times}次" | "攻击时连续射击2次"
                if extra == "每次射击造成相当于攻击力{atk_scale:0%}的物理伤害" =>
            {
                times = if primary.contains("{times}") {
                    bounded_integer(vars.remove("times")?, 16)? as u8
                } else {
                    2
                };
                effect = Some(Effect::Physical);
                extra = "";
            }
            "攻击连续攻击两次" if extra == "每次造成相当于攻击力{atk_scale:0%}的法术伤害" =>
            {
                times = 2;
                effect = Some(Effect::Arts);
                extra = "";
            }
            "攻击造成相当于攻击力{atk_scale:0%}的物理伤害"
            | "攻击造成攻击力{atk_scale:0%}的物理伤害"
            | "攻击时造成{atk_scale:0%}攻击力的物理伤害" => {
                effect = Some(Effect::Physical);
            }
            "攻击对四周所有敌人造成相当于攻击力{atk_scale:0%}的物理伤害"
            | "攻击对周围8格内所有地面敌人造成相当于攻击力{atk_scale:0%}的物理伤害" => {
                effect = Some(Effect::Physical);
                use_range = true;
                all_targets = true;
            }
            "攻击对周围最多{max_target}名地面敌人造成两次相当于攻击力{atk_scale_s1:0%}的物理伤害" => {
                targets = bounded_integer(vars.remove("max_target")?, 16)? as u8;
                times = 2;
                scale_key = "atk_scale_s1";
                effect = Some(Effect::Physical);
                use_range = true;
            }
            "攻击造成两次相当于攻击力{atk_scale:0%}的法术伤害并使目标束缚{unmove}秒" => {
                if vars.remove("times")? != 2. {
                    return None;
                }
                times = 2;
                effect = Some(Effect::Arts);
                missing.push("bind");
            }
            "攻击对目标造成相当于攻击力{atk_scale:0%}的物理伤害并使其浮空{levitate}秒"
                if extra == "再对其追加一次相当于攻击力{atk_scale:0%}的物理伤害" => {
                times = 2;
                effect = Some(Effect::Physical);
                missing.extend(["levitate", "follow_up_timing"]);
                extra = "";
            }
            "攻击选择攻击范围内距离目标点最远的{max_target_attack}个敌人为目标"
                if extra.starts_with("造成相当于攻击力{atk_scale:0%}的法术伤害，攻击造成的停顿时间延长至{sluggish}秒，") => {
                targets = bounded_integer(vars.remove("max_target_attack")?, 16)? as u8;
                sluggish = frames(vars.remove("sluggish")?).ok()?;
                effect = Some(Effect::Arts);
                missing.push("target_priority");
                extra = extra.splitn(3,'，').nth(2)?;
            }
            "攻击变为投掷源石炸弹" if extra=="爆炸范围扩大，造成相当于攻击力{atk_scale:0%}的物理伤害" => {
                effect = Some(Effect::Physical);
                missing.push("expanded_splash");
                extra = "";
            }
            "攻击造成相当于攻击力{atk_scale_s1:0%}的物理伤害" => {
                scale_key = "atk_scale_s1";
                effect = Some(Effect::Physical);
            }
            "攻击造成相当于攻击力{atk_scale:0%}的法术伤害" => {
                effect = Some(Effect::Arts)
            }
            "攻击对目标造成两次相当于攻击力{atk_scale:0%}的物理伤害" => {
                times = 2;
                effect = Some(Effect::Physical);
            }
            "攻击额外攻击一个目标" | "攻击额外攻击1个目标"
                if extra == "造成相当于攻击力{atk_scale:0%}的物理伤害" =>
            {
                targets = 2;
                effect = Some(Effect::Physical);
                extra = "";
            }
            "攻击额外攻击一个目标并造成相当于攻击力{atk_scale:0%}的法术伤害" =>
            {
                targets = 2;
                effect = Some(Effect::Arts);
            }
            "攻击对攻击范围内最多{max_target}名敌人造成攻击力{atk_scale:0%}的法术伤害" =>
            {
                targets = bounded_integer(vars.remove("max_target")?, 16)? as u8;
                effect = Some(Effect::Arts);
            }
            "攻击使用刀鞘砸向敌人"
                if extra == "造成相当于攻击力{atk_scale:0%}的物理伤害，令命中目标晕眩{stun}秒" =>
            {
                stun = frames(vars.remove("stun")?).ok()?;
                effect = Some(Effect::Physical);
                extra = "";
            }
            "攻击的爆炸范围扩大" | "攻击溅射范围扩大" => {
                effect = Some(match extra {
                    "造成相当于攻击力{atk_scale:0%}的物理伤害" => Effect::Physical,
                    "造成相当于攻击力{atk_scale:0%}的法术伤害" => Effect::Arts,
                    _ => return None,
                });
                missing.push("expanded_splash");
                extra = "";
            }
            "攻击的攻击力提高至{atk_scale:0%}且溅射范围扩大" => {
                missing.push("expanded_splash")
            }
            "攻击的攻击力提升至{atk_scale:0%}（有{peacok_s_1[crit].prob:0%}的概率变为{atk_scale_fake:0%}）" =>
            {
                missing.push("critical_hit");
            }
            "攻击使敌人陷入沉睡{sleep}秒"
                if extra == "并造成相当于攻击力{atk_scale:0%}的物理伤害" =>
            {
                effect = Some(Effect::Physical);
                missing.push("sleep");
                extra = "";
            }
            "攻击会将目标中等力度地拖拽至面前"
            | "攻击会将目标较大力地拖拽至面前"
            | "攻击会将目标较大力度地拖拽至面前"
            | "攻击会把目标中等力度地牵引至面前"
            | "攻击会把敌人较大力地牵引至面前"
            | "攻击会把目标往攻击方向中等力度地推开"
            | "攻击会把目标往攻击方向较大力地推开" => {
                effect = Some(match extra {
                    "并对其造成相当于攻击力{atk_scale:0%}的物理伤害"
                    | "并造成相当于攻击力{atk_scale:0%}的物理伤害" => {
                        Effect::Physical
                    }
                    "并对其造成相当于攻击力{atk_scale:0%}的法术伤害" => {
                        Effect::Arts
                    }
                    "并对其造成相当于攻击力{atk_scale:0%}的物理伤害并使其停顿{sluggish}秒" =>
                    {
                        sluggish = frames(vars.remove("sluggish")?).ok()?;
                        Effect::Physical
                    }
                    "造成相当于攻击力{atk_scale:0%}的物理伤害并令其晕眩{stun}秒" =>
                    {
                        stun = frames(vars.remove("stun")?).ok()?;
                        Effect::Physical
                    }
                    _ => return None,
                });
                missing.push("displacement");
                extra = "";
            }
            "攻击会为周围血量不足一半的一名友方单位恢复相当于攻击力{heal_scale:0%}的生命"
            | "攻击改为周围的一名友方单位恢复相当于攻击力{heal_scale:0%}的生命"
            | "攻击会恢复附近一名友方角色相当于古米攻击力{heal_scale:0%}的生命值" => {
                use_range = true;
                effect = Some(Effect::Heal);
                scale_key = "heal_scale";
                heal_below = Some(if primary.contains("血量不足一半") {0.5} else {1.});
            }
            "治疗可以恢复相当于攻击力{heal_scale:0%}的生命"
            | "治疗时的治疗量提升至攻击力的{heal_scale:0%}"
            | "治疗的治疗量和元素损伤回复量提升至{heal_scale:0%}" => {
                scale_key = "heal_scale";
                effect = Some(Effect::Heal);
                if primary.contains("元素损伤") {
                    missing.push("elemental_recovery");
                }
            }
            "攻击使目标{bleed_duration}秒内每秒受到相当于伊内丝攻击力{bleed_atk_scale:0%}的法术伤害（不叠加）"
            | "攻击额外造成攻击力{extra_damage_ratio:0%}的法术伤害"
                if extra == "并获得{cost}点部署费用" =>
            {
                scale_key = "";
                missing.push(if primary.contains("每秒") {
                    "damage_over_time"
                } else {
                    "additional_arts"
                });
            }
            _ if primary.starts_with(
                "攻击造成相当于攻击力{atk_scale:0%}的法术伤害并附带{ep_damage_ratio:0%}",
            ) || primary.starts_with(
                "攻击造成攻击力{atk_scale:0%}的法术伤害并附带伤害{ep_damage_ratio:0%}",
            ) =>
            {
                effect = Some(Effect::Arts);
                missing.push("elemental");
            }
            "攻击的攻击力提高至{atk_scale:0%}并造成相当于物理伤害{ep_damage_ratio:0%}的侵蚀损伤" =>
            {
                missing.push("elemental");
            }
            _ => return None,
        }
        let mut residual = false;
        match extra {
            "" => {}
            "并连续攻击两次" | "且额外攻击一次" => times = 2,
            "并连续攻击三次" => times = 3,
            "额外攻击一个目标"
            | "并额外攻击一个敌人"
            | "并额外治疗一名单位"
            | "并额外治疗一个目标" => targets = 2,
            "并同时攻击{max_target}个敌人" => {
                targets = bounded_integer(vars.remove("max_target")?, 16)? as u8
            }
            "同时攻击{max_target}个目标且分别最多在{chain.max_target}个敌人间跳跃" =>
            {
                targets = bounded_integer(vars.remove("max_target")?, 16)? as u8;
                missing.push("chain");
            }
            "额外治疗一名单位（优先选择处于异常状态中的单位）并使其获得抵抗，持续{status_resistance[limit]}秒" =>
            {
                targets = 2;
                missing.extend(["target_priority", "resistance"]);
            }
            "并获得{cost}点部署费用" => {
                dp = bounded_integer(vars.remove("cost")?, 99)? as i32
            }
            "并额外回复自身{value}生命值" => {
                self_heal = bounded_integer(vars.remove("value")?, 100_000)? as i32
            }
            "并回复自身{hp_ratio:0%}的生命" => self_heal_ratio = vars.remove("hp_ratio")?,
            "并使目标停顿{sluggish:0.0}秒" | "并稍微延长特性的停顿持续时间" => {
                sluggish = frames(vars.remove("sluggish")?).ok()?;
            }
            "将目标朝攻击方向以小力度推开并造成1秒停顿" => {
                sluggish = frames(vars.remove("sluggish")?).ok()?;
                missing.push("displacement");
            }
            "如果将目标击倒则立即恢复所有技力" => missing.push("sp_on_kill"),
            "并且不会因特性效果而降低" => missing.push("ignore_distance_penalty"),
            _ => residual = true,
        }
        let scale = if scale_key.is_empty() {
            1.
        } else {
            vars.remove(scale_key)?
        };
        if !(0.1..=10.).contains(&scale)
            || !(0. ..=1.).contains(&self_heal_ratio)
            || (scale == 1.
                && times == 1
                && targets == 1
                && !all_targets
                && heal_below.is_none()
                && dp == 0
                && self_heal == 0
                && self_heal_ratio == 0.
                && sluggish == 0
                && stun == 0)
        {
            return None;
        }
        if targets == 2 && vars.get("max_target") == Some(&2.) {
            vars.remove("max_target");
        }
        let range = if use_range {
            Some(range?.offsets(false).ok()?)
        } else {
            if range.is_some() {
                missing.push("secondary_range");
            }
            None
        };
        if residual {
            unsupported(id, extra, "additional_strike_effect", gaps);
        }
        if !residual && missing.is_empty() && !vars.is_empty() {
            for key in vars.keys() {
                gaps.push(format!("skill:{id}:unmodeled_parameter:{key}"));
            }
        }
        gaps.extend(missing.into_iter().map(|why| format!("skill:{id}:{why}")));
        Some(Skill::Strike {
            id: id.into(),
            initial: self.initial,
            required: self.required,
            max_charges: self.max_charges,
            time_charge: self.time_charge,
            hurt_charge: self.hurt_charge,
            range,
            all_targets,
            heal_below,
            charge_frames: if self.time_charge {
                self.required * FPS
            } else {
                0
            },
            effect,
            sluggish,
            stun,
            scale,
            times,
            targets,
            dp,
            self_heal_ratio,
            self_heal,
        })
    }
}

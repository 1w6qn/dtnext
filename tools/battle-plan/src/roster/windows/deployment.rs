use super::*;

impl Window<'_> {
    pub(in crate::roster) fn deployment(
        mut self,
        text: &str,
        mut vars: BTreeMap<&str, f32>,
        gaps: &mut Vec<String>,
    ) -> Option<Skill> {
        let mut missing = Vec::new();
        let body = if (0.1..=600.).contains(&self.duration) {
            match text {
                "攻击速度+{attack_speed}，攻击变为二连击，且技能期间对同一目标的第三次攻击变为六连击"
                | "攻击力+{atk:0%}，防御力+{def:0%}，阻挡数+{block_cnt}，同时攻击阻挡的所有敌人"
                | "攻击速度+{attack_speed}，天赋提供的庇护效果提升至{talent_scale}倍，每次治疗使目标在{attack@buff_duration}秒内攻击力+{attack@atk:0%}、每秒流失{attack@hp_ratio:0%}最大生命值（不可叠加）" => {
                    text
                }
                _ => {
                    let text = if let Some(active) =
                        text.strip_prefix("被动效果：部署不消耗部署位。，")
                    {
                        missing.push("deployment_limit");
                        active
                    } else {
                        text
                    };
                    let effect = text.strip_prefix("部署后")?.trim_start_matches('，');
                    if let Some(ongoing) = effect.strip_prefix("立即对周围所有敌人造成相当于攻击力{atk_scale:0%}的法术伤害，并使命中目标在{debuff_duration}秒内法术抗性-{-magic_resistance:0%}；") {
                        missing.extend(["instant_arts", "enemy_resistance_reduction"]);
                        ongoing
                    } else if let Some(ongoing) = effect.strip_prefix("立即流失{morgan_s_2.hp_ratio:0%}最大生命，并获得可吸收相当于最大生命{hp_ratio:0%}的屏障（该屏障会在{shield_duration}秒内持续衰减），") {
                        missing.extend(["hp_loss", "decaying_shield"]);
                        ongoing
                    } else {
                        effect
                    }
                }
            }
        } else if self.duration == -1. && text.starts_with("部署后") {
            let timed = text.strip_prefix("部署后")?;
            let active = if let Some(body) = timed.strip_prefix("{duration}秒内") {
                body
            } else if let Some(body) =
                timed.strip_prefix("立即流失{hp_ratio:0%}当前生命，并在{duration}秒内")
            {
                missing.push("hp_loss");
                body
            } else if let Some(body) = timed.strip_suffix("，持续{duration}秒") {
                body
            } else {
                return None;
            };
            self.duration = vars.remove("duration")?;
            if !(0.1..=600.).contains(&self.duration) {
                return None;
            }
            active
        } else if matches!(self.duration, -1. | 0.) {
            // 没有计时值的被动也可能是瞬发伤害或条件触发。仅这些明确常驻的条款持续到退场。
            match text {
                "防御力+{def:0%}，每次受到攻击时对目标造成相当于星熊攻击力{atk_scale:0%}的物理伤害"
                | "获得{prob:0%}的物理闪避"
                | "攻击力+{atk:0%}，防御力+{def:0%}"
                | "自身和拥有装置屏障的其他干员攻击力+{s1_atk:0%}，防御力+{s1_def:0%}"
                | "最大生命值+{max_hp:0%}，法术抗性+{magic_resistance}" => text,
                _ => return None,
            }
        } else {
            return None;
        };
        let skill = self.combination(body, vars, gaps)?;
        gaps.extend(
            missing
                .into_iter()
                .map(|reason| format!("skill:{}:{reason}", self.key)),
        );
        Some(skill)
    }
}

use super::*;

pub(super) struct Cast<const N: usize> {
    pub(super) initial: u32,
    pub(super) cooldown: u32,
    priority: i32,
    pub(super) values: [f32; N],
}

fn number(entry: Record<'_>) -> Option<f32> {
    let value = entry.f32("Value")?;
    (entry.nonempty_str("ValueStr").is_none() && value.is_finite()).then_some(value)
}

fn duration(seconds: f32) -> Option<u32> {
    frames(seconds).ok().filter(|&n| n > 0)
}

impl<'a> Definition<'a> {
    // 同名技能、天赋以最高生效层为准。同层重复时无法确定取值。
    pub(super) fn entry(&self, list: &str, key: &str, name: &str) -> Option<Record<'a>> {
        for layer in self.layers.iter().rev() {
            let mut rows = layer.records(list).filter(|v| v.str(key) == Some(name));
            if let Some(row) = rows.next() {
                return rows.next().is_none().then_some(row);
            }
        }
        None
    }

    pub(super) fn talent(&self, name: &str) -> Option<f32> {
        number(self.entry("TalentBlackboard", "Key", name)?)
    }

    pub(super) fn cast<const N: usize>(&self, name: &str, keys: [&str; N]) -> Option<Cast<N>> {
        let skill = self.entry("Skills", "PrefabKey", name)?;
        if skill.i64("SpCost")? != 0 || skill.list("Blackboard")?.len() != N {
            return None;
        }
        let mut values = [0.; N];
        for (key, slot) in keys.iter().zip(&mut values) {
            let item = skill
                .records("Blackboard")
                .find(|v| v.str("Key") == Some(*key))?;
            *slot = number(item)?;
        }
        Some(Cast {
            initial: frames(skill.f32("InitCooldown")?).ok()?,
            cooldown: duration(skill.f32("Cooldown")?)?,
            priority: skill.i64("Priority")?.try_into().ok()?,
            values,
        })
    }

    pub(super) fn bomb_run(&self) -> Option<BombRun> {
        let cast = self.cast("boomb", ["move_speed"])?;
        let [speed_scale] = cast.values;
        if speed_scale <= 1. || self.radius() <= 0. {
            return None;
        }
        Some(BombRun {
            initial: cast.initial,
            speed_scale,
        })
    }

    pub(super) fn silenceable(
        &self,
        text: &str,
        out: &mut Abilities,
        gaps: &mut BTreeSet<String>,
    ) -> Option<()> {
        match text {
            "周围的我方单位的攻击速度大幅度降低" => {
                // 场景挂件带有单位圆，按数据库攻击半径及黑板中相同的作用距离缩放。
                let radius = self.outer("RangeRadius")?.f32("MValue")?;
                let speed_ratio = self.talent("atkSpeedDown.attack_speed")?;
                if radius <= 0.
                    || self.talent("defup.range_radius") != Some(radius)
                    || !(-1.0..0.0).contains(&speed_ratio)
                {
                    return None;
                }
                out.frost = Some(Frost {
                    radius,
                    speed_ratio,
                });
                gaps.remove("talent_not_simulated:atkSpeedDown.attack_speed");
                gaps.remove("talent_not_simulated:defup.range_radius");
            }
            "<$ba.refraction>折射</>" => {
                let lower = "refracting.magic_resistance";
                let upper = "Refracting.magic_resistance";
                let (key, res) = match (self.talent(lower), self.talent(upper)) {
                    (Some(value), None) => (lower, value),
                    (None, Some(value)) => (upper, value),
                    _ => return None,
                };
                if !(1.0..=100.0).contains(&res) || res.fract() != 0. {
                    return None;
                }
                out.refraction = res as i32;
                gaps.remove(&format!("talent_not_simulated:{key}"));
            }
            _ => {
                let boom = self.physical_boom(text)?;
                out.boom = Some(boom);
                gaps.remove("talent_not_simulated:boom.atk_scale");
                if boom.cold > 0 {
                    gaps.remove("talent_not_simulated:boom.freeze");
                }
            }
        }
        Some(())
    }

    fn physical_boom(&self, text: &str) -> Option<Boom> {
        // PRTS 高能源石虫、冰爆源石虫及其 α 变体。黑板仅含倍率与寒冷时长；
        // 爆炸半径和一秒弹道延迟来自对应能力，不能泛用于其他 boom.* 词条。
        let (radius, cold) = match text {
            "死亡后对周围造成大量物理伤害" => (1.25, 0),
            "死亡时对周围我方单位造成物理伤害，并施加<$ba.cold>寒冷</>效果" => {
                (1.65, duration(self.talent("boom.freeze")?)?)
            }
            _ => return None,
        };
        if self
            .layers
            .iter()
            .flat_map(|r| r.records("TalentBlackboard"))
            .filter_map(|r| r.str("Key")?.strip_prefix("boom."))
            .any(|name| name != "atk_scale" && !(cold > 0 && name == "freeze"))
        {
            return None;
        }
        Some(Boom {
            delay: FPS,
            radius,
            scale: self.talent("boom.atk_scale").filter(|v| *v > 0.)?,
            cold,
        })
    }

    pub(super) fn special(
        &self,
        text: &str,
        single: bool,
        out: &mut Abilities,
        gaps: &mut BTreeSet<String>,
    ) -> Option<()> {
        match text {
            "<$ba.invisible>隐匿</>"
                if single
                    && self.layers.iter().all(|r| {
                        r.records("Skills").next().is_none()
                            && r.records("TalentBlackboard").next().is_none()
                    }) =>
            {
                out.invisible = true
            }
            "首次死亡后重生，重生后攻击力提升" => {
                let attack = self.talent("reborn.atk")?;
                if attack <= 0.
                    || self
                        .layers
                        .iter()
                        .flat_map(|r| r.records("TalentBlackboard"))
                        .filter_map(|r| r.str("Key")?.strip_prefix("reborn."))
                        .any(|name| !matches!(name, "atk" | "duration"))
                {
                    return None;
                }
                out.revive = Some(Revive {
                    duration: duration(self.talent("reborn.duration")?)?,
                    attack,
                });
                gaps.remove("talent_not_simulated:reborn.duration");
                gaps.remove("talent_not_simulated:reborn.atk");
                gaps.remove("boss_phases_not_simulated");
            }
            "常使用冰环法术，能对周围的我方单位造成大量法术伤害，并在数秒内降低击中目标的攻击速度" =>
            {
                let cast = self.cast(
                    "ArcticBlast",
                    ["duration", "attack_speed", "atk_scale", "range_radius"],
                )?;
                let [seconds, speed, scale, radius] = cast.values;
                if speed >= 0. || scale <= 0. || radius <= 0. {
                    return None;
                }
                out.blast = Some(Blast {
                    initial: cast.initial,
                    cooldown: cast.cooldown,
                    priority: cast.priority,
                    duration: duration(seconds)?,
                    speed,
                    scale,
                    radius,
                });
                gaps.remove("skill_not_simulated:ArcticBlast");
                gaps.insert("blast_timing_unverified".into());
            }
            "会使用法术冻结地面，使其永久无法被部署单位" => {
                let cast = self.cast("IceShield", ["max_cnt"])?;
                let [count] = cast.values;
                if count < 1. || count.fract() != 0. || count >= u32::MAX as f32 {
                    return None;
                }
                out.seal = Some(Seal {
                    initial: cast.initial,
                    cooldown: cast.cooldown,
                    priority: cast.priority,
                    max_count: count as u32,
                });
                gaps.remove("skill_not_simulated:IceShield");
                gaps.insert("seal_selection_unverified".into());
                gaps.insert("seal_timing_unverified".into());
                // PRTS 的两级描述均为 2 格，技能黑板可按等级覆盖。
                if count != 2. {
                    gaps.insert("seal_count_prts_conflict".into());
                }
            }
            _ => return None,
        }
        Some(())
    }
}

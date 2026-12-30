use super::{Definition, Package, Record, faction, frames};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EvadeTrigger {
    Unblocked,
    Spawn {
        duration: u32,
    },
    Hp {
        ratio: f32,
        duration: u32,
        repeat: bool,
    },
    WhileClear,
    WhileUnchained,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub(crate) struct Evade {
    pub probability: f32,
    pub physical: bool,
    pub arts: bool,
    pub silenceable: bool,
    pub trigger: EvadeTrigger,
}

impl Evade {
    pub(super) fn read(pkg: &Package, f: &Definition<'_>) -> Option<Self> {
        if !faction::verified_release(pkg) {
            return None;
        }
        let prefab = f.outer("PrefabKey")?.nonempty_str("MValue")?;
        let probability = f.talent("Evade.prob").filter(|v| (0.0..=1.0).contains(v))?;
        let duration = || frames(f.talent("Evade.duration")?).ok().filter(|&v| v > 0);
        let hp = |repeat| {
            Some(EvadeTrigger::Hp {
                ratio: f.talent("Evade.hp_ratio").filter(|&v| v > 0. && v < 1.)?,
                duration: duration()?,
                repeat,
            })
        };
        // 同名黑板分属不同的天赋和 buff_template_data 伤判节点。
        let trigger = match prefab {
            "enemy_1159_swfmob" | "enemy_1159_swfmob_2" => EvadeTrigger::Unblocked,
            "enemy_1258_durman" | "enemy_1258_durman_2" => EvadeTrigger::Spawn {
                duration: duration()?,
            },
            "enemy_1259_durwar" | "enemy_1259_durwar_2" | "enemy_5051_dqrwar" => hp(false)?,
            // acspider[evade-ticker] 在受伤和周期回调中逐档判断，产生 acspdier[evade]。
            "enemy_9035_acspider" | "enemy_9035_acspider_2" => hp(true)?,
            "enemy_1231_dsrunr" | "enemy_1231_dsrunr_2" | "enemy_1231_dsrunr_4" => {
                EvadeTrigger::WhileClear
            }
            "enemy_1419_mmcike" => EvadeTrigger::WhileUnchained,
            // 7073 的 Evade 仅挂在 Modes/Fly，不能用基础形态的活动时间代替。
            _ => return None,
        };
        Some(Self {
            probability,
            physical: true,
            arts: matches!(
                trigger,
                EvadeTrigger::WhileClear
                    | EvadeTrigger::WhileUnchained
                    | EvadeTrigger::Hp { repeat: true, .. }
            ),
            silenceable: matches!(
                trigger,
                EvadeTrigger::Spawn { .. } | EvadeTrigger::Hp { repeat: false, .. }
            ),
            trigger,
        })
    }

    pub(super) fn handles(self, key: &str) -> bool {
        match key {
            "Evade.prob" => true,
            "Evade.duration" => matches!(
                self.trigger,
                EvadeTrigger::Spawn { .. } | EvadeTrigger::Hp { .. }
            ),
            "Evade.hp_ratio" => matches!(self.trigger, EvadeTrigger::Hp { .. }),
            _ => false,
        }
    }

    pub(super) fn bind(self, gaps: &mut BTreeSet<String>, book: Option<Record<'_>>) {
        gaps.retain(|g| {
            !g.strip_prefix("talent_not_simulated:")
                .is_some_and(|key| self.handles(key))
        });
        if matches!(self.trigger, EvadeTrigger::WhileUnchained) {
            gaps.insert("evade_rope_contact_unverified".into());
        }
        let Some(book) = book else { return };
        for (index, entry) in book.record_positions("AbilityList") {
            let text = entry.str("Text").unwrap_or_default().trim_end_matches('。');
            let modeled = match (self.trigger, entry.i64("TextFormat"), text) {
                (EvadeTrigger::Unblocked, Some(0), "未被阻挡时有几率闪避物理攻击")
                | (EvadeTrigger::Spawn { .. }, Some(2), "初始拥有100%物理闪避，持续一段时间")
                | (
                    EvadeTrigger::Hp { repeat: false, .. },
                    Some(2),
                    "生命值首次降至一半以下后获得100%物理闪避，持续一段时间",
                )
                | (
                    EvadeTrigger::Hp { repeat: true, .. },
                    Some(0),
                    "每损失一定生命值时，进入伪装状态并获得物理和法术闪避",
                )
                | (
                    EvadeTrigger::WhileClear,
                    Some(2),
                    "获得物理与法术闪避（处于部分<$ba.debuff>异常状态</>时失效）",
                )
                | (EvadeTrigger::WhileUnchained, Some(0), "拥有物理与法术闪避") => true,
                (
                    EvadeTrigger::WhileClear,
                    Some(2),
                    "【定向进化】获得物理与法术闪避（处于部分<$ba.debuff>异常状态</>时失效）",
                ) => {
                    gaps.insert("evade_evolution_activation_unverified".into());
                    true
                }
                _ => false,
            };
            if modeled {
                gaps.remove(&format!("handbook_ability_not_simulated:{index}"));
            }
        }
    }
}

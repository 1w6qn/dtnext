use super::{Effect, Range, Record, Serialize, blackboard, talents::Passives};
use std::collections::BTreeMap;

pub(super) const TRAIT: &str =
    "受到致命伤时不撤退，切换成<替身>作战（替身阻挡数为0），持续20秒后自身再次替换<替身>";

#[derive(Clone, Debug, Serialize)]
pub struct Doll {
    pub duration: u32,
    pub effect: Effect,
    pub range: Vec<(i16, i16)>,
    pub air: bool,
    pub attack: f32,
    pub hp: f32,
    pub defense: f32,
    pub res: i32,
    pub regen_ratio: f32,
    pub damage_taken: f32,
    pub arrival_arts: f32,
    pub arrival_range: Vec<(i16, i16)>,
    pub hologram: Option<Hologram>,
    pub aura: Option<StandAura>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Hologram {
    pub reveal: u32,
    pub weak: u32,
    pub damage_scale: f32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct StandAura {
    pub slow: f32,
    pub arts: f32,
    pub period: f32,
    pub first: f32,
}

// 精零时第一天赋可能尚未解锁。首档描述仅用于识别模式，数值始终取当前养成的生效配置。
fn base_talent(row: Record<'_>) -> Option<&str> {
    row.records("Talents")
        .next()?
        .records("Candidates")
        .next()?
        .nonempty_str("Description")
}

pub(crate) fn hologram(row: Record<'_>) -> bool {
    base_talent(row).is_some_and(|text| text.starts_with("部署时原地释放全息幻影，该幻影不会攻击"))
}

pub(super) fn load(
    row: Record<'_>,
    passives: &Passives<'_>,
    ranges: &BTreeMap<String, Range>,
    gaps: &mut Vec<String>,
) -> Option<Doll> {
    let base = base_talent(row)?;
    if base.contains("作战能力随技能选择而改变") {
        // makoto_tr 依技能槽和当前模式选择四条路径。第三技能还能在替身之间转移剩余时间。
        gaps.push("talent:dollkeeper:skill_dependent_substitute".into());
        return None;
    }
    let data = passives.trait_data?;
    let mut vars = blackboard(data)?;
    let duration = crate::stage::frames(vars.remove("duration")?).ok()?;
    if duration == 0 {
        return None;
    }
    let talent = passives.doll_talent;
    let mut values = match talent {
        Some(t) if t.str("PrefabKey") == Some("1") => blackboard(t)?,
        Some(_) => return None,
        None => BTreeMap::new(),
    };
    let range = talent
        .and_then(|c| c.nonempty_str("RangeId"))
        .or_else(|| data.nonempty_str("RangeId"));
    let offsets = |id: &str| ranges.get(id)?.offsets(false).ok();
    let mut doll = Doll {
        duration,
        effect: Effect::Physical,
        air: false,
        range: Vec::new(),
        attack: vars.remove("atk").unwrap_or_default(),
        hp: vars.remove("max_hp").unwrap_or_default(),
        defense: 0.,
        res: 0,
        regen_ratio: 0.,
        damage_taken: 1.,
        arrival_arts: 0.,
        arrival_range: Vec::new(),
        hologram: None,
        aura: None,
    };
    if base.starts_with("<替身>每秒回复") {
        doll.range = offsets(range?)?;
        if talent.is_some() {
            doll.regen_ratio = values.remove("hp_recovery_per_sec_by_max_hp_ratio")?;
            let res = values.remove("magic_resistance").unwrap_or_default();
            if res.fract() != 0. || !(0. ..=1.).contains(&doll.regen_ratio) {
                return None;
            }
            doll.res = res as i32;
        }
    } else if base.starts_with("<替身>攻击造成法术伤害") {
        doll.range = offsets(range?)?;
        doll.effect = Effect::Arts;
        doll.air = true;
        let reduction = values.remove("damage_resistance")?;
        if !(0. ..=1.).contains(&reduction) {
            return None;
        }
        doll.damage_taken = 1. - reduction;
    } else if base.starts_with("<替身>出现时对其周围8格内所有敌方单位造成") {
        doll.range = offsets(range?)?;
        doll.air = true;
        // kazema_standin[damage] 使用独立的 WALK_ONLY 选择器，不跟随普攻的对空能力。
        doll.arrival_range = offsets("x-4")?;
        doll.arrival_arts = values.remove("damage_scale")?;
        if doll.arrival_arts <= 0. {
            return None;
        }
    } else if base.starts_with("<替身>使周围敌人移动速度-") {
        doll.effect = Effect::None;
        doll.range = offsets(range?)?;
        let slow = values.remove("move_speed")?;
        let arts = values.remove("atk_scale")?;
        if !(-1. ..0.).contains(&slow) || arts <= 0. {
            return None;
        }
        // ghost2_t_1[stand] 对每位进入范围的地面敌人单独计时，离开即移除。
        doll.aura = Some(StandAura {
            slow,
            arts,
            period: 1.,
            first: 0.9,
        });
    } else if hologram(row) {
        let reveal = crate::stage::frames(values.remove("duration")?).ok()?;
        let weak = crate::stage::frames(values.remove("weak[limit]")?).ok()?;
        let damage_scale = values.remove("damage_scale")?;
        if reveal == 0 || damage_scale < 1. || (weak == 0) != (damage_scale == 1.) {
            return None;
        }
        doll.hologram = Some(Hologram {
            reveal,
            weak,
            damage_scale,
        });
        doll.range = offsets(range?)?;
        doll.air = true;
        // 本体的 iana_t_1 并未挂载阻挡属性。切换时另有独立的零阻挡效果。
        if values.remove("block_cnt").is_some() {
            gaps.push("talent:dollkeeper:hologram_block_modifier_unverified".into());
        }
    } else if base.contains("；<替身>不攻击，防御力+") {
        doll.effect = Effect::None;
        doll.defense = values.remove("def")?;
        gaps.push("talent:dollkeeper:convert_damage_to_necrosis".into());
        values.remove("damage_resistance");
        values.remove("dark_damage_mul_factor");
        if values.remove("prob").is_some_and(|p| p > 0.) {
            gaps.push("talent:dollkeeper:allies_shorten_duration".into());
        }
        values.remove("delta_time");
    } else {
        return None;
    }
    for mut fields in [vars, values] {
        if range.is_some() && fields.get("talent_override_rangeid_flag") == Some(&1.) {
            fields.remove("talent_override_rangeid_flag");
        }
        gaps.extend(fields.keys().map(|key| format!("trait:dollkeeper:{key}")));
    }
    Some(doll)
}

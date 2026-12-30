use super::{
    FPS, Record, Skill, blackboard, description, skills::bounded_integer, windows::Window,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Hunter {
    pub capacity: u8,
    pub scale: f32,
    pub reload: f32,
    pub extra_empty: u8,
    pub window: Option<HunterWindow>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct HunterWindow {
    pub reload_delta: f32,
    pub fill_on_start: bool,
    pub bind: u32,
    pub kill_sp: u32,
}

pub(super) fn load(row: Record<'_>, base_attack_time: f32) -> Option<Hunter> {
    if row.nonempty_str("PrefabKey") != Some("-1") || row.nonempty_str("RangeId").is_some() {
        return None;
    }
    let mut board = blackboard(row)?;
    let capacity = bounded_integer(board.remove("value")?, u8::MAX.into())? as u8;
    let scale = board.remove("atk_scale").filter(|v| *v > 1.)?;
    let text = description(row.str("OverrideDescripton").unwrap_or_default());
    let extra = description(row.str("AdditionalDescription").unwrap_or_default());
    let extra_empty = if text.is_empty() {
        let add = bounded_integer(board.remove("extra_add")?, capacity.into())? as u8;
        (extra == format!("子弹数量为空时下次装填额外加装{add}发子弹")).then_some(add)?
    } else {
        let (ratio, suffix) = text
            .strip_prefix("攻击时需要消耗子弹且攻击力提升至")?
            .split_once("，不攻击时会缓慢地装填子弹（最多{value}发")?;
        if !extra.is_empty()
            || (ratio != "{atk_scale:0%}" && ratio != format!("{:.0}%", scale * 100.))
            || !matches!(suffix, "）" | "，精英1后更新）" | "，精英2后更新）")
        {
            return None;
        }
        0
    };
    board.is_empty().then_some(Hunter {
        capacity,
        scale,
        reload: base_attack_time,
        extra_empty,
        window: None,
    })
}

// 弹匣独立于技能持续时间，装填间隔增减不写入普通攻击间隔。
pub(super) fn window(
    data: Window<'_>,
    text: &str,
    mut vars: BTreeMap<&str, f32>,
    gaps: &mut Vec<String>,
) -> Option<(Skill, HunterWindow)> {
    if data.automatic
        || data.ammo
        || data.on_deploy
        || data.charge_kind.is_some()
        || !(0.1..=600.).contains(&data.duration)
    {
        return None;
    }
    let mut spec = HunterWindow {
        reload_delta: vars.remove("reload_interval")?,
        fill_on_start: false,
        bind: 0,
        kill_sp: 0,
    };
    let mut attack = 0.;
    let mut attack_scale = 1.;
    let mut sluggish = 0;
    let range = match text {
        "装填间隔增大，攻击力+{atk:0%}，攻击使目标停顿{attack@sluggish}秒"
            if data.range.is_none() && spec.reload_delta > 0. =>
        {
            attack = vars.remove("atk").filter(|&n| n > 0.)?;
            sluggish = crate::stage::frames(vars.remove("attack@sluggish")?)
                .ok()
                .filter(|&n| n > 0)?;
            None
        }
        "立即停止攻击直至子弹装满，装填间隔大幅缩短，攻击范围扩大，攻击造成相当于攻击力{attack@atk_scale:0%}的物理伤害并使目标束缚{attack@unmove_duration}秒，技能期间若击倒敌人，技能结束时获得{sp}点技力"
            if spec.reload_delta < 0. =>
        {
            spec.fill_on_start = true;
            spec.bind = crate::stage::frames(vars.remove("attack@unmove_duration")?)
                .ok()
                .filter(|&n| n > 0)?;
            spec.kill_sp = bounded_integer(vars.remove("sp")?, data.charge / FPS)? * FPS;
            attack_scale = vars.remove("attack@atk_scale").filter(|&n| n > 0.)?;
            Some(data.range?.offsets(false).ok()?)
        }
        _ => return None,
    };
    if !vars.is_empty() || data.base_attack_time + spec.reload_delta <= 0. {
        return None;
    }
    let duration = crate::stage::frames(data.duration).ok()?;
    if spec.fill_on_start {
        gaps.push(format!("skill:{}:begin_effect_timing", data.key));
    }
    let skill = Skill::Window {
        id: data.key.into(),
        first: data.first,
        charge: data.charge,
        duration,
        automatic: false,
        on_deploy: false,
        charge_kind: None,
        range,
        ammo: None,
        shadow: None,
        execute_scale: None,
        execute_damage: 0,
        can_stop: false,
        attack,
        attack_scale,
        defense: 0.,
        speed: 0.,
        attack_time: 0.,
        dp: 0,
        dp_per_attack: 0,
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
        camouflage: false,
        physical_dodge: 0.,
        arts_dodge: 0.,
        forward_extend: 0,
        sluggish,
        targets: None,
        times: None,
        effect: None,
        near_all: false,
    };
    Some((skill, spec))
}

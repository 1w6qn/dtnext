use super::{blackboard, description, skills::bounded_integer, talents};
use crate::stage::frames;
use anyhow::{Context, Result, ensure};
use dtnext_data::Record;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct Specialty {
    pub arts_heal_ratio: f32,
    pub shelter: Option<(f32, i32)>,
    pub active_shelter: Option<(f32, i32)>,
    pub fortress_melee: bool,
    pub blocked_scale: Option<f32>,
    pub no_attack: bool,
    pub liberation: Option<(u32, f32)>,
    pub initial_liberation: f32,
    pub storage: Option<u8>,
    pub stored_speed: f32,
    pub chain: Option<Chain>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Chain {
    pub targets: u8,
    pub scale: f32,
    pub sluggish: u32,
}

type Parameters<'a> = BTreeMap<&'a str, f32>;

#[derive(Clone, Copy, Debug)]
pub(super) enum Module {
    InitialAttack(f32),
    StoredSpeed(f32),
    Healing(Chain),
}

pub(super) fn module(kind: &str, display: Record<'_>, candidate: Record<'_>) -> Option<Module> {
    if candidate.nonempty_str("TokenKey").is_some()
        || candidate.nonempty_str("RangeId").is_some()
        || display.nonempty_str("RangeId").is_some()
    {
        return None;
    }
    let extra = description(display.str("AdditionalDescription").unwrap_or_default());
    let replacement = description(display.str("OverrideDescripton").unwrap_or_default());
    let shown = blackboard(display)?;
    let mut vars = blackboard(candidate)?;
    if !shown.is_empty() && shown != vars {
        return None;
    }
    let hidden = candidate.bool("IsHideTalent").unwrap_or_default();
    let result = match (kind, candidate.nonempty_str("PrefabKey")?, hidden) {
        ("librator", "10_root", true) => {
            let initial = vars.remove("init_atk")?;
            if initial <= 0.
                || extra != format!("部署后获得+{:.0}%加成", initial * 100.)
                || replacement
                    != "通常不攻击且阻挡数为0，技能未开启时40秒内攻击力逐渐提升至最高+200%且技能结束时重置攻击力"
            {
                return None;
            }
            Module::InitialAttack(initial)
        }
        ("mystic", "10" | "10_root", true) if replacement.is_empty() => {
            let speed = vars.remove("attack_speed")?;
            if speed <= 0. || extra != format!("拥有已储存的攻击能量时，攻击速度+{speed}")
            {
                return None;
            }
            Module::StoredSpeed(speed)
        }
        ("chainhealer", "10_root", false) if extra.is_empty() && shown == vars => {
            Module::Healing(healer_chain(&replacement, &mut vars)?)
        }
        _ => return None,
    };
    vars.is_empty().then_some(result)
}

fn targets(value: f32) -> Option<u8> {
    bounded_integer(value, u8::MAX.into()).map(|n| n as u8)
}

fn caster_chain(text: &str, replacement: &str, vars: &mut Parameters<'_>) -> Option<Chain> {
    if text != "攻击造成法术伤害，且会在3个敌人间跳跃，每次跳跃伤害降低15%并造成短暂停顿"
    {
        return None;
    }
    let body = replacement.strip_prefix("攻击造成法术伤害，且会在")?;
    let (field, clause) = body.split_once("个敌人间跳跃，每次跳跃伤害")?;
    let count = match field {
        "{attack@max_target}" => vars.remove("attack@max_target")?,
        "{attack@chain.max_target}" => vars.remove("attack@chain.max_target")?,
        _ => return None,
    };
    let targets = targets(count)?;
    let delay = vars.remove("attack@sluggish")?;
    let sluggish = frames(delay).ok()?;
    if sluggish == 0 {
        return None;
    }
    let scale = match clause {
        "降低15%并造成短暂停顿" | "降低15%并造成短暂停顿（精英2后更新）" =>
        {
            // 基础特性只把衰减率写在文案中，升级候选的目标数则以当前黑板为准。
            0.85
        }
        "降低{value:0%}并造成一定时间停顿" => {
            let scale = vars.remove("attack@chain.atk_scale")?;
            let loss = vars.remove("value")?;
            if !(0.0..1.).contains(&loss) || (scale + loss - 1.).abs() > f32::EPSILON {
                return None;
            }
            scale
        }
        "不再降低并造成短暂的停顿" if vars.remove("attack@chain.atk_scale")? == 1. => {
            1.
        }
        _ => return None,
    };
    for (name, value) in [
        ("skill@sluggish", delay),
        ("skill@chain.atk_scale", scale),
        ("skill@pasngr_s_1.chain.atk_scale", scale),
    ] {
        if vars.get(name) == Some(&value) {
            vars.remove(name);
        }
    }
    Some(Chain {
        targets,
        scale,
        sluggish,
    })
}

fn healer_chain(text: &str, vars: &mut Parameters<'_>) -> Option<Chain> {
    let count = vars.remove("attack@chain.max_target")?;
    let targets = targets(count)?;
    let scale = vars.remove("attack@chain.atk_scale")?;
    if !(0.0..=1.).contains(&scale)
        || text
            != format!(
                "恢复友方单位生命，且会在{targets}个友方单位间跳跃，每次跳跃治疗量降低{:.0}%",
                (1. - scale) * 100.
            )
    {
        return None;
    }
    for (name, value) in [("chain.max_target", count), ("chain.atk_scale", scale)] {
        if vars.get(name) == Some(&value) {
            vars.remove(name);
        }
    }
    Some(Chain {
        targets,
        scale,
        sluggish: 0,
    })
}

fn liberation(text: &str, replacement: &str, vars: &mut Parameters<'_>) -> Option<(u32, f32)> {
    if text
        != "通常不攻击且阻挡数为0，技能未开启时{max_stack_cnt}秒内攻击力逐渐提升至+{atk:0%}，技能结束时重置攻击力"
        || replacement
            != "通常不攻击且阻挡数为0，技能未开启时{max_stack_cnt}秒内攻击力逐渐提升至最高+{atk:0%}且技能结束时重置攻击力"
    {
        return None;
    }
    let seconds = vars.remove("max_stack_cnt")?;
    let attack = vars.remove("atk")?;
    if seconds < 1. || seconds.fract() != 0. || attack <= 0. {
        return None;
    }
    for key in ["mid_stack_cnt", "half_cnt_for_fx"] {
        if vars.get(key) == Some(&(seconds * 0.5)) {
            vars.remove(key);
        }
    }
    Some((frames(seconds).ok()?, attack))
}

fn capacity(
    text: &str,
    replacement: &str,
    vars: &mut Parameters<'_>,
    gaps: &mut Vec<String>,
) -> Result<Option<u8>> {
    let label = |count| {
        format!(
            "攻击造成法术伤害，在找不到攻击目标时可以将攻击能量储存起来之后一齐发射（最多{count}个）"
        )
    };
    let count = vars
        .remove("times")
        .and_then(targets)
        .context("unsupported_archetype:mystic:capacity")?;
    if let Some(merge) = vars.remove("merge_cnt") {
        // 合成后的转置能量有独立的威力和索敌条件，不能当成九次普通蓄能。
        gaps.push("trait:mystic:merged_energy".into());
        gaps.push(format!("trait:mystic:merge:{merge}/{count}"));
        return Ok(None);
    }
    ensure!(
        text == label(3) && (replacement.is_empty() && count == 3 || replacement == label(count)),
        "unsupported_archetype:mystic:trait"
    );
    if vars.get("times_2") == Some(&0.) {
        vars.remove("times_2");
    }
    Ok(Some(count))
}

fn shelter(defense: Option<f32>, resistance: Option<f32>) -> Option<(f32, i32)> {
    let (defense, resistance) = (defense?, resistance?);
    (defense >= 0. && resistance.fract() == 0. && (0.0..i32::MAX as f32).contains(&resistance))
        .then_some((defense, resistance as i32))
}

pub(super) fn load(
    kind: &str,
    text: &str,
    passive: &talents::Passives<'_>,
    gaps: &mut Vec<String>,
) -> Result<Specialty> {
    let mut result = Specialty::default();
    if kind == "executor" && text == "不进行攻击，且不受部署数量限制，但再部署时间极长"
    {
        result.no_attack = true;
        return Ok(result);
    }
    if !matches!(
        kind,
        "incantationmedic"
            | "phalanx"
            | "fortress"
            | "librator"
            | "mystic"
            | "chain"
            | "chainhealer"
    ) {
        return Ok(result);
    }
    let data = passive.trait_data;
    let mut vars = match data {
        Some(row) => blackboard(row)
            .with_context(|| format!("unsupported_archetype:{kind}:trait_parameters"))?,
        None => Default::default(),
    };
    let field = |key| description(data.and_then(|row| row.str(key)).unwrap_or_default());
    let replacement = field("OverrideDescripton");
    let extra = field("AdditionalDescription");
    if data.and_then(|row| row.nonempty_str("RangeId")).is_some() {
        gaps.push(format!("trait:{kind}:range_override"));
    }
    match kind {
        "librator" => {
            result.liberation = Some(
                liberation(text, &replacement, &mut vars)
                    .context("unsupported_archetype:librator:trait")?,
            );
        }
        "mystic" => {
            result.storage = capacity(text, &replacement, &mut vars, gaps)?;
        }
        "chain" => {
            result.chain = Some(
                caster_chain(text, &replacement, &mut vars)
                    .context("unsupported_archetype:chain:trait")?,
            );
        }
        "chainhealer" => {
            ensure!(
                text == "恢复友方单位生命，且会在3个友方单位间跳跃，每次跳跃治疗量降低25%",
                "unsupported_archetype:chainhealer:trait"
            );
            result.chain = Some(
                healer_chain(&replacement, &mut vars)
                    .context("unsupported_archetype:chainhealer:trait")?,
            );
        }
        "incantationmedic" => {
            ensure!(
                talents::pattern(text)
                    == "攻击造成法术伤害，攻击敌人时为攻击范围内一名友方干员治疗相当于#%伤害的生命值"
                    && matches!(
                        replacement.as_str(),
                        "" | "攻击造成法术伤害，攻击敌人时为攻击范围内一名友方干员治疗相当于{scale:0%}伤害的生命值"
                    ),
                "unsupported_archetype:incantationmedic:trait"
            );
            result.arts_heal_ratio = vars
                .remove("scale")
                .filter(|&v| v > 0.)
                .context("unsupported_archetype:incantationmedic:scale")?;
        }
        "phalanx" => {
            ensure!(
                text == "通常时不攻击且防御力和法术抗性大幅度提升，技能开启时攻击造成群体法术伤害",
                "unsupported_archetype:phalanx:trait"
            );
            result.shelter = Some(
                shelter(vars.remove("def"), vars.remove("magic_resistance"))
                    .context("unsupported_archetype:phalanx:shelter")?,
            );
            match replacement.as_str() {
                "" => {}
                "通常时不攻击且防御力和法术抗性更大幅度提升，技能开启时保留部分效果且攻击造成群体法术伤害" =>
                {
                    // 模组的常态值和技能期保留值各自独立。按同一 [buff] 分组读取，不能混入生命上限等其他条款。
                    let mut scopes = vars
                        .keys()
                        .copied()
                        .filter_map(|key| key.strip_suffix("[buff].def"));
                    if let Some(scope) = scopes.next()
                        && scopes.next().is_none()
                    {
                        result.active_shelter = shelter(
                            vars.remove(format!("{scope}[buff].def").as_str()),
                            vars.remove(format!("{scope}[buff].magic_resistance").as_str()),
                        );
                    }
                    if result.active_shelter.is_none() {
                        gaps.push("trait:phalanx:active_shelter".into());
                    }
                }
                _ => gaps.push("trait:phalanx:override".into()),
            }
        }
        "fortress" => {
            ensure!(
                text == "不阻挡敌人时优先远程群体物理攻击",
                "unsupported_archetype:fortress:trait"
            );
            // 近战对象由本单位的阻挡关系确定。表中只有远程炮击范围，没有额外的近战格。
            result.fortress_melee = true;
            if !replacement.is_empty() {
                gaps.push("trait:fortress:override".into());
            }
            if extra == "攻击被阻挡的敌人时攻击力提升至{atk_scale:0%}" {
                result.blocked_scale = vars.remove("atk_scale").filter(|&v| v >= 1.);
                if result.blocked_scale.is_none() {
                    gaps.push("trait:fortress:blocked_scale".into());
                }
            } else if !extra.is_empty() {
                gaps.push("trait:fortress:additional_effect".into());
            }
        }
        _ => unreachable!(),
    }
    match passive.specialty_module {
        Some(Module::InitialAttack(value))
            if result.liberation.is_some_and(|(_, max)| value <= max) =>
        {
            result.initial_liberation = value;
        }
        Some(Module::StoredSpeed(value)) if kind == "mystic" => {
            result.stored_speed = value;
            if result.storage.is_none() {
                gaps.push("trait:mystic:stored_speed_requires_merged_energy".into());
            }
        }
        Some(Module::Healing(chain)) if kind == "chainhealer" => result.chain = Some(chain),
        Some(_) => gaps.push(format!("trait:{kind}:module_mismatch")),
        None => {}
    }
    if kind != "fortress" && !extra.is_empty() {
        gaps.push(format!("trait:{kind}:additional_effect"));
    }
    for field in vars.into_keys() {
        gaps.push(format!("trait:{kind}:{field}"));
    }
    Ok(result)
}

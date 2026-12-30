use super::{array, int, n, resolve, s, table, unlocked, Member};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenTrigger {
    Deploy,
    Skill,
    Hit,
}

pub(crate) struct Summon {
    pub units: Vec<usize>,
    pub deploy: bool,
    pub first_hit: bool,
    pub skill: Option<TokenTrigger>,
    pub count: usize,
    pub adjacent: bool,
    pub keep: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Token {
    pub owner: Option<usize>,
    pub automatic: bool,
    pub lifetime: f64,
    pub barrier: bool,
    pub untargetable: bool,
    pub inherit_range: bool,
    pub healer: bool,
    pub trap: bool,
    pub appear: bool,
    pub blocked_def_down: f64,
    pub linked: bool,
    pub death_stun: f64,
    pub death_damage: f64,
}

fn has_link(member: &Member, key: &str) -> bool {
    member.token.is_none() && (member.skill.token == key || member.talents.tokens.contains(&key))
}

pub(crate) fn append_token(
    roster: &mut Vec<Member>,
    key: &str,
    host: Option<usize>,
) -> Result<usize> {
    let definition = &table("character_table")?[key];
    ensure!(
        matches!(s(&definition["profession"]), "TOKEN" | "TRAP"),
        "{key} 缺少召唤物面板"
    );
    let owner = host.or_else(|| roster.iter().position(|member| has_link(member, key)));
    let parent = owner.map(|id| &roster[id]);
    let phases = array(&definition["phases"]);
    ensure!(!phases.is_empty(), "{key} 没有可用的属性阶段");
    let phase = parent.map_or(0, |m| m.phase as usize).min(phases.len() - 1);
    let level = parent
        .map_or(1, |m| m.level)
        .min(int(&phases[phase]["maxLevel"]).max(1));
    let rank = parent.map_or(1, |m| m.skill.rank);
    let skills = array(&definition["skills"]);
    let skill = parent
        .map_or(0, |m| m.skill.index)
        .min(skills.len().saturating_sub(1));
    let raw = json!({"phase":phase, "level":level, "skillIndex":skill, "skillLevel":rank});
    // 同一张召唤卡重复放置时，录像可能复用 uniqueId。每次部署都分配独立的战场实例。
    let instance = roster
        .iter()
        .map(|m| m.inst)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .context("召唤物编号溢出")?;
    let mut member = resolve(key, instance, &raw, &Value::Null, "token", &Value::Null)?;
    let description = s(&definition["description"]);
    let ability = member.skill.description;
    let mut token = Token {
        owner,
        automatic: host.is_some(),
        untargetable: description.contains("不会受到攻击"),
        healer: description.contains("恢复周围友方单位的生命"),
        inherit_range: description.contains("攻击范围内的敌人") && parent.is_some(),
        trap: ability.contains("触发时") || ability.contains("敌人接近时"),
        appear: ability.starts_with("部署时对周围")
            || ability.contains("出现时会对附近")
            || ability.contains("部署后") && ability.contains("周围敌人"),
        ..Token::default()
    };
    for group in array(&definition["talents"]) {
        let Some(entry) = array(&group["candidates"]).iter().rev().find(|v| {
            unlocked(&v["unlockCondition"], phase as i64, level)
                && int(&v["requiredPotentialRank"]) == 0
        }) else {
            continue;
        };
        let value = |key: &str| {
            array(&entry["blackboard"])
                .iter()
                .find(|item| item["key"] == key)
                .map_or(0.0, |item| n(&item["value"]))
        };
        let desc = s(&entry["description"]);
        if desc.contains("部署后持续") || desc == "-" {
            token.lifetime = token.lifetime.max(value("duration"));
        }
        if desc.contains("被击倒后") && desc.contains("真实伤害") {
            token.death_damage = value("value");
            token.death_stun = value("stun");
        }
        if desc.contains("不在") && desc.contains("攻击范围内时防御力降至0") {
            token.linked = true;
        }
        if description.contains("降低被阻挡单位的防御力") {
            token.blocked_def_down = (-value("def")).max(0.0);
        }
    }
    if token.healer {
        token.lifetime = parent
            .and_then(|m| m.skill.raw["duration"].as_f64())
            .unwrap_or(token.lifetime);
    }
    if token.linked {
        if let Some(parent) = parent {
            if parent.skill.description.contains("绑定") {
                member.skill.board = parent.skill.board;
                member.skill.raw = parent.skill.raw;
                member.skill.description = parent.skill.description;
                member.skill.kind = "BOUND";
            }
        }
    }
    if description.contains("法术伤害") {
        member.role = "CASTER";
    }
    if token.healer {
        member.role = "MEDIC";
    }
    token.barrier = member.block > 0
        && (key.starts_with("trap_")
            || member.stats.atk <= 0.0
            || (s(&phases[phase]["rangeId"]) == "0-1"
                && (token.appear || token.blocked_def_down > 0.0)));
    let combat = member.block > 0
        || token.trap
        || token.appear
        || token.healer
        || token.inherit_range
        || (member.stats.atk > 0.0
            && member.range.is_some()
            && s(&phases[phase]["rangeId"]) != "0-1");
    ensure!(combat, "{key} 缺少可解释的攻击、阻挡或触发效果");
    if token.appear || token.trap || token.barrier {
        member.skill.sp_cost = 0.0;
        member.skill.kind = "TOKEN";
    }
    if member.position.is_empty() {
        member.position = "MELEE";
    }
    member.cost = 0.0;
    member.respawn = 0.0;
    member.token = Some(token);
    let index = roster.len();
    roster.push(member);
    Ok(index)
}

pub(crate) fn prepare_summons(
    roster: &mut Vec<Member>,
    strict: bool,
    notes: &mut Vec<String>,
) -> Result<()> {
    for owner in 0..roster.len() {
        let member = &roster[owner];
        if member.token.is_some() {
            continue;
        }
        let desc = member.skill.description;
        let deploy = member.talents.deploy_token;
        let first_hit = member.talents.first_hit_token;
        let skill = if desc.contains("每次攻击时在目标位置") && desc.contains("召唤") {
            Some(TokenTrigger::Hit)
        } else if desc.contains("近战部署位召唤")
            || desc.contains("攻击范围内召唤")
            || desc.contains("可部署地面召唤")
            || desc.contains("近战位部署两个战术装备")
            || desc.contains("可放置地块召唤")
        {
            Some(TokenTrigger::Skill)
        } else {
            None
        };
        if skill.is_none() && !deploy && !first_hit {
            continue;
        }
        let key = if !member.skill.token.is_empty() {
            member.skill.token.clone()
        } else if let Some(&key) = member.talents.tokens.first() {
            key.to_owned()
        } else {
            continue;
        };
        if roster
            .iter()
            .any(|other| other.id == key && other.token.is_some_and(|t| t.owner == Some(owner)))
        {
            continue;
        }
        let count = if desc.contains("部署两个") {
            2
        } else {
            int(&member.skill.raw["max_cnt"])
                .max(int(&member.skill.raw["cnt"]))
                .clamp(1, 12) as usize
        };
        let limit = if skill == Some(TokenTrigger::Hit) {
            (25.0 / member.stats.period(0.0).max(0.5)).ceil() as usize + 1
        } else if desc.contains("最多存在3个") {
            3
        } else {
            count
        };
        let mut children = Vec::new();
        for _ in 0..limit {
            match append_token(roster, &key, Some(owner)) {
                Ok(id) => children.push(id),
                Err(error) if strict => return Err(error),
                Err(error) => {
                    notes.push(format!("{} 的召唤效果未计算（{error}）", roster[owner].id));
                    break;
                }
            }
        }
        if children.is_empty() {
            continue;
        }
        roster[owner].summon = Some(Summon {
            units: children,
            deploy,
            first_hit,
            skill,
            count,
            adjacent: desc.contains("周围四格"),
            keep: desc.contains("技能结束后保留")
                || skill == Some(TokenTrigger::Hit)
                || skill.is_none(),
        });
    }
    Ok(())
}

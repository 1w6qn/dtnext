use super::{array, int, n, s, unlocked, Member};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

macro_rules! pattern {
    ($pattern:literal) => {{
        static REGEX: OnceLock<Regex> = OnceLock::new();
        REGEX.get_or_init(|| Regex::new($pattern).expect("固定天赋表达式"))
    }};
}

mod effects;
pub(crate) use effects::Effect;

#[derive(Clone)]
struct TeamBonus {
    profession: &'static str,
    attribute: &'static str,
    value: f64,
}

#[derive(Default)]
pub(crate) struct Talents {
    flat: HashMap<&'static str, f64>,
    percent: HashMap<&'static str, f64>,
    team: Vec<TeamBonus>,
    pub initial_sp: f64,
    pub deploy_heal: f64,
    pub sp_aura: f64,
    pub heal_aura: f64,
    pub dodge: f64,
    pub silence: f64,
    pub vs_flying: f64,
    pub regen: f64,
    pub hp_regen: f64,
    pub crit_chance: f64,
    pub crit_scale: f64,
    pub pierce: f64,
    pub tokens: Vec<&'static str>,
    pub deploy_token: bool,
    pub first_hit_token: bool,
    pub effects: Vec<Effect>,
    pub min_damage: f64,
    pub def_pierce: f64,
    pub res_pierce: f64,
    pub attack_sp: f64,
    pub kill_sp: f64,
    pub heal_sp: f64,
    pub double_chance: f64,
    pub shield_cap: f64,
    pub heal_taken: f64,
    pub heal_output: f64,
    pub extra_heal_chance: f64,
    pub discount: f64,
}

fn profession(name: &str) -> &'static str {
    match name {
        "先锋" => "PIONEER",
        "重装" => "TANK",
        "近卫" => "WARRIOR",
        "狙击" => "SNIPER",
        "术师" => "CASTER",
        "医疗" => "MEDIC",
        "辅助" => "SUPPORT",
        "特种" => "SPECIAL",
        _ => "",
    }
}

fn attribute(name: &str) -> &'static str {
    match name {
        "攻击力" => "atk",
        "防御力" => "def",
        "生命上限" | "最大生命值" | "生命值" => "max_hp",
        "法术抗性" => "magic_resistance",
        "攻击速度" | "攻速" => "attack_speed",
        "技力自然回复速度" => "sp_recovery_per_sec",
        "攻击间隔" => "base_attack_time",
        "部署费用" => "cost",
        "初始技力" => "initial_sp",
        _ => "",
    }
}

fn parse(value: &str) -> f64 {
    value.parse().unwrap_or_default()
}

impl Talents {
    pub(super) fn attribute(&self, key: &str, value: f64) -> f64 {
        let flat = self.flat.get(key).copied().unwrap_or_default();
        let pct = self.percent.get(key).copied().unwrap_or_default();
        (value + flat) * (1.0 + pct).max(0.0)
    }

    pub(super) fn load(definition: &'static Value, phase: i64, level: i64, rank: usize) -> Self {
        let mut talents = Self::default();
        for group in array(&definition["talents"]) {
            if let Some(active) = array(&group["candidates"]).iter().rev().find(|c| {
                unlocked(&c["unlockCondition"], phase, level)
                    && int(&c["requiredPotentialRank"]) <= rank as i64
            }) {
                talents.add(active);
                if let Some(token) = active["tokenKey"].as_str().filter(|id| !id.is_empty()) {
                    talents.tokens.push(token);
                }
            }
        }
        talents
    }

    fn add(&mut self, active: &Value) {
        let raw = s(&active["description"]);
        let clean = pattern!(r"<[^>]*>|\s|\$|[（(][+-][\d.]+%?[）)]").replace_all(raw, "");
        let desc = clean.trim_end_matches('。');
        self.effects_from(desc, active);
        self.deploy_token |= desc.starts_with("部署后立刻在攻击范围内召唤");
        self.first_hit_token |= desc.starts_with("部署后首次攻击敌人时") && desc.contains("召唤");
        let board = |key: &str| {
            array(&active["blackboard"])
                .iter()
                .find(|e| e["key"] == key)
                .map_or(0.0, |e| n(&e["value"]))
        };
        let field = pattern!(
            r"^(?:自身)?(攻击力|防御力|生命上限|最大生命值|生命值|法术抗性|攻击速度|攻速|技力自然回复速度|攻击间隔|部署费用|初始技力)([+-][\d.]+)(%?)(?:/秒|秒)?$"
        );
        if let Some(cap) =
            pattern!(r"^编入队伍时[，,]?所有【([^】]+)】(?:职业)?干员的?(.+)$").captures(desc)
        {
            let role = profession(&cap[1]);
            if role.is_empty() {
                return;
            }
            for clause in cap[2].split(['、', '，', ',']) {
                if let Some(values) = field.captures(clause) {
                    let value = parse(&values[2]) / if &values[3] == "%" { 100.0 } else { 1.0 };
                    self.team.push(TeamBonus {
                        profession: role,
                        attribute: attribute(&values[1]),
                        value,
                    });
                }
            }
        } else if desc.starts_with("部署后立即恢复全场友方单位") {
            self.deploy_heal += board("value");
        } else if desc.starts_with("部署后立即获得") && desc.ends_with("点技力") {
            self.initial_sp += board("sp");
        } else if desc.starts_with("再部署时间") {
            *self.flat.entry("respawn_time").or_default() += board("respawn_time");
        } else if let Some(c) = pattern!(r"^获得([\d.]+)%的物理(?:和法术)?闪避$").captures(desc)
        {
            self.dodge = self.dodge.max(parse(&c[1]) / 100.0);
        } else if let Some(c) = pattern!(r"^攻击空中目标时，攻击力提升至([\d.]+)%$").captures(desc)
        {
            self.vs_flying = (parse(&c[1]) / 100.0 - 1.0).max(0.0);
        } else if let Some(c) =
            pattern!(r"^攻击使目标的特殊能力失效，持续([\d.]+)秒").captures(desc)
        {
            self.silence = parse(&c[1]);
        } else if let Some(c) =
            pattern!(r"^在场时[，,]?所有友方(?:单位|干员)的?技力自然回复速度\+([\d.]+)")
                .captures(desc)
        {
            self.sp_aura = parse(&c[1]);
        } else if let Some(c) = pattern!(
            r"^在场时[，,]?每秒恢复全场(?:所有)?友方单位相当于(?:调香师|自身)攻击力([\d.]+)%"
        )
        .captures(desc)
        {
            self.heal_aura = parse(&c[1]) / 100.0;
        } else if let Some(c) =
            pattern!(r"^(?:自身)?每秒(?:自动)?恢复(?:自身)?(?:最大生命值的?)?([\d.]+)(%|点)生命")
                .captures(desc)
        {
            if &c[2] == "%" {
                self.hp_regen += parse(&c[1]) / 100.0;
            } else {
                self.regen += parse(&c[1]);
            }
        } else if let Some(c) =
            pattern!(r"^攻击时有([\d.]+)%的?概率(?:使)?(?:该次)?攻击力提升至([\d.]+)%$")
                .captures(desc)
        {
            self.crit_chance = parse(&c[1]) / 100.0;
            self.crit_scale = parse(&c[2]) / 100.0;
        } else if let Some(c) =
            pattern!(r"^攻击时无视(?:目标|敌人)([\d.]+)点防御力$").captures(desc)
        {
            self.pierce += parse(&c[1]);
        } else {
            // 只把描述与技能表数值一致的无条件属性加成计入面板。
            let mut applied = Vec::new();
            for clause in desc.split(['、', '，', ',']) {
                let Some(c) = field.captures(clause) else {
                    return;
                };
                let key = attribute(&c[1]);
                let percent = &c[3] == "%";
                let value = parse(&c[2]) / if percent { 100.0 } else { 1.0 };
                if (board(key) - value).abs() > 1e-6 {
                    return;
                }
                applied.push((key, value, percent));
            }
            for (key, value, percent) in applied {
                let target = if percent {
                    &mut self.percent
                } else {
                    &mut self.flat
                };
                *target.entry(key).or_default() += value;
            }
        }
    }
}

pub(super) fn apply_team(members: &mut [Member]) {
    let bonuses: Vec<_> = members
        .iter()
        .flat_map(|m| m.talents.team.iter().cloned())
        .collect();
    for m in members {
        for bonus in bonuses.iter().filter(|b| b.profession == m.role) {
            match bonus.attribute {
                "max_hp" => m.stats.hp *= 1.0 + bonus.value,
                "atk" => m.stats.atk *= 1.0 + bonus.value,
                "def" => m.stats.def *= 1.0 + bonus.value,
                "attack_speed" => m.stats.speed += bonus.value,
                "initial_sp" => m.skill.sp_init += bonus.value,
                "cost" => m.cost = (m.cost + bonus.value).max(0.0),
                _ => {}
            }
        }
    }
}

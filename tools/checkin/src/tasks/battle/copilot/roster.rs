use super::*;

fn expected(role: &str) -> Option<&'static str> {
    match role.to_ascii_lowercase().as_str() {
        "guard" | "warrior" | "近卫" => Some("WARRIOR"),
        "defender" | "tank" | "重装" => Some("TANK"),
        "vanguard" | "pioneer" | "先锋" => Some("PIONEER"),
        "sniper" | "狙击" => Some("SNIPER"),
        "caster" | "术师" => Some("CASTER"),
        "medic" | "医疗" => Some("MEDIC"),
        "supporter" | "support" | "辅助" => Some("SUPPORT"),
        "specialist" | "special" | "特种" => Some("SPECIAL"),
        _ => None,
    }
}

struct Owned<'a> {
    inst: i64,
    id: &'a str,
    state: &'a Value,
    profile: &'a Value,
    definition: &'static Value,
}

impl<'a> Owned<'a> {
    fn by_name(ctx: &'a Context) -> Result<BTreeMap<String, Self>> {
        let chars = table("character_table")?;
        let mut roster = BTreeMap::new();
        let mut instances: Vec<_> = ctx.data["troop"]["chars"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, state)| {
                key.parse::<i64>()
                    .ok()
                    .filter(|id| *id > 0)
                    .map(|inst| (inst, state))
            })
            .collect();
        instances.sort_by_key(|(inst, _)| *inst);
        for (inst, state) in instances {
            let template = text(&state["currentTmpl"]);
            let (id, profile) = if state["tmpl"][template].is_object() {
                (template, &state["tmpl"][template])
            } else {
                (text(&state["charId"]), state)
            };
            let definition = &chars[id];
            if !definition.is_object() {
                continue;
            }
            for name in [
                text(&definition["name"]),
                text(&definition["appellation"]),
                id,
            ] {
                if !name.is_empty() {
                    roster.entry(name.to_lowercase()).or_insert(Owned {
                        inst,
                        id,
                        state,
                        profile,
                        definition,
                    });
                }
            }
        }
        Ok(roster)
    }

    fn member(&self, spec: &Value, notes: &mut Notes) -> Value {
        let name = text(&spec["name"]);
        let profession = text(&self.definition["profession"]);
        if expected(text(&spec["role"])).is_some_and(|role| role != profession) {
            notes.add(format!(
                "{name} 的职业与作业要求不符，按当前职业 {profession} 计算"
            ));
        }
        if spec["requirements"].is_object() {
            notes.add("作业里的练度、模组和潜能要求仅供参考，按当前账号的属性模拟");
        }
        let index = number(&spec["skill"], 0).clamp(0, 3) as usize;
        let skill = &self.profile["skills"][index];
        if index > 0 && (skill.is_null() || skill["unlock"] == 0 || skill["unlock"] == false) {
            notes.add(format!(
                "{name} 未解锁作业指定的技能槽位 {index}，只计算可用能力"
            ));
        }
        let skill_level = (number(&self.state["mainSkillLvl"], 1)
            + number(&skill["specializeLevel"], 0))
        .clamp(1, 10);
        let equip = text(&self.profile["currentEquip"]);
        json!({
            "charInstId":self.inst, "charId":self.id, "position":self.definition["position"],
            "level":self.state["level"], "evolvePhase":self.state["evolvePhase"],
            "potentialRank":self.state["potentialRank"], "favorPoint":self.state["favorPoint"],
            "uniequipId":self.profile["currentEquip"], "uniequipLevel":number(&self.profile["equip"][equip]["level"],1).max(1),
            "skillId":skill["skillId"], "skillIndex":index, "skillLvl":skill_level, "skills":self.profile["skills"],
            "skillUsage":number(&spec["skill_usage"],0).clamp(0,3), "skillTimes":number(&spec["skill_times"],1).max(1)
        })
    }
}

#[derive(Default)]
pub(super) struct Team {
    pub squad: Vec<Value>,
    aliases: BTreeMap<String, usize>,
}

impl Team {
    pub fn select(ctx: &Context, plan: &Value, notes: &mut Notes) -> Result<Self> {
        let roster = Owned::by_name(ctx)?;
        let mut team = Self::default();
        for spec in list(&plan["opers"]) {
            team.add(&roster, spec, "", notes);
        }
        for group in list(&plan["groups"]) {
            let name = text(&group["name"]);
            if name.is_empty() {
                notes.add("作业编组缺少名称，已跳过");
                continue;
            }
            if !list(&group["opers"])
                .iter()
                .any(|spec| team.add(&roster, spec, name, notes))
            {
                notes.add(format!("编组「{name}」没有可用干员"));
            }
        }
        ensure!(!team.squad.is_empty(), "作业编队中没有可用干员");
        Ok(team)
    }

    fn add(
        &mut self,
        roster: &BTreeMap<String, Owned<'_>>,
        spec: &Value,
        group: &str,
        notes: &mut Notes,
    ) -> bool {
        let name = text(&spec["name"]);
        if name.is_empty() {
            notes.add("干员条目缺少名称，已跳过");
            return false;
        }
        let Some(op) = roster.get(&name.to_lowercase()) else {
            if group.is_empty() {
                notes.add(format!("账号中未找到干员「{name}」"))
            }
            return false;
        };
        let index = if let Some(index) = self
            .squad
            .iter()
            .position(|member| member["charId"] == op.id)
        {
            index
        } else {
            self.squad.push(op.member(spec, notes));
            self.squad.len() - 1
        };
        for key in [
            name,
            group,
            op.id,
            text(&op.definition["name"]),
            text(&op.definition["appellation"]),
        ] {
            if !key.is_empty() {
                self.aliases.insert(key.to_lowercase(), index);
            }
        }
        true
    }

    pub fn member(&self, key: &str) -> Option<&Value> {
        self.aliases
            .get(&key.to_lowercase())
            .and_then(|&index| self.squad.get(index))
    }
}

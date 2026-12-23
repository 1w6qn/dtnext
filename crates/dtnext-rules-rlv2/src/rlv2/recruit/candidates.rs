use super::{effect, random, resource, runtime, TROOP};
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::{character::*, ext, prelude::*, tables::RLV2_TABLE};
use std::collections::BTreeMap;

pub(super) struct Offer {
    pub visible: Value,
    pub snapshot: Value,
}

fn definition<'a>(p: &'a Package, id: &str) -> Option<Record<'a>> {
    p.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
        .or_else(|| p.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, id))
}

fn restrict_skills(profile: &mut Value) {
    if let Some(list) = profile["skills"].as_array_mut() {
        for (n, skill) in list.iter_mut().enumerate() {
            skill["specializeLevel"] = json!(0);
            if n >= 2 {
                skill["unlock"] = json!(0);
            }
        }
    }
    if profile["defaultSkillIndex"].i64_or_zero() >= 2 {
        profile["defaultSkillIndex"] = json!(0);
    }
}

pub(in crate::rlv2) fn profile(
    p: &Package,
    base: &Value,
    template: Option<&str>,
    upgraded: bool,
) -> RuleResult<Value> {
    let id = base.field_str("charId").or_internal("缺少角色编号")?;
    let char_id = template.unwrap_or(id);
    let def = definition(p, char_id).or_internal("干员定义缺失")?;
    let mut v =
        json!({"charId":id,"type":"NORMAL","charBuff":[],"upgradePhase":i64::from(upgraded)});
    for key in [
        "level",
        "evolvePhase",
        "exp",
        "potentialRank",
        "mainSkillLvl",
        "favorPoint",
    ] {
        v[key] = json!(base[key].i64_or_zero());
    }
    let build = base["tmpl"].get(char_id).unwrap_or(base);
    if build != base {
        v["tmpl"] = base["tmpl"].clone();
        v["currentTmpl"] = json!(char_id);
    }
    v["skin"] = json!(build
        .field_str("skinId")
        .or_else(|| build.field_str("skin"))
        .unwrap_or_default());
    v["defaultSkillIndex"] = json!(build
        .field_i64("defaultSkillIndex")
        .or_else(|| build.field_i64("skillIndex"))
        .unwrap_or_default());
    v["skills"] = build
        .field_array("skills")
        .cloned()
        .map(Value::Array)
        .unwrap_or_else(|| json!([]));
    for key in ["currentEquip", "equip"] {
        if !build[key].is_null() {
            v[key] = build[key].clone();
        }
    }
    let limited = !upgraded && v["evolvePhase"].i64_or_zero() > 1;
    v["upgradeLimited"] = json!(limited);
    if limited {
        v["evolvePhase"] = json!(1);
        v["level"] = json!(def
            .list("Phases")
            .and_then(|l| l.table(1))
            .and_then(|r| r.i64("MaxLevel"))
            .or_internal("缺少干员精一等级上限")?);
        v["exp"] = json!(0);
        v["mainSkillLvl"] = json!(v["mainSkillLvl"].i64_or_zero().min(7));
        restrict_skills(&mut v);
        if let Some(templates) = v["tmpl"].as_object_mut() {
            for profile in templates.values_mut() {
                restrict_skills(profile);
            }
        }
    }
    Ok(v)
}

fn constant(p: &Package) -> RuleResult<Record<'_>> {
    p.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|r| r.table("Constant"))
        .or_internal("缺少集成战略公共配置")
}

pub(super) fn equip_preset(p: &Package, id: &str, build: &mut Map<String, Value>) -> RuleResult {
    let preset = constant(p)?
        .dict_record("PredefinedChars", id)
        .or_internal("缺少预设干员配置")?;
    let Some(eq) = preset.nonempty_str("UniEquipId") else {
        return Ok(());
    };
    let modules = build.entry("equip").or_insert_with(|| json!({}));
    modules[eq] = json!({"hide":0,"locked":0,"level":3});
    build.insert("currentEquip".to_owned(), json!(eq));
    Ok(())
}

pub(in crate::rlv2) fn guest(p: &Package, id: &str, kind: &str) -> RuleResult<Value> {
    let def = definition(p, id).or_internal("缺少临时干员")?;
    let (phase, level) = def
        .records("Phases")
        .enumerate()
        .last()
        .and_then(|(n, phase)| Some((n, phase.i64("MaxLevel")?)))
        .or_internal("缺少临时干员等级")?;
    let mut v = json!({"charId":id,"type":kind,"evolvePhase":phase,"level":level,"exp":0,"potentialRank":max_potential_rank(&def).unwrap_or_default(),
        "favorPoint":load_max_favor(p).or_internal("缺少信赖上限")?,"mainSkillLvl":7,"defaultSkillIndex":0,"skin":format!("{id}#{}",if phase>=2{2}else{1}),
        "charBuff":[],"upgradeLimited":false,"upgradePhase":0});
    let skills:Vec<_>=official_skills(p,id).into_iter().map(|(skill,_)|json!({"skillId":skill,"unlock":1,"state":0,"specializeLevel":if phase>=2{3}else{0},"completeUpgradeTime":-1})).collect();
    v["skills"] = json!(skills);
    if let Some(build) =
        initial_template_profile(p, v.as_object().or_internal("临时干员格式异常")?, id, id)
    {
        let mut modules = build.get("equip").cloned().unwrap_or_default();
        if let Some(map) = modules.as_object_mut() {
            for (key, module) in map.iter_mut() {
                if !key.starts_with("uniequip_001_") {
                    module["level"] = json!(3);
                }
                module["locked"] = json!(0);
            }
            if !map.is_empty() {
                v["equip"] = modules;
            }
        }
    }
    if let Some(build) = v.as_object_mut() {
        equip_preset(p, id, build)?;
    }
    Ok(v)
}

pub(super) struct Offers<'a> {
    rule: Record<'a>,
    kind: &'static str,
    subtype: i64,
    effects: Vec<effect::Effect<'a>>,
    theme: String,
    grade: i64,
    floor: i64,
    zone: String,
    initial: bool,
    stashed: bool,
    troop: Value,
    index: String,
}

impl<'a> Offers<'a> {
    pub fn new(s: &mut PlayerState, p: &'a Package, data: &Value) -> RuleResult<Self> {
        let d = resource::detail(s, p)?;
        let id = data.field_str("id").or_internal("招募券缺少定义 ID")?;
        let kind = resource::item_type(d, id)?;
        let table = match kind {
            "RECRUIT_TICKET" => "RecruitTickets",
            "UPGRADE_TICKET" => "UpgradeTickets",
            "CUSTOM_TICKET" => "CustomTickets",
            _ => return Err(RuleError::internal("物品不是招募券")),
        };
        let rule = d.dict_record(table, id).or_internal("缺少招募券配置")?;
        let z = s
            .get_i64_or_zero(&["rlv2", "current", "player", "cursor", "zone"])
            .to_string();
        Ok(Self {
            rule,
            kind,
            subtype: d
                .dict_record("Items", id)
                .or_internal("缺少招募券")?
                .i64_or_zero("SubType"),
            effects: effect::active(s, d),
            theme: runtime::theme(s)?,
            grade: s
                .get_i64(&["rlv2", "current", "game", "equivalentGrade"])
                .unwrap_or_default(),
            floor: ext::ext_get_i64(s, &["rlv2", "run", "floor"]).unwrap_or_default(),
            zone: s
                .get_str(&["rlv2", "current", "map", "zones", &z, "id"])
                .unwrap_or_default(),
            initial: data["from"] == "initial",
            stashed: data["from"] == "stash",
            troop: s.get(TROOP).unwrap_or_else(|| json!({})),
            index: data["index"].str_or_empty().to_owned(),
        })
    }

    fn eligible(&self, def: Record<'_>) -> bool {
        let Some(rarity) = character_rarity(&def) else {
            return false;
        };
        def.i64_or_zero("Profession") & self.rule.i64_or_zero("Profession") != 0
            && self.rule.i64_or_zero("Rarity") & (1 << rarity) != 0
    }

    fn price(&self, p: &Package, def: Record<'_>, base: &Value, upgrade: bool) -> RuleResult<i64> {
        if self.kind != "RECRUIT_TICKET"
            || base["type"] == "THIRD_LOW"
            || (!upgrade && base["type"] == "FREE")
        {
            return Ok(0);
        }
        let rarity = character_rarity(&def).or_internal("招募干员星级缺失")?;
        let mut cost = if upgrade && self.theme == "rogue_6" {
            [0, 0, 0, 1, 1, 3]
        } else if upgrade {
            [0, 0, 0, 1, 2, 3]
        } else if matches!(self.theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
            [0, 0, 0, 0, 2, 6]
        } else {
            [0, 0, 0, 2, 3, 6]
        }[rarity as usize];
        if !upgrade {
            cost += i64::from(match self.theme.as_str() {
                "rogue_1" => self.grade >= 9 && self.floor >= 4 && rarity == 5,
                "rogue_2" => self.grade >= 4 && rarity >= 2,
                "rogue_3" => self.grade >= 6 && rarity >= 3,
                "rogue_4" | "rogue_6" => {
                    (self.theme != "rogue_6" || !self.initial)
                        && ((rarity == 4 && self.grade >= 13) || (rarity == 5 && self.grade >= 15))
                }
                "rogue_5" => (rarity == 4 && self.grade >= 8) || (rarity == 5 && self.grade >= 15),
                _ => false,
            });
        }
        let job = record_profession(p, &def).or_internal("缺少招募职业")?;
        let tier = format!("TIER_{}", rarity + 1);
        for e in &self.effects {
            let applies = match e.key {
                "recruit_cost"
                | "recruit_cost_zone"
                | "recruit_cost_char"
                | "recruit_cost_sub_profession" => !upgrade,
                "upgrade_cost"
                | "upgrade_cost_zone"
                | "upgrade_cost_char"
                | "upgrade_cost_sub_profession" => upgrade,
                _ => false,
            };
            if applies
                && e.accepts("rarity", &tier)
                && e.accepts("profession", job)
                && e.accepts("char_id_list", base["charId"].str_or_empty())
                && e.accepts(
                    "sub_profession",
                    def.str("SubProfessionId").unwrap_or_default(),
                )
                && e.accepts("zone_list", &self.zone)
            {
                cost += e.num("delta");
            }
        }
        if self.stashed && self.theme == "rogue_5" {
            cost -= if self.grade >= 17 { 1 } else { 2 };
        }
        Ok(cost.max(0))
    }

    fn make(
        &self,
        p: &Package,
        base: &Value,
        template: Option<&str>,
        origin: Value,
        target: Option<(&str, &Value)>,
        direct: bool,
    ) -> RuleResult<Offer> {
        let upgrade = target.is_some() && self.kind != "CUSTOM_TICKET";
        let mut unit = profile(p, base, template, upgrade || direct)?;
        let def = definition(p, template.unwrap_or(unit["charId"].str_or_empty()))
            .or_internal("缺少招募形态")?;
        if let Some(kind) = base.field_str("type") {
            unit["type"] = json!(kind);
        }
        unit["population"] = json!(self.price(p, def, base, upgrade)?);
        unit["troopInstId"] = json!(target.map_or("0", |v| v.0));
        unit["isUpgrade"] = json!(upgrade);
        unit["isCure"] = json!(self.kind == "CUSTOM_TICKET");
        if let Some((_, old)) = target {
            unit["charBuff"] = old["charBuff"].clone();
        }
        Ok(Offer {
            visible: unit,
            snapshot: json!({"origin":origin}),
        })
    }

    pub fn assist(&self, p: &Package, unit: &Value) -> RuleResult<Option<Offer>> {
        let Some(def) = definition(p, unit["charId"].str_or_empty()) else {
            return Ok(None);
        };
        if !self.eligible(def)
            || self
                .troop
                .object_values()
                .any(|v| v["charId"] == unit["charId"])
        {
            return Ok(None);
        }
        let mut base = unit.clone();
        base["type"] = json!("ASSIST");
        Ok(Some(self.make(
            p,
            &base,
            base.field_str("currentTmpl"),
            json!({"snapshot":base}),
            None,
            false,
        )?))
    }

    fn add_temporary(
        &self,
        s: &mut PlayerState,
        p: &Package,
        offers: &mut Vec<Offer>,
        rarity: i64,
    ) -> RuleResult {
        let mut pool: Vec<String> = key_values(constant(p)?.list("PredefinedChars"))
            .filter(|(_, def)| def.native_bool("CanBeFree") == Some(true))
            .map(|(key, _)| key.to_owned())
            .collect();
        pool.retain(|id| {
            id.starts_with("char_")
                && !self
                    .troop
                    .object_values()
                    .any(|v| v["charId"] == id.as_str())
                && definition(p, id).is_some_and(|d| {
                    self.eligible(d)
                        && character_rarity(&d) == Some(rarity)
                        && d.bool("IsNotObtainable") != Some(true)
                })
        });
        pool.sort_unstable();
        if pool.is_empty() {
            return Ok(());
        }
        let char_id = &pool[random::below(s, "temporary", &self.index, pool.len())?];
        let base = guest(p, char_id, "FREE")?;
        offers.push(self.make(
            p,
            &base,
            None,
            json!({"snapshot":base}),
            None,
            self.subtype == 2,
        )?);
        Ok(())
    }

    pub fn generate(&self, s: &mut PlayerState, p: &Package) -> RuleResult<Vec<Offer>> {
        let mut offers = Vec::new();
        let mut owned = BTreeMap::new();
        let mut keys = s.object_keys(&["troop", "chars"]).unwrap_or_default();
        keys.sort_by_key(|id| id.parse::<u64>().ok());
        for key in keys {
            let Some(id) = s.get_str(&["troop", "chars", &key, "charId"]) else {
                continue;
            };
            owned.insert(id, key);
        }
        if matches!(self.subtype, 2 | 32) {
            let level = self
                .rule
                .list("RarityList")
                .and_then(|list| list.i64(0))
                .or_internal("临时券缺少星级")?;
            self.add_temporary(s, p, &mut offers, level)?;
            return Ok(offers);
        }
        if self.kind == "RECRUIT_TICKET" {
            let mut available: Vec<_> = owned.iter().collect();
            available.sort_by_key(|(_, k)| k.parse::<i64>().ok());
            for (id, owner) in available {
                if self
                    .troop
                    .object_values()
                    .any(|v| v["charId"] == id.as_str())
                {
                    continue;
                }
                let Some(base) = s.get(&["troop", "chars", owner]) else {
                    continue;
                };
                let templates = base["tmpl"]
                    .object_entries()
                    .map(|(id, _)| Some(id.as_str()));
                for tmpl in templates.chain(
                    base["tmpl"]
                        .object_values()
                        .next()
                        .is_none()
                        .then_some(None),
                ) {
                    let Some(def) = definition(p, tmpl.unwrap_or(id)) else {
                        continue;
                    };
                    if !self.eligible(def) {
                        continue;
                    }
                    offers.push(self.make(p, &base, tmpl, json!({"owner":owner}), None, false)?);
                }
            }
        }
        for (target, unit) in self.troop.object_entries() {
            if self.kind == "CUSTOM_TICKET" {
                if self.rule.i64("SubType") == Some(1)
                    && unit["charBuff"]
                        .array_items()
                        .any(|v| v.str_or_empty().starts_with("rogue_2_mutation_"))
                {
                    let mut visible = unit.clone();
                    visible["charBuff"] = Value::Array(
                        unit["charBuff"]
                            .array_items()
                            .filter(|v| !v.str_or_empty().starts_with("rogue_2_mutation_"))
                            .cloned()
                            .collect(),
                    );
                    visible["isCure"] = json!(true);
                    visible["isUpgrade"] = json!(false);
                    visible["population"] = json!(0);
                    visible["troopInstId"] = json!(target);
                    offers.push(Offer {
                        visible,
                        snapshot: Value::Null,
                    });
                }
                continue;
            }
            let id = unit["charId"].str_or_empty();
            let tmpl = unit.field_str("currentTmpl");
            if unit["upgradeLimited"] != true
                || !definition(p, tmpl.unwrap_or(id)).is_some_and(|d| self.eligible(d))
            {
                continue;
            }
            let Some(origin) = ext::ext_get(s, &["rlv2", "run", "origins", target]) else {
                continue;
            };
            let base = if let Some(owner) = origin.field_str("owner") {
                s.get(&["troop", "chars", owner])
                    .or_internal("自有干员数据缺失")?
            } else {
                origin["snapshot"].clone()
            };
            offers.push(self.make(p, &base, tmpl, origin, Some((target, unit)), false)?);
        }
        for id in strings(self.rule.list("ExtraCharIds")) {
            let base = guest(p, id, "THIRD_LOW")?;
            offers.push(self.make(p, &base, None, json!({"snapshot":base}), None, false)?);
        }
        if let Some(levels) = self.rule.list("ExtraFreeRarity") {
            for i in 0..levels.len() {
                self.add_temporary(
                    s,
                    p,
                    &mut offers,
                    levels.i64(i).or_internal("缺少临时招募星级")?,
                )?;
            }
        }
        if self.kind == "RECRUIT_TICKET" {
            self.promotions(s, p, &mut offers)?;
        }
        Ok(offers)
    }

    fn promotions(&self, s: &mut PlayerState, p: &Package, offers: &mut [Offer]) -> RuleResult {
        for e in &self.effects {
            let credit = format!("{}:{}", e.source, e.slot);
            let limited = e.key == "limited_direct_upgrade";
            let dynamic = e.key == "dynamic_update"
                && e.text("key")
                    .is_some_and(|k| k.starts_with("recruit_upgrade_"));
            if !matches!(e.key, "direct_upgrade" | "limited_direct_upgrade") && !dynamic {
                continue;
            }
            if limited
                && ext::ext_get_i64(s, &["rlv2", "run", "usedUpgrades", &credit])
                    .unwrap_or_default()
                    >= e.num("limit")
            {
                continue;
            }
            let mut candidates = Vec::new();
            for (i, offer) in offers.iter().enumerate() {
                let unit = &offer.visible;
                if unit["upgradeLimited"] != true || unit["isUpgrade"] == true {
                    continue;
                }
                let id = unit
                    .field_str("currentTmpl")
                    .unwrap_or(unit["charId"].str_or_empty());
                let def = definition(p, id).or_internal("缺少直升干员")?;
                let job = record_profession(p, &def).or_internal("缺少直升职业")?;
                let rarity = character_rarity(&def).or_internal("缺少直升星级")?;
                if dynamic {
                    if e.text("key")
                        != Some(format!("recruit_upgrade_{}", job.to_ascii_lowercase()).as_str())
                    {
                        continue;
                    }
                } else if !e.accepts("profession", job)
                    || !e.accepts("rarity", &format!("TIER_{}", rarity + 1))
                    || (e.text("rarity").is_none() && e.num("rarity") != rarity)
                {
                    continue;
                }
                candidates.push(i);
            }
            let draws = if dynamic {
                candidates.len()
            } else {
                candidates.len().min(e.num("count") as usize)
            };
            for _ in 0..draws {
                if let Some(rate) = e.value("pr") {
                    if random::below(s, "promotion", &credit, 10000)?
                        >= (rate * 10000.).round() as usize
                    {
                        continue;
                    }
                }
                let i =
                    candidates.swap_remove(random::below(s, "direct", &credit, candidates.len())?);
                let offer = &mut offers[i];
                let origin = &offer.snapshot["origin"];
                let base = if let Some(owner) = origin.field_str("owner") {
                    s.get(&["troop", "chars", owner])
                        .or_internal("直升来源缺失")?
                } else {
                    origin["snapshot"].clone()
                };
                *offer = self.make(
                    p,
                    &base,
                    offer.visible.field_str("currentTmpl"),
                    origin.clone(),
                    None,
                    true,
                )?;
                if limited {
                    offer.snapshot["credit"] = json!(credit);
                }
            }
        }
        Ok(())
    }
}

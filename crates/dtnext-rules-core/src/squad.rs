use std::collections::BTreeSet;
use crate::character::{char_row, template_unlocked};
use crate::prelude::*;
use dtnext_state::STANDARD_SQUAD_SLOTS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotOptions {
    pub requested_skill: Option<i64>,
    pub current_equip: Option<String>,
}

impl SlotOptions {
    pub fn parse(item: &Map<String, Value>) -> RuleResult<Self> {
        let requested_skill = item.get("skillIndex")
            .map(|value| value.as_i64().or_bad_request("skillIndex 必须是整数"))
            .transpose()?;
        let current_equip = slot_string(item, "currentEquip")?.map(str::to_owned);
        Ok(Self { requested_skill, current_equip })
    }

    /// 普通编队省略时选第一技能，保全派驻的顶层选项则沿用干员默认技能。
    pub fn skill_index(&self) -> i64 {
        self.requested_skill.unwrap_or(0)
    }

    fn fields(&self) -> [(String, Value); 2] {
        [
            ("skillIndex".into(), self.skill_index().into()),
            ("currentEquip".into(), self.current_equip.as_deref().into()),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquadSlot {
    pub char_inst_id: i64,
    pub options: SlotOptions,
    pub current_tmpl: Option<String>,
    templates: Option<Vec<(String, SlotOptions)>>,
}

impl SquadSlot {
    pub fn templates(&self) -> impl Iterator<Item = (&str, &SlotOptions)> {
        self.templates.iter().flatten().map(|(id, options)| (id.as_str(), options))
    }

    pub fn template_options(&self, id: &str) -> Option<&SlotOptions> {
        self.templates().find_map(|(key, options)| (key == id).then_some(options))
    }

    pub fn selected_options(&self) -> &SlotOptions {
        self.current_tmpl.as_deref().and_then(|id| self.template_options(id)).unwrap_or(&self.options)
    }

    pub fn template_unlocked(&self, state: &mut PlayerState, package: &Package) -> bool {
        self.current_tmpl.as_deref().is_none_or(|id| {
            state.contains(&["troop", "chars", &self.char_inst_id.to_string(), "tmpl", id])
                && template_unlocked(state, package, id)
        })
    }
}

pub fn slot_string<'a>(item: &'a Map<String, Value>, field: &str) -> RuleResult<Option<&'a str>> {
    match item.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok((!text.is_empty()).then_some(text.as_str())),
        Some(_) => Err(RuleError::bad_request(format!("{field} 必须是字符串或 null"))),
    }
}

fn slot_templates(item: &Map<String, Value>) -> RuleResult<Option<Vec<(String, SlotOptions)>>> {
    let templates = match item.get("tmpl") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(RuleError::bad_request("tmpl 必须是对象或 null")),
    };
    let mut options = Vec::with_capacity(templates.len());
    for (id, template) in templates {
        let template = template.as_object().or_bad_request("编队模板必须是对象")?;
        options.push((id.clone(), SlotOptions::parse(template)?));
    }
    Ok(Some(options))
}

#[derive(Clone, Copy)]
enum TemplateInput {
    PerTemplate,
    SlotSkill,
}

pub fn parse_slots(slots: &Value) -> RuleResult<Vec<Option<SquadSlot>>> {
    read_slots(slots, TemplateInput::PerTemplate)
}

/// 多维合作直接把所选职业的技能放在顶层，不沿用提交的模板字典。
pub fn parse_shared_skill_slots(slots: &Value) -> RuleResult<Vec<Option<SquadSlot>>> {
    read_slots(slots, TemplateInput::SlotSkill)
}

fn read_slots(slots: &Value, source: TemplateInput) -> RuleResult<Vec<Option<SquadSlot>>> {
    let items = slots.as_array().or_bad_request("slots 必须是数组")?;
    if items.len() > STANDARD_SQUAD_SLOTS {
        return Err(RuleError::bad_request(format!("编队最多包含 {STANDARD_SQUAD_SLOTS} 个槽位")));
    }
    items.iter().map(|item| {
        if item.is_null() { Ok(None) } else { read_slot(item, source).map(Some) }
    }).collect()
}

pub fn parse_squad_slot(item: &Value) -> RuleResult<SquadSlot> {
    read_slot(item, TemplateInput::PerTemplate)
}

fn read_slot(item: &Value, source: TemplateInput) -> RuleResult<SquadSlot> {
    let item = item.as_object().or_bad_request("编队槽位必须是对象")?;
    let char_inst_id = item.field_i64("charInstId").or_bad_request("编队槽位缺少 charInstId")?;
    let options = SlotOptions::parse(item)?;
    let current_tmpl = slot_string(item, "currentTmpl")?.map(str::to_owned);
    let templates = match (source, &current_tmpl) {
        (TemplateInput::SlotSkill, Some(id)) => Some(vec![(id.clone(), SlotOptions {
            requested_skill: options.requested_skill,
            current_equip: None,
        })]),
        _ => slot_templates(item)?,
    };
    let slot = SquadSlot { char_inst_id, options, current_tmpl, templates };
    if let Some(id) = &slot.current_tmpl {
        RuleError::reject_if(slot.template_options(id).is_none(), "currentTmpl 缺少对应 tmpl 配置")?;
    }
    Ok(slot)
}

pub fn slot_json(slot: &SquadSlot) -> Value {
    let mut map = Map::new();
    map.insert("charInstId".into(), slot.char_inst_id.into());
    map.extend(slot.options.fields());
    if let Some(id) = &slot.current_tmpl {
        map.insert("currentTmpl".into(), id.clone().into());
    }
    if let Some(templates) = &slot.templates {
        let fields = templates.iter().map(|(id, options)| {
            (id.clone(), Value::Object(Map::from_iter(options.fields())))
        });
        map.insert("tmpl".into(), Value::Object(fields.collect()));
    }
    Value::Object(map)
}

pub fn slots_json(slots: &[Option<SquadSlot>]) -> Value {
    Value::Array(slots.iter().map(|slot| slot.as_ref().map_or(Value::Null, slot_json)).collect())
}

/// 旧档可能有重复槽位，同一实例只累计一次信赖。
pub fn squad_inst_ids(squad: &Value) -> Vec<i64> {
    squad["slots"].array_items()
        .filter_map(|slot| slot.field_i64("charInstId"))
        .filter(|id| *id > 0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn squad_char_stats(state: &mut PlayerState, squad: &Value) -> Vec<(String, i64, i64)> {
    squad["slots"].array_items().filter_map(|slot| {
        let row = char_row(state, slot.field_i64("charInstId")?)?;
        Some((
            row.get_str("charId")?.into_owned(),
            row.get_i64("evolvePhase").unwrap_or(0),
            row.get_i64("level").unwrap_or(0),
        ))
    }).collect()
}

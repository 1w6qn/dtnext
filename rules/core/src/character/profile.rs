use super::{char_key, set_char_value};
use crate::prelude::*;
use dtnext_state::ObjectRow;
use std::borrow::Cow;

pub fn char_row(state: &mut PlayerState, inst: i64) -> Option<ObjectRow<'_>> {
    state.object_row(&["troop", "chars", &char_key(inst)]).filter(ObjectRow::is_object)
}

/// 基础职业也可能存放在 tmpl[charId]，不能用职业 ID 是否变化推断写入位置。
#[derive(Clone, Copy)]
pub enum ProfileSlot<Id> {
    Root,
    Template(Id),
}

pub struct Profile<Id, Data> {
    pub base_id: Id,
    pub slot: ProfileSlot<Id>,
    pub data: Data,
}

pub type ProfileRef<'a> = Profile<&'a str, &'a Map<String, Value>>;
pub type ProfileRow<'a> = Profile<Cow<'a, str>, ObjectRow<'a>>;

impl<Id: AsRef<str>, Data> Profile<Id, Data> {
    fn resolve(base_id: Id, target: Id, root: Data, template: Option<Data>) -> Option<Self> {
        let (slot, data) = match template {
            Some(data) => (ProfileSlot::Template(target), data),
            None if target.as_ref() == base_id.as_ref() => (ProfileSlot::Root, root),
            None => return None,
        };
        Some(Self { base_id, slot, data })
    }

    pub fn id(&self) -> &str {
        self.slot.id(self.base_id.as_ref())
    }
}

impl<'a> ProfileRef<'a> {
    pub fn active(operator: &'a Map<String, Value>) -> Option<Self> {
        let base = operator.field_str("charId")?;
        let target = operator.field_str("currentTmpl").filter(|id| !id.is_empty()).unwrap_or(base);
        let template = match operator.field_object("tmpl").and_then(|map| map.get(target)) {
            Some(value) => Some(value.as_object()?),
            None => None,
        };
        Self::resolve(base, target, operator, template)
    }

    pub fn for_selection(operator: &'a Map<String, Value>, target: &'a str) -> Option<Self> {
        let base = operator.field_str("charId")?;
        let template = operator.field_object("tmpl").and_then(|forms| forms.field_object(target));
        Self::resolve(base, target, operator, template)
    }

    pub fn skills(&self) -> Option<&'a [Value]> {
        self.data.field_array("skills").map(Vec::as_slice)
    }
}

impl<'a> ProfileRow<'a> {
    pub fn active(operator: ObjectRow<'a>) -> Option<Self> {
        Self::lookup(operator, operator.get_str("currentTmpl").filter(|id| !id.is_empty()))
    }

    pub fn base(operator: ObjectRow<'a>) -> Option<Self> {
        Self::lookup(operator, None)
    }

    /// 模组和编队选择基础职业时允许非对象的旧模板退回本体。
    pub fn for_selection(operator: ObjectRow<'a>, target: &'a str) -> Option<Self> {
        let base = operator.get_str("charId")?;
        let template = operator.member("tmpl").and_then(|map| map.member(target)).filter(ObjectRow::is_object);
        Self::resolve(base, Cow::Borrowed(target), operator, template)
    }

    pub fn template(operator: ObjectRow<'a>, id: &'a str) -> Option<Self> {
        Self::for_selection(operator, id).filter(|profile| matches!(profile.slot, ProfileSlot::Template(_)))
    }

    fn lookup(operator: ObjectRow<'a>, selected: Option<Cow<'a, str>>) -> Option<Self> {
        let base = operator.get_str("charId")?;
        let target = selected.unwrap_or_else(|| base.clone());
        let template = operator.member("tmpl").and_then(|map| map.member(&target));
        let profile = Self::resolve(base, target, operator, template)?;
        profile.data.is_object().then_some(profile)
    }

    pub fn skills(&self) -> Option<Vec<Value>> {
        let Value::Array(skills) = self.data.get_value("skills")? else { return None };
        Some(skills)
    }

    pub fn edit_skill(&self, index: i64) -> Option<SkillEdit> {
        let index = usize::try_from(index).ok()?;
        let skills = self.skills()?;
        skills.get(index)?.as_object()?;
        Some(SkillEdit { slot: self.slot.to_owned_slot(), skills, index })
    }
}

impl<Id: AsRef<str>> ProfileSlot<Id> {
    pub fn id<'a>(&'a self, base: &'a str) -> &'a str {
        match self {
            Self::Root => base,
            Self::Template(id) => id.as_ref(),
        }
    }

    pub fn to_owned_slot(&self) -> ProfileSlot<String> {
        match self {
            Self::Root => ProfileSlot::Root,
            Self::Template(id) => ProfileSlot::Template(id.as_ref().to_owned()),
        }
    }

    pub fn data_mut<'a>(&self, operator: &'a mut Map<String, Value>) -> Option<&'a mut Map<String, Value>> {
        match self {
            Self::Root => Some(operator),
            Self::Template(id) => operator.get_mut("tmpl")?.get_mut(id.as_ref())?.as_object_mut(),
        }
    }

    pub fn skin_field(&self) -> &'static str {
        match self {
            Self::Root => "skin",
            Self::Template(_) => "skinId",
        }
    }

    fn write(&self, state: &mut PlayerState, inst: i64, field: &str, value: Value) -> RuleResult<bool> {
        match self {
            Self::Root => set_char_value(state, inst, field, value),
            Self::Template(id) => Ok(state.set_value_with_delta_root(
                &["troop", "chars", &char_key(inst), "tmpl"], &[id.as_ref(), field], value,
            )?),
        }
    }

    pub fn set_skin(&self, state: &mut PlayerState, inst: i64, skin: &str) -> RuleResult<bool> {
        self.write(state, inst, self.skin_field(), skin.into())
    }

    pub fn set_default_skill(&self, state: &mut PlayerState, inst: i64, index: i64) -> RuleResult<bool> {
        self.write(state, inst, "defaultSkillIndex", index.into())
    }

    pub fn set_skills(&self, state: &mut PlayerState, inst: i64, skills: Vec<Value>) -> RuleResult<bool> {
        self.write(state, inst, "skills", Value::Array(skills))
    }

    pub fn select_equip(&self, state: &mut PlayerState, inst: i64, id: Option<&str>) -> RuleResult<bool> {
        self.write(state, inst, "currentEquip", id.into())
    }

    pub fn set_equips(&self, state: &mut PlayerState, inst: i64, equips: Map<String, Value>) -> RuleResult<bool> {
        self.write(state, inst, "equip", Value::Object(equips))
    }
}

/// 技能数组是一个状态叶子。校验、扣费和写回之间只保留选中的职业位置和数组。
pub struct SkillEdit {
    slot: ProfileSlot<String>,
    skills: Vec<Value>,
    index: usize,
}

pub fn clear_skill_training(skill: &mut Value) {
    skill["state"] = 0.into();
    skill["completeUpgradeTime"] = (-1).into();
}

impl SkillEdit {
    pub fn skill(&self) -> &Value {
        &self.skills[self.index]
    }

    pub fn set_deadline(&mut self, deadline: i64) {
        self.skills[self.index]["completeUpgradeTime"] = deadline.into();
    }

    pub fn start(&mut self, deadline: i64) {
        self.skills[self.index]["state"] = 1.into();
        self.set_deadline(deadline);
    }

    pub fn complete(&mut self, level: i64) {
        let skill = &mut self.skills[self.index];
        skill["specializeLevel"] = level.into();
        clear_skill_training(skill);
    }

    pub fn save(self, state: &mut PlayerState, inst: i64) -> RuleResult<bool> {
        self.slot.set_skills(state, inst, self.skills)
    }
}

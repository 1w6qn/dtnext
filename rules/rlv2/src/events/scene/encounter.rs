use crate::*;
use crate::runtime::profile::choice as selection;
use dtnext_rules_core::prelude::{RuleError, RuleOptionExt, RuleResult};

/// Projection written to the client and persisted on the scene event. Resolving
/// a choice must use this snapshot, not rebuild the scene or sample its pool.
#[derive(Default)]
pub(crate) struct SceneMenu {
    choices: Map<String, Value>,
    additional: Map<String, Value>,
}

impl SceneMenu {
    pub(crate) fn insert(&mut self, choice: impl Into<String>, enabled: bool, rewards: Vec<Value>) {
        let choice = choice.into();
        self.choices.insert(choice.clone(), json!(i64::from(enabled)));
        self.additional.insert(choice, json!({ "rewards": rewards }));
    }

    pub(crate) fn finish(self, scene_id: &str) -> Value {
        json!({
            "id": scene_id,
            "choices": self.choices,
            "choiceAdditional": self.additional,
            "independent": false,
        })
    }
}

pub(crate) struct ProjectedChoice {
    rewards: Vec<Value>,
}

impl ProjectedChoice {
    pub(crate) fn select(scene: &Value, id: &str, authored_condition: Option<bool>) -> RuleResult<Self> {
        let choices = scene["choices"].as_object().or_bad_request("当前场景没有可选选项")?;
        let selected = choices.get(id).and_then(Value::as_i64)
            .ok_or_else(|| RuleError::bad_request(format!("场景选项不存在：{id}")))?;
        RuleError::reject_if(!authored_condition.unwrap_or(selected != 0), "该场景选项当前不可选择")?;
        let rewards = scene.get("choiceAdditional")
            .and_then(|additional| additional.get(id))
            .and_then(|choice| choice.get("rewards"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(Self { rewards })
    }

    pub(crate) fn first_reward_id(&self) -> Option<&str> {
        self.rewards.first()?.get("id")?.as_str()
    }

    pub(crate) fn into_rewards(self) -> Vec<Value> {
        self.rewards
    }
}


pub(crate) fn scene_choices(
    menus: crate::catalog::SceneMenus<'_>,
    detail: &Record<'_>,
    scene_id: &str,
    choices: &[ChoiceRow],
) -> RuleResult<Option<Vec<String>>> {
    let scene = detail
        .dict_record("ChoiceScenes", scene_id)
        .or_bad_request("当前包没有这个场景")?;
    // An explicit package link wins. NextSceneId is a destination and cannot
    // identify a choice's source. Never guess an outgoing edge by ID + 10.
    let native = scene.list("Choices").map(|list| {
        dtnext_data::record::strings(Some(list))
            .map(str::to_owned)
            .collect()
    });
    let menu = native
        .or_else(|| selection::menu::established_choices(menus, detail, scene_id))
        .or_else(|| menus.get(scene_id));
    if let Some(ids) = &menu {
        RuleError::reject_if(
            ids.iter()
                .any(|id| !choices.iter().any(|row| row.id == *id)),
            "配置的场景选项与当前原包不匹配",
        )?;
    }
    Ok(menu)
}

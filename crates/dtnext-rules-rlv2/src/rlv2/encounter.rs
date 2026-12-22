use super::*;
use dtnext_rules_core::prelude::{RuleError, RuleOptionExt, RuleResult};

/// Projection written to the client and persisted on the scene event. Resolving
/// a choice must use this snapshot, not rebuild the scene or sample its pool.
#[derive(Default)]
pub(super) struct SceneMenu {
    choices: Map<String, Value>,
    additional: Map<String, Value>,
}

impl SceneMenu {
    pub(super) fn insert(&mut self, choice: impl Into<String>, enabled: bool, rewards: Vec<Value>) {
        let choice = choice.into();
        self.choices.insert(choice.clone(), json!(i64::from(enabled)));
        self.additional.insert(choice, json!({ "rewards": rewards }));
    }

    pub(super) fn finish(self, scene_id: &str) -> Value {
        json!({
            "id": scene_id,
            "choices": self.choices,
            "choiceAdditional": self.additional,
            "independent": false,
        })
    }
}

pub(super) struct ProjectedChoice {
    rewards: Vec<Value>,
}

impl ProjectedChoice {
    pub(super) fn select(scene: &Value, id: &str) -> RuleResult<Self> {
        let choices = scene["choices"].as_object().or_bad_request("当前场景没有可选选项")?;
        let selected = choices.get(id).and_then(Value::as_i64)
            .ok_or_else(|| RuleError::bad_request(format!("场景选项不存在：{id}")))?;
        RuleError::reject_if(selected == 0, "该场景选项当前不可选择")?;
        let rewards = scene.get("choiceAdditional")
            .and_then(|additional| additional.get(id))
            .and_then(|choice| choice.get("rewards"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(Self { rewards })
    }

    pub(super) fn first_reward_id(&self) -> Option<&str> {
        self.rewards.first()?.get("id")?.as_str()
    }

    pub(super) fn into_rewards(self) -> Vec<Value> {
        self.rewards
    }
}


pub(super) fn scene_choices(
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
        .or_else(|| rogue_4_story::scene_options(detail, scene_id))
        .or_else(|| rogue_2_story::scene_options(detail, scene_id))
        .or_else(|| rogue_2_events::scene_options(detail, scene_id))
        .or_else(|| rogue_3_exchange::scene_options(detail, scene_id))
        .or_else(|| rogue_3_story::scene_options(detail, scene_id))
        .or_else(|| catalog::menu(scene_id));
    if let Some(ids) = &menu {
        RuleError::reject_if(
            ids.iter()
                .any(|id| !choices.iter().any(|row| row.id == *id)),
            "配置的场景选项与当前原包不匹配",
        )?;
    }
    Ok(menu)
}

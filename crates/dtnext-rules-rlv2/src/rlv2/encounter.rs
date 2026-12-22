use super::*;
use dtnext_rules_core::prelude::{RuleError, RuleOptionExt, RuleResult};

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

// 客户端按 unlock 键判断解锁。尚未确认是否限制时间窗或只允许一种键，兼容变体键和原 storyId。

use dtnext_rules_core::prelude::*;

pub use dtnext_rules_core::tables::DISPLAY_META_TABLE;
pub const STORY_VARIANT_FIELD: &str = "StoryVariantData";
pub const PERFORMANCE_TEMPLATE_PREFIX: &str = "PerformanceStory";

pub fn performance_story_ids(package: Option<&Package>) -> Vec<String> {
    let package = some_or!(package, return Vec::new());
    let root = some_or!(package.root(DISPLAY_META_TABLE), return Vec::new());
    let list = some_or!(root.list(STORY_VARIANT_FIELD), return Vec::new());
    let mut out = Vec::new();
    for entry in list.records() {
        let key = some_or!(entry.str("Key"), continue);
        let value = some_or!(entry.table("Value"), continue);
        let template = some_or!(value.str("Template"), continue);
        if !template.starts_with(PERFORMANCE_TEMPLATE_PREFIX) {
            continue;
        }
        out.push(key.to_string());
        if let Some(story_id) = value.str("StoryId") {
            if !story_id.is_empty() {
                out.push(story_id.to_string());
            }
        }
    }
    out
}

pub fn start_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    story_id: &str,
) -> RuleResult<bool> {
    let id = story_id.trim();
    RuleError::reject_if(id.is_empty(), "未知演出剧情：(空)")?;
    if !performance_story_ids(package)
        .iter()
        .any(|known| known == id)
    {
        return Err(RuleError::bad_request(format!("未知演出剧情：{id}")));
    }
    let path = ["performanceStory", "unlock", id];
    if state.contains(&path) {
        return Ok(false);
    }
    let changed = if !state.contains(&["performanceStory"]) {
        state.set_value(&["performanceStory"], json!({ "unlock": { (id): 1 } }))?
    } else if state.object_len(&["performanceStory", "unlock"]).is_none() {
        state.set_value(&["performanceStory", "unlock"], json!({ (id): 1 }))?
    } else {
        state.set_i64(&path, 1)?
    };
    Ok(changed)
}

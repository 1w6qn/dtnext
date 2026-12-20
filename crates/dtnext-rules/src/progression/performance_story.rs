// 客户端按 unlock 键判断解锁。尚未确认是否限制时间窗或只允许一种键，兼容变体键和原 storyId。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub use dtnext_rules_core::tables::{DISPLAY_META_TABLE, DISPLAY_META_CLASS};
pub const STORY_VARIANT_FIELD: &str = "StoryVariantData";
pub const PERFORMANCE_TEMPLATE_PREFIX: &str = "PerformanceStory";

pub fn performance_story_ids(package: Option<&Package>) -> Vec<String> {
    let Some(package) = package else {
        return Vec::new();
    };
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) else {
        return Vec::new();
    };
    let Some(list) = root.list(STORY_VARIANT_FIELD) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(template) = value.str("Template") else {
            continue;
        };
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
) -> Result<bool, RuleError> {
    let id = story_id.trim();
    if id.is_empty() {
        return Err(RuleError::bad_request("未知演出剧情：(空)"));
    }
    if !performance_story_ids(package)
        .iter()
        .any(|known| known == id)
    {
        return Err(RuleError::bad_request(format!("未知演出剧情：{id}")));
    }
    if state
        .get(&["performanceStory", "unlock"])
        .and_then(|value| value.as_object().map(|unlock| unlock.contains_key(id)))
        .unwrap_or(false)
    {
        return Ok(false);
    }
    write_unlock(state, id)
}

/// op=128 只记录已成功解锁的请求；按接受时的事实恢复，不受后续内容包增删影响。
pub fn replay_start_story(state: &mut PlayerState, story_id: &str) -> Result<bool, RuleError> {
    let id = story_id.trim();
    if id.is_empty() {
        return Err(RuleError::bad_request("未知演出剧情：(空)"));
    }
    write_unlock(state, id)
}

fn write_unlock(state: &mut PlayerState, id: &str) -> Result<bool, RuleError> {
    let root = state.get(&["performanceStory"]);
    let changed = match root {
        Some(root) if root.is_object() => {
            if root.get("unlock").is_some_and(Value::is_object) {
                state.set_i64(&["performanceStory", "unlock", id], 1)?
            } else {
                state.set_value(&["performanceStory", "unlock"], json!({ (id): 1 }))?
            }
        }
        _ => state.set_value(&["performanceStory"], json!({ "unlock": { (id): 1 } }))?,
    };
    Ok(changed)
}

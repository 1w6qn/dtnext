//! /performanceStory/startStory —— 演出剧情开始（解锁标记）。
//!
//! 依据：官方 DisplayMetaTable.storyVariantData；客户端 PerformanceStoryRequest.storyId
//! 与 PlayerDataModel.HasVariantStoryUnlocked（按 unlock.ContainsKey 判断）。
//! 白名单保留演出变体键和原 storyId 的既有兼容范围；反编译的同步／门控方法未完整恢复，
//! 尚不能确认线上是否只接受其中一种键或校验时间窗，不从参考服务端推定这些条件。
//! 成功只写 unlock[id] = 1；已有键不改写。WAL 重放恢复已提交的写入，不重新查当前内容包。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub const DISPLAY_META_TABLE: &str = "display_meta_table";
pub const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";
pub const STORY_VARIANT_FIELD: &str = "StoryVariantData";
pub const PERFORMANCE_TEMPLATE_PREFIX: &str = "PerformanceStory";

/// 演出剧情 id 集合（变体键 + storyId）；数据缺失时为空集（调用方 fail-closed）。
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

/// 开始演出剧情：校验登记后写 performanceStory.unlock[storyId] = 1。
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
/// 旧 WAL 可能曾把已有非 1 标记改成 1，仍需重放这一实际写入。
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

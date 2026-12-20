// CG 收藏通过独立接口读取，不能进入玩家全量或增量。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_set};
use crate::RuleError;

pub use dtnext_rules_core::stage::STAGE_TABLE as CG_TABLE;
pub const CG_CONTAINER: &str = "CgGalleryCgs";
const COLLECTION_KEY: &str = "cgCollection";

pub fn cg_collection(state: &mut PlayerState) -> Vec<String> {
    ext_get(state, &[COLLECTION_KEY])
        .and_then(|value| value.as_array().cloned())
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn add_cg_collection(
    state: &mut PlayerState,
    package: &Package,
    cg_id: &str,
) -> Result<Vec<String>, RuleError> {
    let cg_id = cg_id.trim();
    if cg_id.is_empty() {
        return Err(RuleError::bad_request("缺少 CG id"));
    }
    if package.record(CG_TABLE, CG_CONTAINER, cg_id).is_none() {
        return Err(RuleError::bad_request("未知 CG"));
    }
    let mut list = cg_collection(state);
    if !list.iter().any(|id| id == cg_id) {
        list.push(cg_id.to_string());
        ext_set(state, &[COLLECTION_KEY], json!(list))?;
    }
    Ok(list)
}

pub fn remove_cg_collection(
    state: &mut PlayerState,
    cg_id: &str,
) -> Result<Vec<String>, RuleError> {
    let cg_id = cg_id.trim();
    if cg_id.is_empty() {
        return Err(RuleError::bad_request("缺少 CG id"));
    }
    let mut list = cg_collection(state);
    if let Some(index) = list.iter().position(|id| id == cg_id) {
        list.remove(index);
        ext_set(state, &[COLLECTION_KEY], json!(list))?;
    }
    Ok(list)
}

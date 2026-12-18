//! CG 收藏（`/cg/getCgCollection`、`addCgCollection`、`removeCgCollection`）。
//!
//! 收藏列表是服务器侧独立数据，不属于玩家公开存档；两份参考实现均如此
//! （DoctorateTs `cg-store.ts` 与 opendoctoratepy `server/user.py` 的 `cgList`）。
//! 本仓保存到隐藏分区 `dnExt.cgCollection`，按添加顺序去重，不进入全量／delta。
//! 新增时按内容包 `stage_table.CgGalleryCgs` 校验 CG id；移除保持幂等。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_set};
use crate::RuleError;

pub use dtnext_rules_core::stage::STAGE_TABLE as CG_TABLE;
pub const CG_CONTAINER: &str = "CgGalleryCgs";
const COLLECTION_KEY: &str = "cgCollection";

/// 当前收藏列表（按添加顺序）。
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

/// 收藏一个 CG；未知 id 拒绝，重复添加幂等。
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

/// 取消收藏；未收藏时幂等。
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

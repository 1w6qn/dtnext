use dtnext_rules_core::prelude::RuleError;

// A named pool in a buff or scene is a reference, not a membership/weight
// table. Item rarity alone does not establish the authoritative distribution.
pub(in crate::rlv2) fn missing(pool: &str) -> RuleError {
    RuleError::bad_request(format!("当前原包没有黑流树海奖励池 {pool} 的成员与抽取权重，未执行该操作"))
}

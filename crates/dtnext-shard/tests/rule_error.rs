//! 规则层/分片动态错误 → HTTP 响应的信封由契约模板生成（B 第十一步）。

use dtnext_rules::RuleError;
use dtnext_shard::ShardError;

#[test]
fn rule_errors_use_contract_templates() {
    let bad = ShardError::from(RuleError::bad_request("物品不足：碳素"));
    assert_eq!(bad.status, 400);
    assert_eq!(
        bad.body.as_ref(),
        "{\"status\":1,\"msg\":\"物品不足：碳素\",\"code\":\"BAD_REQUEST\"}".as_bytes()
    );

    let internal = ShardError::from(RuleError::internal("状态损坏"));
    assert_eq!(internal.status, 500);
    assert_eq!(
        internal.body.as_ref(),
        "{\"status\":1,\"msg\":\"状态损坏\",\"code\":\"INTERNAL_ERROR\"}".as_bytes()
    );

    // 动态文案里的引号/反斜杠不会破坏 JSON。
    let quoted = ShardError::from(RuleError::bad_request("say \"hi\" \\ ok"));
    let parsed: serde_json::Value = serde_json::from_slice(&quoted.body).expect("valid json");
    assert_eq!(parsed["msg"], "say \"hi\" \\ ok");
    assert_eq!(parsed["code"], "BAD_REQUEST");
}

#[test]
fn shard_dynamic_errors_use_contract_templates() {
    let unavailable = ShardError::unavailable("内容包未加载");
    assert_eq!(unavailable.status, 503);
    assert_eq!(
        unavailable.body.as_ref(),
        "{\"status\":503,\"msg\":\"内容包未加载\"}".as_bytes()
    );

    let internal = ShardError::internal("boom");
    assert_eq!(internal.status, 500);
    assert_eq!(internal.body.as_ref(), "{\"status\":500,\"msg\":\"boom\"}".as_bytes());
}

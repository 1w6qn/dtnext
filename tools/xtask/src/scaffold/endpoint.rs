use super::{Draft, Plan};
use anyhow::{Context, Result, ensure};
use contract_gen::{Contracts, Route, UpdateContext, UpdateShape, handler_variant};
use serde_json::{Value, json};
use std::fs;

fn declaration(route: &Route<'_>) -> Result<Value> {
    let mut root: Value = serde_json::from_slice(&fs::read(route.file)?)?;
    let take = |rows: &mut Vec<Value>| {
        rows.iter_mut()
            .find(|r| r["path"] == route.path && r["method"] == route.method)
            .map(Value::take)
    };
    let mut row = match &mut root {
        Value::Array(rows) => take(rows),
        Value::Object(sections) => sections
            .values_mut()
            .filter_map(Value::as_array_mut)
            .find_map(take),
        _ => None,
    }
    .context("找不到契约原始声明")?;
    if row["body"].is_object() && row["body"]["fields"].is_null() {
        row["body"]["fields"] = json!([]);
    }
    ensure!(
        route.envelope == "delta"
            && row["auth"] != false
            && row["input"].is_null()
            && row["body"]["fields"].is_array()
            && (!route.implemented || row["response_fields"].is_array()),
        "{} 需要手写适配。仅支持鉴权、使用契约默认请求及响应编码的 POST delta 端点",
        route.path
    );
    Ok(row)
}

pub(super) fn contract(
    contracts: &Contracts,
    plan: &Plan<'_>,
    from: Option<&str>,
    draft: &mut Draft,
) -> Result<UpdateShape> {
    let (path, domain, action) = (&plan.path, &plan.domain, &plan.action);
    let route = plan.route.as_ref();
    let existing = route.map(declaration).transpose()?;
    if let Some(route) = route.filter(|route| route.implemented) {
        ensure!(from.is_none(), "路径 {path} 已存在，不能用 --from 替换契约");
        let row = existing.context("找不到已实现的契约")?;
        ensure!(
            row.get("status").is_none_or(|status| status.as_u64() == Some(200)),
            "{path} 的成功状态码不是 200，契约为此端点保留手写绑定"
        );
        println!(
            "读取 {}，{path} 已有声明，模板仅供参考。",
            route.file.display()
        );
        draft
            .files
            .push(("contract.json", serde_json::to_string_pretty(&row)?));
        return contracts.update_shape(row);
    }
    let stem = format!("{}{}", handler_variant(domain), handler_variant(action));
    let mut template = if let Some(from) = from {
        let route = contracts
            .routes()
            .find(|r| r.method == "POST" && r.path == from && r.implemented)
            .with_context(|| format!("找不到已实现的 POST 端点 {from}"))?;
        println!("字段布局借自 {from}，请按 {path} 的客户端和抓包核对。");
        Some(declaration(&route)?)
    } else {
        println!("未指定模板，仅含 delta 的响应和新路径的空请求需按客户端补齐。");
        None
    };
    let mut row = existing.unwrap_or_else(|| {
        json!({
            "path": path, "method": "POST",
            "request": format!("{stem}Request"), "response": format!("{stem}Response"),
            "envelope": "delta", "state": "planned",
            "body": template.as_mut().map(|t| t["body"].take())
                .unwrap_or_else(|| json!({"mode":"strict-object","fields":[]})),
        })
    });
    let fields = template
        .map(|mut t| t["response_fields"].take())
        .unwrap_or_else(|| json!(["delta"]));
    let activation = json!({
        "state":"implemented", "handler":format!("{domain}::{action}"), "response_fields": fields
    });
    println!(
        "先核对服务码、类型映射与 contract.json。业务完成后才合并 activation.json 并重新生成契约。"
    );
    draft
        .files
        .push(("contract.json", serde_json::to_string_pretty(&row)?));
    draft.files.push((
        "activation.json",
        serde_json::to_string_pretty(&activation)?,
    ));
    let Value::Object(activation) = activation else {
        unreachable!()
    };
    row.as_object_mut()
        .context("契约声明必须为对象")?
        .extend(activation);
    contracts.update_shape(row)
}

pub(super) fn render(
    shape: &UpdateShape,
    domain: &str,
    action: &str,
    policy: Option<&str>,
    rule: &mut String,
) -> String {
    let command = handler_variant(action);
    let UpdateShape { command: fields, outcome: output, update } = shape;
    let context = match update.context {
        UpdateContext::Plain => "",
        UpdateContext::Uid => "\n    _uid: &str,",
        UpdateContext::Seed => "\n    _seed: u64,",
        UpdateContext::Battle | UpdateContext::Training => "\n    _battle_id: String,",
    };
    rule.push_str(&format!("\npub struct {command} {{\n{fields}}}\n"));
    let mut outcome = if output.is_empty() {
        "()".to_owned()
    } else {
        rule.push_str(&format!("\npub struct {command}Outcome {{\n{output}}}\n"));
        format!("{command}Outcome")
    };
    if update.receipt {
        outcome = format!("serde_json::Result<{outcome}>");
    }
    rule.push_str(&format!(
        r#"
pub fn {action}(
    _player: crate::PlayerEdit<'_>,
    _package: &Package,
    _now: i64,
    _command: {command},{context}
) -> RuleResult<{outcome}> {{
    Err(RuleError::internal("TODO 实现 {domain}::{action} 的规则、状态变更与结果"))
}}
"#
    ));
    match policy {
        Some(policy) => format!("crate::server::bindings::bind_update! {{ {domain}::{action}, {policy} }}\n"),
        None => String::new(),
    }
}

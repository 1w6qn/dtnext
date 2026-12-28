use super::{Draft, Plan};
use anyhow::{Context, Result, bail, ensure};
use contract_gen::{CommandField, CommandRead, Contracts, Route, UpdateBinding, UpdateContext};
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
            && (!route.implemented || row["response_layout"]["fields"].is_array()),
        "{} 需要手写适配。仅支持鉴权、使用契约默认请求及响应编码的 POST delta 端点",
        route.path
    );
    Ok(row)
}

fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| part[..1].to_ascii_uppercase() + &part[1..])
        .collect()
}

pub(super) fn contract(
    contracts: &Contracts,
    plan: &Plan<'_>,
    from: Option<&str>,
    draft: &mut Draft,
) -> Result<Value> {
    let (path, domain, action) = (&plan.path, &plan.domain, &plan.action);
    let route = plan.route.as_ref();
    let existing = route.map(declaration).transpose()?;
    if let Some(route) = route.filter(|route| route.implemented) {
        ensure!(from.is_none(), "路径 {path} 已存在，不能用 --from 替换契约");
        let row = existing.context("找不到已实现的契约")?;
        println!(
            "读取 {}，{path} 已有声明，模板仅供参考。",
            route.file.display()
        );
        draft
            .files
            .push(("contract.json", serde_json::to_string_pretty(&row)?));
        return Ok(row);
    }
    let stem = format!("{}{}", pascal(domain), pascal(action));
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
            "path": path, "service": path.trim_start_matches('/'), "method": "POST",
            "request": format!("{stem}Request"), "response": format!("{stem}Response"),
            "envelope": "delta", "auth": true, "state": "planned",
            "body": template.as_mut().map(|t| t["body"].take())
                .unwrap_or_else(|| json!({"mode":"strict-object","fields":[]})),
        })
    });
    let fields = template
        .map(|mut t| t["response_layout"]["fields"].take())
        .unwrap_or_else(|| json!([{"name":"playerDataDelta","kind":"delta"}]));
    let activation = json!({
        "state":"implemented", "handler":format!("{domain}::{action}"), "response_layout":{"fields": fields}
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
    Ok(row)
}

fn field_type(field: &Value, via: CommandRead) -> Result<String> {
    if via == CommandRead::Parse {
        return Ok("i64".into());
    }
    if via == CommandRead::NonZero {
        return Ok("bool".into());
    }
    if via == CommandRead::NonNull {
        return Ok("Option<serde_json::Value>".into());
    }
    let ty = match field["ty"].as_str().context("缺少请求字段类型")? {
        "string" | "string-or-integer" | "string-or-number" => "String",
        "string-or-null" if matches!(via, CommandRead::OrDefault | CommandRead::Required) => "String",
        "string-or-null" => return Ok("Option<String>".into()),
        "i64" => "i64",
        "bool" => "bool",
        "i64-list" => "Vec<i64>",
        "string-list" => "Vec<String>",
        "i64-items" => "Vec<Option<i64>>",
        "string-items" => "Vec<Option<String>>",
        "json" => return Ok("serde_json::Value".into()),
        other => bail!("不支持的请求字段类型 {other}"),
    };
    Ok(if field["required"] == true || matches!(via, CommandRead::OrDefault | CommandRead::Required) {
        ty.to_owned()
    } else {
        format!("Option<{ty}>")
    })
}

pub(super) fn render(
    row: &Value,
    domain: &str,
    action: &str,
    policy: Option<&str>,
    rule: &mut String,
) -> Result<String> {
    let command = pascal(action);
    let mut fields = String::new();
    for field in row["body"]["fields"].as_array().context("缺少请求字段")? {
        let projection: CommandField = field
            .get("command")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        if projection.via == CommandRead::Skip {
            continue;
        }
        let source = field["name"].as_str().context("缺少请求字段名")?;
        let name = projection.name.as_deref().unwrap_or(source);
        let ty = field_type(field, projection.via)?;
        fields.push_str(&format!("    pub {name}: {ty},\n"));
    }
    let update: UpdateBinding = row
        .get("update")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let context = match update.context {
        UpdateContext::Plain => "",
        UpdateContext::Uid => "\n    _uid: &str,",
        UpdateContext::Seed => "\n    _seed: u64,",
        UpdateContext::Battle | UpdateContext::Training => "\n    _battle_id: String,",
    };
    let mut output = String::new();
    let mut activity_id = update.force_activity.is_some();
    for field in row["response_layout"]["fields"].as_array().context("缺少响应字段")? {
        let name = field["name"].as_str().context("缺少响应字段名")?;
        let ty = match field["kind"].as_str().context("缺少响应字段类型")? {
            "delta" => continue,
            kind @ ("i64" | "bool") => kind,
            "json" if activity_id && name == "activity_id" => {
                activity_id = false;
                "String"
            }
            "json" => "serde_json::Value",
            "optional-json" => "Option<serde_json::Value>",
            other => bail!("不支持的响应字段类型 {other}"),
        };
        output.push_str(&format!("    pub {name}: {ty},\n"));
    }
    if activity_id {
        output.push_str("    pub activity_id: String,\n");
    }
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
    Ok(match policy {
        Some(policy) => format!("crate::bindings::bind_update! {{ {domain}::{action}, {policy} }}\n"),
        None => String::new(),
    })
}

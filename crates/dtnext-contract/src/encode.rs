//! 响应体编码运行时：contract-gen 生成的 \`response\` 模块只声明字段与顺序，
//! 具体的 JSON 拼装/转义规则在这里实现，避免每个端点手写一遍花括号与逗号。
//!
//! 字段种类（由 manifest 的 \`response.fields[].kind\` 决定）：
//! - \`i64\`：十进制整数；
//! - \`bool\`：\`true\`/\`false\`；
//! - \`json\`：调用方给已经序列化好的 JSON 片段（数组/对象/空对象 \`{}\`），按原样嵌入；
//! - \`delta\`：调用方给 **去掉最外层大括号** 的增量（\`"modified":{...},"deleted":{...}\`），
//!   编码为 \`"<name>":{<inner>}\`。空增量用 [\`EMPTY_DELTA\`]。

/// 空增量内层：与旧实现逐字节一致（\`"playerDataDelta":{"modified":{},"deleted":{}}\`）。
pub const EMPTY_DELTA: &[u8] = br#""modified":{},"deleted":{}"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part<'a> {
    I64(i64),
    Bool(bool),
    Json(&'a [u8]),
    Delta(&'a [u8]),
}

/// 按声明顺序拼出 \`{"name":value,...}\`。
///
/// 字段名来自契约（生成期已校验为标识符/已知 JSON 名），不再做转义；
/// 值由调用方保证是合法 JSON 片段。
pub fn body(parts: &[(&str, Part<'_>)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + parts.len() * 16);
    out.push(b'{');
    for (index, (name, part)) in parts.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.push(b'"');
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"\":");
        match part {
            Part::I64(value) => out.extend_from_slice(value.to_string().as_bytes()),
            Part::Bool(value) => out.extend_from_slice(if *value { b"true" } else { b"false" }),
            Part::Json(raw) => out.extend_from_slice(raw),
            Part::Delta(inner) => {
                out.push(b'{');
                out.extend_from_slice(inner);
                out.push(b'}');
            }
        }
    }
    out.push(b'}');
    out
}

/// 把模板里的 `{msg}` 替换为 JSON 转义后的文案（用于错误响应的动态 msg）。
///
/// 模板本身是合法 JSON（`{msg}` 位于字符串字面量内）；转义规则与 `serde_json` 一致：
/// 引号/反斜杠/控制字符转义，非 ASCII 原样保留。
pub fn fill_template(template: &str, msg: &str) -> Vec<u8> {
    let quoted = serde_json::to_string(msg).unwrap_or_else(|_| "\"\"".to_string());
    let inner = &quoted[1..quoted.len().saturating_sub(1)];
    template.replace("{msg}", inner).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_delta_matches_the_legacy_bytes() {
        let encoded = body(&[("playerDataDelta", Part::Delta(EMPTY_DELTA))]);
        assert_eq!(
            encoded,
            br#"{"playerDataDelta":{"modified":{},"deleted":{}}}"#
        );
    }

    #[test]
    fn parts_keep_declared_order_and_scalar_forms() {
        let encoded = body(&[
            ("ts", Part::I64(1_760_000_000)),
            ("result", Part::Json(b"{}")),
            ("change", Part::Bool(false)),
            ("playerDataDelta", Part::Delta(br#""modified":{"a":1},"deleted":{}"#)),
        ]);
        assert_eq!(
            encoded,
            br#"{"ts":1760000000,"result":{},"change":false,"playerDataDelta":{"modified":{"a":1},"deleted":{}}}"#
        );
    }

    #[test]
    fn delta_inner_is_embedded_without_extra_quotes() {
        let encoded = body(&[("playerDataDelta", Part::Delta(br#""modified":{"x":{"y":[1,2]}},"deleted":{}"#))]);
        let parsed: serde_json::Value = serde_json::from_slice(&encoded).expect("valid json");
        assert_eq!(parsed["playerDataDelta"]["modified"]["x"]["y"][1], 2);
    }

    #[test]
    fn fill_template_escapes_messages_as_json_strings() {
        assert_eq!(
            fill_template(r#"{"status":503,"msg":"{msg}"}"#, "boom"),
            br#"{"status":503,"msg":"boom"}"#
        );
        assert_eq!(
            fill_template(r#"{"msg":"{msg}"}"#, "say \"hi\"\\now"),
            br#"{"msg":"say \"hi\"\\now"}"#
        );
        let unicode = fill_template(r#"{"msg":"{msg}"}"#, "未知干员实例");
        assert_eq!(unicode, "{\"msg\":\"未知干员实例\"}".as_bytes());
    }
}

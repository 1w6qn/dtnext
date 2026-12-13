//! 响应体编码运行时：contract-gen 生成的 \`response\` 模块只声明字段与顺序，
//! 具体的 JSON 拼装/转义规则在这里实现，避免每个端点手写一遍花括号与逗号。
//!
//! 字段种类（由 manifest 的 \`response.fields[].kind\` 决定）：
//! - \`i64\`：十进制整数；
//! - \`bool\`：\`true\`/\`false\`；
//! - \`json\`：调用方给已经序列化好的 JSON 片段（数组/对象/空对象 \`{}\`），按原样嵌入；
//! - \`optional-json\`：序列化好的 JSON 片段，\`None\` 时省略整个字段；
//! - \`delta\`：调用方给 **去掉最外层大括号** 的增量（\`"modified":{...},"deleted":{...}\`），
//!   编码为 \`"<name>":{<inner>}\`。空增量用 [\`EMPTY_DELTA\`]。

/// 空增量内层：与旧实现逐字节一致（\`"playerDataDelta":{"modified":{},"deleted":{}}\`）。
pub const EMPTY_DELTA: &[u8] = br#""modified":{},"deleted":{}"#;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part<'a> {
    I64(i64),
    Bool(bool),
    Json(&'a [u8]),
    OptionalJson(Option<&'a [u8]>),
    Delta(&'a [u8]),
}

/// 按声明顺序拼出 \`{"name":value,...}\`。
///
/// 字段名来自契约（生成期已校验为标识符/已知 JSON 名），不再做转义；
/// 值由调用方保证是合法 JSON 片段。
pub fn body(parts: &[(&str, Part<'_>)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + parts.len() * 16);
    out.push(b'{');
    let fields = parts
        .iter()
        .filter(|(_, part)| !matches!(part, Part::OptionalJson(None)));
    for (index, (name, part)) in fields.enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.push(b'"');
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b"\":");
        match part {
            Part::I64(value) => out.extend_from_slice(value.to_string().as_bytes()),
            Part::Bool(value) => out.extend_from_slice(if *value { b"true" } else { b"false" }),
            Part::Json(raw) | Part::OptionalJson(Some(raw)) => out.extend_from_slice(raw),
            Part::OptionalJson(None) => unreachable!(),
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

#[derive(Clone, Copy)]
pub enum PayCreateVersion {
    V1,
    V2,
}

impl PayCreateVersion {
    pub fn body(self, result: i64, id: &[u8], params: &[u8], message: &[u8]) -> Vec<u8> {
        match self {
            Self::V1 => crate::response::pay_create_order_body(result, id, params, b"[]", false, message),
            Self::V2 => crate::response::pay_create_order_v2_body(result, id, params, b"[]", 0, message),
        }
    }
}

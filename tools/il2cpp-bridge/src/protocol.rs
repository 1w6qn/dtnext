//! JSON-RPC 协议：一行一个 JSON 对象。
//!
//! 请求：`{"id":1,"op":"read_field","class":"0x7fff...","field":"m_data","object":"0x..."}`。
//! 响应：`{"id":1,"ok":true,"data":{...}}` 或 `{"id":1,"ok":false,"error":"..."}`。
//!
//! 指针统一用十六进制字符串或整数（`u64`）传，客户端不必知道宿主是不是 64 位。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::host::Arg;

/// 请求。
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Request {
    pub id: u64,
    pub op: String,
    /// 类指针（十六进制字符串或整数）。
    pub class: Option<u64>,
    /// 对象指针（`None` = 静态字段/静态方法）。
    pub object: Option<u64>,
    pub field: Option<String>,
    pub method: Option<String>,
    pub name: Option<String>,
    pub namespace: Option<String>,
    pub image: Option<String>,
    pub argc: Option<i32>,
    /// 写入用的十六进制字节（`"0a0b"`）。
    pub hex: Option<String>,
    /// 调用参数（见 [`Arg::from_json`]）。
    pub args: Vec<serde_json::Value>,
    /// `hook_method`：是否先调用原方法（需要能搬移入口指令），再决定返回值。
    pub call_original: Option<bool>,
    /// `events`：最多返回多少条（默认 100，处理时再 clamp）。
    pub limit: Option<u64>,
    /// `events`：只返回 seq 大于它的新事件。
    pub since: Option<u64>,
    /// `events`：按事件类型过滤（log / warning / error / status …）。
    pub kind: Option<String>,
    /// `lua_eval`：要执行的 Lua 源码。
    pub code: Option<String>,
    /// `lua_eval`：chunk 名（报错定位用）。
    pub chunk: Option<String>,
    /// `lua_eval`：true = 在调用线程立即执行（独立宿主调试用；游戏里不要用）。
    pub now: Option<bool>,
}

impl Default for Request {
    fn default() -> Self {
        Request {
            id: 0,
            op: String::new(),
            class: None,
            object: None,
            field: None,
            method: None,
            name: None,
            namespace: None,
            image: None,
            argc: None,
            hex: None,
            args: Vec::new(),
            call_original: None,
            limit: None,
            since: None,
            kind: None,
            code: None,
            chunk: None,
            now: None,
        }
    }
}

impl Request {
    /// 从一行 JSON 解析；指针字段接受字符串（`"0x..."`）或整数。
    pub fn from_line(line: &str) -> Result<Request> {
        let value: serde_json::Value = dtnext_json::from_str(line).context("请求不是合法 JSON")?;
        Self::from_value(value)
    }

    /// 从 JSON 值解析。
    pub fn from_value(value: serde_json::Value) -> Result<Request> {
        let obj = value.as_object().context("请求必须是 JSON 对象")?;
        let op = obj
            .get("op")
            .and_then(|v| v.as_str())
            .context("请求缺少字符串字段 op")?
            .to_string();
        let id = obj.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let class = obj.get("class").map(parse_u64).transpose()?;
        let object = obj.get("object").map(parse_u64).transpose()?;
        let field = string_field(obj, "field")?;
        let method = string_field(obj, "method")?;
        let name = string_field(obj, "name")?;
        let namespace = string_field(obj, "namespace")?;
        let image = string_field(obj, "image")?;
        let hex = string_field(obj, "hex")?;
        let argc = obj.get("argc").and_then(|v| v.as_i64()).map(|v| v as i32);
        let args = obj
            .get("args")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let call_original = obj.get("call_original").and_then(|v| v.as_bool());
        let limit = obj.get("limit").and_then(|v| v.as_u64());
        let since = obj.get("since").and_then(|v| v.as_u64());
        let kind = string_field(obj, "kind")?;
        let code = string_field(obj, "code")?;
        let chunk = string_field(obj, "chunk")?;
        let now = obj.get("now").and_then(|v| v.as_bool());
        Ok(Request {
            id,
            op,
            class,
            object,
            field,
            method,
            name,
            namespace,
            image,
            argc,
            hex,
            args,
            call_original,
            limit,
            since,
            kind,
            code,
            chunk,
            now,
        })
    }

    /// 解析调用参数。
    pub fn parse_args(&self) -> Result<Vec<Arg>> {
        self.args.iter().map(Arg::from_json).collect()
    }
}

fn string_field(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<String>> {
    match obj.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => bail!("字段 {key} 必须是字符串"),
    }
}

/// 解析 `u64` 指针：接受 `"0x..."`/`"123"` 字符串或 JSON 整数。
pub fn parse_u64(value: &serde_json::Value) -> Result<u64> {
    match value {
        serde_json::Value::Number(n) => n.as_u64().context("指针必须是 u64"),
        serde_json::Value::String(s) => parse_hex_u64(s),
        _ => bail!("指针必须是字符串或整数"),
    }
}

/// 解析 `0x` 前缀或十进制字符串。
pub fn parse_hex_u64(s: &str) -> Result<u64> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).with_context(|| format!("不是合法的十六进制数：{s}"))
    } else {
        s.parse::<u64>()
            .with_context(|| format!("不是合法的十进制数：{s}"))
    }
}

/// 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(id: u64, data: serde_json::Value) -> Response {
        Response {
            id,
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(id: u64, error: impl Into<String>) -> Response {
        Response {
            id,
            ok: false,
            data: None,
            error: Some(error.into()),
        }
    }

    pub fn to_line(&self) -> String {
        serde_json::to_string(self).expect("响应总能序列化")
    }
}

impl Arg {
    /// 从 JSON 解析一个调用参数。
    ///
    /// 支持的写法：`null` / `true` / `"文本"` / 整数（按有符号 64 位传） /
    /// 小数（按 f64 传）/ 显式对象 `{"i4":1}`、`{"i8":1}`、`{"u8":1}`、
    /// `{"r4":1.5}`、`{"r8":1.5}`、`{"str":"x"}`、`{"ptr":"0x1234"}`。
    pub fn from_json(value: &serde_json::Value) -> Result<Arg> {
        match value {
            serde_json::Value::Null => Ok(Arg::Null),
            serde_json::Value::Bool(b) => Ok(Arg::Bool(*b)),
            serde_json::Value::String(s) => Ok(Arg::Str(s.clone())),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(Arg::I8(i))
                } else if let Some(f) = n.as_f64() {
                    Ok(Arg::R8(f))
                } else {
                    bail!("不支持的数字：{n}")
                }
            }
            serde_json::Value::Object(obj) => {
                if let Some(v) = obj.get("i4") {
                    return Ok(Arg::I4(v.as_i64().context("i4 需要整数")? as i32));
                }
                if let Some(v) = obj.get("i8") {
                    return Ok(Arg::I8(v.as_i64().context("i8 需要整数")?));
                }
                if let Some(v) = obj.get("u8") {
                    return Ok(Arg::U8(
                        v.as_u64()
                            .or_else(|| v.as_str().and_then(|s| parse_hex_u64(s).ok()))
                            .context("u8 需要整数或十六进制字符串")?,
                    ));
                }
                if let Some(v) = obj.get("r4") {
                    return Ok(Arg::R4(v.as_f64().context("r4 需要数字")? as f32));
                }
                if let Some(v) = obj.get("r8") {
                    return Ok(Arg::R8(v.as_f64().context("r8 需要数字")?));
                }
                if let Some(v) = obj.get("str") {
                    return Ok(Arg::Str(v.as_str().context("str 需要字符串")?.to_string()));
                }
                if let Some(v) = obj.get("ptr") {
                    return Ok(Arg::Ptr(parse_u64(v)?));
                }
                bail!("不认识的对象参数：{obj:?}")
            }
            other => bail!("不支持的参数类型：{other}"),
        }
    }
}

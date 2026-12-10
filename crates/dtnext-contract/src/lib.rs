//! 协议契约：默认提供请求与响应，routes 启用 HTTP 路由，catalog 启用审计索引。
//! 端点表由 tools/contract-gen 按 contracts/endpoints.json 索引汇总各域清单生成，
//! 客户端全量 ServiceCode 面由 contracts/service-codes.json 生成到 `generated::surface`，
//! 客户端路径 -> 请求/响应类映射由 contracts/type-map.json 生成到 `generated::types`。
//!
//! 目标（design §6）：请求/响应类型、校验器、编码器都由客户端契约生成；
//! 当前已生成端点表、请求体解析（含值域校验）、路由/handler 注册表、响应体编码器、统一错误响应（含 {msg}
//! 动态模板）、业务 result 码、服务码覆盖表与类型映射表。

pub mod body;
pub mod encode;
pub mod generated;
#[cfg(feature = "routes")]
pub mod query;
pub mod time_response;

pub use body::{Body, BodyError, BodyMode};
pub use generated::{errors, request, response, results};

#[cfg(feature = "routes")]
pub use generated::{
    all, find_by_path, find_by_service, find_endpoint, implemented, Endpoint,
    handler, EnvelopeKind, GetRoute, Method, PostRoute, Route,
};

#[cfg(feature = "catalog")]
pub use generated::{surface, types};

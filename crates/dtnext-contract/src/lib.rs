//! 协议契约：默认提供请求与响应，routes 启用 HTTP 路由，catalog 启用审计索引。
//! 端点表由 tools/contract-gen 按 contracts/endpoints.json 索引汇总各域清单生成，
//! 客户端全量 ServiceCode 面由 contracts/service-codes.json 生成到 `generated::surface`，
//! 客户端路径 -> 请求/响应类映射由 contracts/type-map.json 生成到 `generated::types`。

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

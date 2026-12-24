//! 协议契约：默认提供请求与响应，routes 启用 HTTP 路由，catalog 启用审计索引。

pub mod body;
pub mod encode;
pub mod generated;
mod messages;
#[cfg(feature = "routes")]
pub mod query;
pub mod time_response;
pub mod web_portal;

pub use body::{Body, BodyError, BodyMode};
pub use generated::{errors, request, response, results};

#[cfg(feature = "routes")]
pub use generated::{
    all, find_by_path, find_by_service, find_endpoint, implemented, Endpoint,
    handler, EnvelopeKind, GetRoute, Method, PostRoute, Route, WEB_PORTAL_ENDPOINTS,
};

#[cfg(feature = "catalog")]
pub use generated::{surface, types};

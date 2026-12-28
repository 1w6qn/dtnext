//! 默认提供请求与响应。启用 routes 后提供按 HTTP 方法分开的路由表。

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
    find_get, find_post, handler, Endpoint, GetRoute, PostRoute, WEB_PORTAL_ENDPOINTS,
};

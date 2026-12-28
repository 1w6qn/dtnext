mod contract;

pub use contract::{handler_variant, Contracts, Route, UpdateContext, UpdateShape};

pub fn normalize_path(raw: &str) -> String {
    let path = raw.trim();
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

mod contract;

pub use contract::{CommandField, CommandRead, Contracts, Route, UpdateBinding, UpdateContext};

pub fn normalize_path(raw: &str) -> String {
    let path = raw.trim();
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

pub mod arkhub;
pub mod assets;
pub mod autochess;
mod bindings;
pub mod capture;
pub mod enemy_duel;
mod frame;
mod gallery;
mod gateway_address;
pub mod multiplay;
mod multiplay_transport;
pub mod multiplay_v3;
mod multipart;
mod user_accounts;
pub use user_accounts::provision_from_reader as provision_user_from_reader;
pub mod server;
pub mod plugin_delivery;
pub mod state;

pub use capture::Capture;
pub use state::{AuthMode, ServerState};

async fn accept(
    listener: &tokio::net::TcpListener,
) -> std::io::Result<(tokio::net::TcpStream, std::net::SocketAddr)> {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};

    loop {
        match listener.accept().await {
            // 对端在 accept 完成前断开，不应终止监听及同一任务下的所有会话。
            Err(err) if matches!(err.kind(), ConnectionAborted | ConnectionReset | Interrupted) => {
                tokio::task::yield_now().await;
            }
            result => return result,
        }
    }
}

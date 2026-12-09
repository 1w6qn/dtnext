//! Local control-plane client; never sends a bearer token outside loopback.
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use http::{Method, Request, header};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::{io::Read, net::SocketAddr, path::Path, time::Duration};
use tokio::net::TcpStream;

fn read_token(path: &Path) -> Result<String> {
    let mut token = String::new();
    std::fs::File::open(path)
        .context("open admin token file")?
        .take(1025)
        .read_to_string(&mut token)
        .context("read admin token file")?;
    let trimmed = token.trim();
    ensure!(
        token.len() <= 1024 && trimmed.len() >= 32 && trimmed.bytes().all(|b| b.is_ascii_graphic()),
        "invalid admin token file"
    );
    Ok(trimmed.to_owned())
}

pub async fn request(
    addr: SocketAddr,
    token_file: &Path,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    ensure!(
        addr.ip().is_loopback() && addr.port() != 0,
        "admin address must be a loopback IP and nonzero port"
    );
    let token = read_token(token_file)?;
    tokio::time::timeout(Duration::from_secs(5), async {
        let socket = TcpStream::connect(addr)
            .await
            .context("connect to local admin server")?;
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(TokioIo::new(socket)).await?;
        let connection = tokio::spawn(conn);
        let result = async {
            let method = Method::from_bytes(method.as_bytes())?;
            let mut req = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, addr.to_string())
                .header(header::CONNECTION, "close");
            let mut auth = header::HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| anyhow::anyhow!("invalid authorization token"))?;
            auth.set_sensitive(true);
            req = req.header(header::AUTHORIZATION, auth);
            if body.is_some() {
                req = req.header(header::CONTENT_TYPE, "application/json");
            }
            let bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
            let response = sender.send_request(req.body(Full::new(bytes))?).await?;
            let status = response.status();
            let data = Limited::new(response.into_body(), 256 * 1024)
                .collect()
                .await
                .map_err(|_| anyhow::anyhow!("admin response too large or incomplete"))?
                .to_bytes();
            let value: Value = dtnext_json::from_slice(&data).with_context(|| {
                format!("admin server returned {status} without a valid JSON response")
            })?;
            ensure!(
                status.is_success() && value["ok"] == true,
                "admin request failed ({status}): {value}"
            );
            Ok(value)
        }
        .await;
        connection.abort();
        result
    })
    .await
    .context("admin request timed out; inspect current room state before retrying writes")?
}

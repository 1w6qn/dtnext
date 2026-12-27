use anyhow::{ensure, Context, Result};
use bytes::Bytes;
use http::{header, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::{net::SocketAddr, path::Path, time::Duration};
use tokio::{net::TcpStream, time::timeout};

const TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_LIMIT: usize = 256 * 1024;
const UNKNOWN: &str = "admin write outcome unknown; inspect state before retrying";

fn build_request(
    addr: SocketAddr,
    token_file: &Path,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Request<Full<Bytes>>> {
    ensure!(
        addr.ip().is_loopback() && addr.port() != 0,
        "admin address must be a loopback IP and nonzero port"
    );
    let token = crate::token::read_token(token_file).context("read admin token file")?;
    let method = Method::from_bytes(method.as_bytes())?;
    let mut auth = header::HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| anyhow::anyhow!("invalid authorization token"))?;
    auth.set_sensitive(true);
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, addr.to_string())
        .header(header::CONNECTION, "close")
        .header(header::AUTHORIZATION, auth);
    let bytes = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Bytes::from(serde_json::to_vec(&body)?)
    } else {
        Bytes::new()
    };
    Ok(builder.body(Full::new(bytes))?)
}

async fn receipt(response: Response<Incoming>) -> Result<(StatusCode, Value)> {
    let status = response.status();
    let data = Limited::new(response.into_body(), RESPONSE_LIMIT)
        .collect()
        .await
        .map_err(|_| anyhow::anyhow!("admin response too large or incomplete"))?
        .to_bytes();
    let value: Value = dtnext_json::from_slice(&data)
        .with_context(|| format!("admin server returned {status} without a valid JSON response"))?;
    ensure!(value["ok"].is_boolean(), "missing admin receipt");
    Ok((status, value))
}

pub async fn request(
    addr: SocketAddr,
    token_file: &Path,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    let request = build_request(addr, token_file, method, path, body)?;
    let read = matches!(*request.method(), Method::GET | Method::HEAD);
    let (mut sender, conn) = timeout(TIMEOUT, async {
        let socket = TcpStream::connect(addr)
            .await
            .context("connect to local admin server")?;
        hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .context("handshake with local admin server")
    })
    .await
    .context("admin connection timed out before request was sent")??;
    // 连接随请求一起释放。写入一旦送出，只能等待最终回执，不能套用读超时。
    let mut connection = tokio::task::JoinSet::new();
    connection.spawn(conn);
    let receive = async { receipt(sender.send_request(request).await?).await };
    let (status, value) = if read {
        timeout(TIMEOUT, receive)
            .await
            .context("admin read timed out")??
    } else {
        receive.await.context(UNKNOWN)?
    };
    if matches!(
        value["error"]["code"].as_str(),
        Some("ADMIN_WRITE_OUTCOME_UNKNOWN" | "ADMIN_SAVE_OUTCOME_UNKNOWN")
    ) {
        anyhow::bail!("{UNKNOWN}: {value}");
    }
    ensure!(
        status.is_success() && value["ok"] == true,
        "admin request failed ({status}): {value}"
    );
    Ok(value)
}

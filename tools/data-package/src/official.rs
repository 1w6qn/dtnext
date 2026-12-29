//! 官服账号：手机号密码登录、只读抓取账号数据、卡池详情与战斗录像。
//!
//! 协议依据 checkin 的 `src/core/region.ts`（官服端点）、`src/protocol/session.ts`
//! （三段登录与请求头）和 `src/protocol/crypto.ts`（u8 签名）。这里只发只读请求，
//! 不结算、不领奖、不改账号状态；密码只用于本次登录，不写入会话文件、日志或参数列表。

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Subcommand;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde_json::Value;

pub(crate) mod account;
pub(crate) mod login;
pub(crate) mod resources;
mod session;
mod storage;
mod summary;

pub(crate) use session::Session;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// 手机号密码登录官服，写出会话与账号数据；stdout 为只读摘要
    Login {
        #[arg(long)]
        phone: String,
        /// 会话与账号数据的输出目录
        #[arg(long)]
        out: PathBuf,
        /// 可选内容包：用于解析卡池名、干员稀有度与关卡编号
        #[arg(long)]
        package: Option<PathBuf>,
    },
    /// 本机 GUI 专用：匿名管道输入一次性凭据，只返回账号快照，不保存会话。
    LoginSnapshot,
    /// 用已有会话重新读取账号数据（不需要密码）
    Sync {
        #[arg(long)]
        session: PathBuf,
        /// Pin the signed-in account and require the production HTTPS origin.
        #[arg(long)]
        expected_uid: Option<String>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        package: Option<PathBuf>,
    },
    /// 导出内容包里此刻开放的卡池详情
    Pools {
        #[arg(long)]
        session: PathBuf,
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// 导出指定关卡的官服录像（原生 ZIP 与 Journal JSON）
    Replay {
        #[arg(long)]
        session: PathBuf,
        /// 关卡编号（如 1-7）或 stageId
        #[arg(long)]
        stage: String,
        #[arg(long)]
        package: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
}

/// 密码只从环境变量读取，不进入参数列表与日志。
const PASSWORD_ENV: &str = "DTNEXT_OFFICIAL_PASSWORD";

pub(crate) fn run(command: Command) -> Result<()> {
    let summary = match command {
        Command::Login {
            phone,
            out,
            package,
        } => {
            let password = std::env::var(PASSWORD_ENV)
                .with_context(|| format!("缺少官服密码：请通过环境变量 {PASSWORD_ENV} 提供"))?;
            login::run(&login::Login {
                phone,
                password,
                directory: out,
                package,
            })?
        }
        Command::LoginSnapshot => return login::snapshot_stdio(),
        Command::Sync {
            session,
            expected_uid,
            out,
            package,
        } => login::sync(&session, &out, package.as_deref(), expected_uid.as_deref())?,
        Command::Pools {
            session,
            package,
            out,
        } => account::pools(&session, &package, &out)?,
        Command::Replay {
            session,
            stage,
            package,
            out,
        } => account::replay(&session, &stage, package.as_deref(), &out)?,
    };
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

/// 账号服务：手机号密码换 token、OAuth 授权、u8 getToken。
pub(crate) const AUTH_API: &str = "https://as.hypergryph.com";
/// 游戏服务：/account/login 与各只读 CGI。
pub(crate) const GAME_API: &str = "https://ak-gs-gf.hypergryph.com";
pub(crate) const VERSION_URL: &str =
    "https://ak-conf.hypergryph.com/config/prod/official/Android/version";
pub(crate) const APP_CODE: &str = "7318def77669979d";
pub(crate) const U8_SIGN_KEY: &str = "91240f70c09a08a6bc72af1a5c8d4670";
pub(crate) const NETWORK_VERSION: &str = "5";
pub(crate) const CHANNEL_ID: &str = "1";
pub(crate) const SUB_CHANNEL: &str = "1";
pub(crate) const WORLD_ID: &str = "1";
pub(crate) const PLATFORM: i64 = 1;
/// 官方 PC 客户端 2.7.81 起的请求指纹（Unity 2021.3.39f1）。
pub(crate) const USER_AGENT: &str =
    "UnityPlayer/2021.3.39f1 (UnityWebRequest/1.0, libcurl/8.5.0-DEV)";
pub(crate) const UNITY_VERSION: &str = "2021.3.39f1";
pub(crate) const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_SESSION_BYTES: u64 = 64 * 1024;

/// 官服把整数写在 JSON 里有时是数字、有时是十进制字符串。
pub(crate) fn nonnegative_integer(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

pub(crate) fn client(timeout: Duration) -> Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent(USER_AGENT)
        .build()
        .context("创建官服 HTTP 客户端失败")
}

/// 账号服务与游戏服务共用的请求头；`seqnum` 由调用方决定是否附加。
pub(crate) fn request(client: &Client, url: &str) -> reqwest::blocking::RequestBuilder {
    client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "*/*")
        .header("X-Unity-Version", UNITY_VERSION)
}

/// 读取响应体并解析为 JSON，限制大小，不回显正文。
pub(crate) fn read_json(response: reqwest::blocking::Response, label: &str) -> Result<Value> {
    use std::io::Read as _;

    let status = response.status();
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("读取官服响应失败：{label}"))?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        anyhow::bail!("官服响应超过 32 MiB：{label}");
    }
    if !status.is_success() {
        anyhow::bail!("官服 HTTP {}：{label}", status.as_u16());
    }
    dtnext_json::from_slice(&bytes).with_context(|| format!("官服响应不是 JSON：{label}"))
}

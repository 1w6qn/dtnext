//! 手机号密码三段登录：版本配置 → 账号 token → OAuth 授权 → u8 getToken → /account/login，
//! 随后读取一次 `/account/syncData`，写出会话与账号数据并打印只读摘要。

use std::fs;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use dtnext_ops::control::OfficialSource;
use md5::{Digest as _, Md5};
use serde_json::{json, Map, Value};
use sha1::Sha1;
use zeroize::Zeroizing;

use super::{
    client, read_json, request, Session, APP_CODE, AUTH_API, CHANNEL_ID, GAME_API, NETWORK_VERSION,
    PLATFORM, SUB_CHANNEL, U8_SIGN_KEY, VERSION_URL, WORLD_ID,
};

pub(crate) struct Login {
    pub(crate) phone: String,
    pub(crate) password: String,
    pub(crate) directory: PathBuf,
    pub(crate) package: Option<PathBuf>,
}

/// 登录并抓取一次账号数据；返回给界面展示的摘要。
pub(crate) fn run(login: &Login) -> Result<Value> {
    let phone = login.phone.trim();
    validate_credentials(phone, &login.password)?;
    fs::create_dir_all(&login.directory).context("创建官服账号目录失败")?;
    let package = open_package(login.package.as_deref())?;
    let client = client(Duration::from_secs(30))?;

    let (document, _) = authenticate(&client, &OFFICIAL, phone, &login.password)?;
    let session_path = login.directory.join("session.json");
    let mut session = Session::new_login(&session_path, document)?;
    let path = login.directory.join("syncData.json");
    let (user, summary) = fetch_account(
        &client,
        &mut session,
        &session_path,
        &path,
        package.as_ref(),
        "login",
    )?;
    super::storage::publish_account(&path, &user, &mut session)?;
    Ok(summary)
}

struct Endpoints<'a> {
    auth: &'a str,
    game: &'a str,
    android_version: &'a str,
    windows_version: &'a str,
}

const OFFICIAL: Endpoints<'static> = Endpoints {
    auth: AUTH_API,
    game: GAME_API,
    android_version: VERSION_URL,
    windows_version: "https://ak-conf.hypergryph.com/config/prod/official/Windows/version",
};

fn now() -> Result<i64> {
    Ok(i64::try_from(
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
    )?)
}

fn validate_credentials(phone: &str, password: &str) -> Result<()> {
    anyhow::ensure!(
        (6..=20).contains(&phone.len()) && phone.bytes().all(|b| b.is_ascii_digit()),
        "手机号须为 6–20 位数字"
    );
    anyhow::ensure!(
        !password.is_empty() && password.len() <= 128,
        "密码不能为空且不超过 128 字节"
    );
    Ok(())
}

fn authenticate(
    client: &reqwest::blocking::Client,
    endpoints: &Endpoints<'_>,
    phone: &str,
    password: &str,
) -> Result<(Value, [Zeroizing<String>; 3])> {
    eprintln!("DTNEXT-PHASE 正在读取官服版本…");
    let version = fetch_version(client, endpoints.android_version)?;
    eprintln!("DTNEXT-PHASE 正在用手机号密码换取账号 token…");
    let account_token = Zeroizing::new(account_token(client, endpoints.auth, phone, password)?);
    eprintln!("DTNEXT-PHASE 正在授权游戏登录…");
    let code = Zeroizing::new(oauth_code(client, endpoints.auth, &account_token)?);
    let devices = device_ids(phone);
    let (uid, token) = game_token(client, endpoints.auth, &code, &devices)?;
    let token = Zeroizing::new(token);
    eprintln!("DTNEXT-PHASE 正在登录游戏服…");
    let (secret, seqnum) = account_login(client, endpoints.game, &uid, &token, &version, &devices)?;
    let document = json!({
        "uid": uid,
        "secret": secret,
        "seqnum": seqnum,
        "base_url": endpoints.game,
        "res_version": version.res_version,
        "client_version": version.client_version,
        "device_id": devices.0,
        "device_id2": devices.1,
        "device_id3": devices.2,
        "logged_in_at": now()?,
    });
    Ok((document, [account_token, code, token]))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SnapshotInput {
    phone: String,
    password: String,
    client_version: String,
    res_version: String,
}

impl Drop for SnapshotInput {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.phone.zeroize();
        self.password.zeroize();
    }
}

fn snapshot_error(code: &str) -> Value {
    json!({"ok":false,"code":code})
}

/// The UI never sends credentials in command-line arguments or environment variables.
/// There is deliberately no output directory and no persistent reusable session.
pub(crate) fn snapshot_stdio() -> Result<()> {
    anyhow::ensure!(
        !std::io::stdin().is_terminal() && !std::io::stdout().is_terminal(),
        "一次性官服读取必须使用本机启动器的匿名管道"
    );
    let mut bytes = Zeroizing::new(Vec::new());
    let input = std::io::stdin()
        .lock()
        .take(4097)
        .read_to_end(&mut bytes)
        .ok()
        .filter(|&count| count <= 4096)
        .and_then(|_| serde_json::from_slice::<SnapshotInput>(&bytes).ok());
    drop(bytes);
    // No server response text, password or token is ever an error message here.
    let output = if let Some(input) = input {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .https_only(true)
            .timeout(Duration::from_secs(30))
            .user_agent(super::USER_AGENT)
            .build();
        match client {
            Ok(client) => snapshot(&client, &OFFICIAL, &input, true),
            Err(_) => snapshot_error("connection"),
        }
    } else {
        snapshot_error("input")
    };
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &output).context("无法写入一次性读取管道")?;
    out.write_all(b"\n")?;
    Ok(())
}

fn snapshot(
    client: &reqwest::blocking::Client,
    endpoints: &Endpoints<'_>,
    input: &SnapshotInput,
    production: bool,
) -> Value {
    let phone = input.phone.trim();
    if validate_credentials(phone, &input.password).is_err() {
        return snapshot_error("input");
    }
    // Windows and Android versions are different contracts. Authenticate using the
    // proven Android protocol, while comparing the import target with Windows.
    let Ok(windows) = fetch_version(client, endpoints.windows_version) else {
        return snapshot_error("version");
    };
    if windows.client_version != input.client_version || windows.res_version != input.res_version {
        return json!({"ok":false,"code":"version-mismatch",
            "clientVersion":windows.client_version,"resVersion":windows.res_version});
    }
    let Ok((document, temporary_tokens)) = authenticate(client, endpoints, phone, &input.password)
    else {
        return snapshot_error("authentication");
    };
    let uid = super::summary::id_text(&document, "uid");
    let Ok(mut session) = Session::transient(document) else {
        return snapshot_error("authentication");
    };
    if production && session.require_official_identity(&uid).is_err() {
        return snapshot_error("authentication");
    }
    let Ok(user) = fetch_user(client, &mut session) else {
        return snapshot_error("sync");
    };
    let origin = OfficialSource {
        uid,
        captured_at: now().unwrap_or_default(),
        client_version: windows.client_version,
        res_version: windows.res_version,
    };
    if !origin.valid() {
        return snapshot_error("sync");
    }
    // The game payload should never contain the authentication material. Do not
    // publish a malformed/echoed response to the local import path.
    let contains = |needle: &str| {
        fn matches(value: &Value, needle: &str) -> bool {
            match value {
                Value::String(text) => text.contains(needle),
                Value::Array(items) => items.iter().any(|item| matches(item, needle)),
                Value::Object(fields) => fields
                    .iter()
                    .any(|(key, item)| key.contains(needle) || matches(item, needle)),
                _ => false,
            }
        }
        !needle.is_empty() && matches(&user, needle)
    };
    if contains(phone)
        || contains(&input.password)
        || temporary_tokens.iter().any(|token| contains(token))
        || session.document()["secret"].as_str().is_some_and(contains)
    {
        return snapshot_error("sync");
    }
    let data = json!({"ok":true,"officialSnapshot":origin,"user":user});
    if serde_json::to_vec(&data).is_ok_and(|bytes| bytes.len() <= 8 * 1024 * 1024) {
        data
    } else {
        snapshot_error("size")
    }
}

/// 用已有会话重新读取账号数据，不需要密码。
pub(crate) fn sync(
    session_path: &Path,
    directory: &Path,
    package: Option<&Path>,
    expected_uid: Option<&str>,
) -> Result<Value> {
    let mut session = Session::open(session_path)?;
    if let Some(uid) = expected_uid {
        session.require_official_identity(uid)?;
    }
    let package = open_package(package)?;
    fs::create_dir_all(directory).context("创建官服账号目录失败")?;
    let client = client(Duration::from_secs(30))?;
    let path = directory.join("syncData.json");
    let (user, summary) = fetch_account(
        &client,
        &mut session,
        session_path,
        &path,
        package.as_ref(),
        "sync",
    )?;
    super::storage::write_json(&path, &user)?;
    Ok(summary)
}

fn open_package(path: Option<&Path>) -> Result<Option<Package>> {
    path.map(|path| {
        Package::open(path).with_context(|| format!("打开内容包失败：{}", path.display()))
    })
    .transpose()
}

fn fetch_account(
    client: &reqwest::blocking::Client,
    session: &mut Session,
    session_path: &Path,
    sync_path: &Path,
    package: Option<&Package>,
    kind: &str,
) -> Result<(Value, Value)> {
    let user = fetch_user(client, session)?;
    let meta = session.document();
    let mut summary = super::summary::summarize(&user, package);
    summary["kind"] = json!(kind);
    summary["loggedInAt"] = json!(meta["logged_in_at"].as_i64().unwrap_or(0));
    summary["resVersion"] = json!(meta["res_version"].as_str().unwrap_or("—"));
    summary["clientVersion"] = json!(meta["client_version"].as_str().unwrap_or("—"));
    summary["session"] = json!(session_path.display().to_string());
    summary["syncData"] = json!(sync_path.display().to_string());
    Ok((user, summary))
}

fn fetch_user(client: &reqwest::blocking::Client, session: &mut Session) -> Result<Value> {
    eprintln!("DTNEXT-PHASE 正在读取官服账号数据…");
    let sync = session.post(client, "/account/syncData", json!({ "platform": PLATFORM }))?;
    if sync
        .get("result")
        .is_some_and(|result| super::nonnegative_integer(result) != Some(0))
    {
        bail!("官服账号读取未成功");
    }
    let user = sync
        .get("user")
        .filter(|user| user.is_object())
        .cloned()
        .context("官服没有返回账号数据")?;
    let uid = super::summary::id_text(session.document(), "uid");
    if uid.is_empty() || super::summary::id_text(&user["status"], "uid") != uid {
        bail!("官服存档 UID 与会话不一致，未更新本机存档");
    }
    Ok(user)
}

struct Version {
    res_version: String,
    client_version: String,
}

fn fetch_version(client: &reqwest::blocking::Client, url: &str) -> Result<Version> {
    let response = client
        .get(url)
        .header("Accept", "*/*")
        .header("X-Unity-Version", super::UNITY_VERSION)
        .send()
        .map_err(|error| anyhow::anyhow!("版本接口请求失败：{}", error.without_url()))?;
    let value = read_json(response, "resVersion")?;
    let field = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .with_context(|| format!("版本接口缺少 {name}"))
    };
    let version = Version {
        res_version: field("resVersion")?,
        client_version: field("clientVersion")?,
    };
    anyhow::ensure!(
        version.res_version.len() <= 80
            && version
                .res_version
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-')
            && version.client_version.len() <= 80
            && version
                .client_version
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'.'),
        "官服版本号格式无效"
    );
    Ok(version)
}

/// 账号服务的业务错误是 HTTP 200 + `{status, msg}`；只把原因转成可读错误，不回显正文。
fn auth_payload(value: &Value, label: &str) -> Result<Value> {
    let status = value
        .get("status")
        .map(|status| {
            status
                .as_i64()
                .or_else(|| status.as_str()?.parse().ok())
                .context("官服账号服务返回了无法识别的状态码")
        })
        .transpose()?
        .unwrap_or(0);
    if status != 0 {
        // Upstream text is untrusted and may echo submitted credentials.
        bail!("{label}失败（status={status}），请检查账号或在官方客户端确认登录状态");
    }
    Ok(value.clone())
}

fn post_auth(
    client: &reqwest::blocking::Client,
    auth_api: &str,
    path: &str,
    body: &Value,
    label: &str,
) -> Result<Value> {
    let url = format!("{auth_api}{path}");
    let response = request(client, &url)
        .body(serde_json::to_vec(body)?)
        .send()
        .map_err(|error| anyhow::anyhow!("{label}请求失败：{}", error.without_url()))?;
    let value = read_json(response, label)?;
    auth_payload(&value, label)
}

fn account_token(
    client: &reqwest::blocking::Client,
    auth_api: &str,
    phone: &str,
    password: &str,
) -> Result<String> {
    let data = post_auth(
        client,
        auth_api,
        "/user/auth/v1/token_by_phone_password",
        &json!({ "phone": phone, "password": password }),
        "手机号密码登录",
    )?;
    data.pointer("/data/token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .context("手机号密码登录没有返回 token")
}

fn oauth_code(client: &reqwest::blocking::Client, auth_api: &str, token: &str) -> Result<String> {
    let data = post_auth(
        client,
        auth_api,
        "/user/oauth2/v2/grant",
        &json!({ "token": token, "appCode": APP_CODE, "type": 1 }),
        "OAuth 授权",
    )?;
    data.pointer("/data/token")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .map(str::to_owned)
        .context("OAuth 授权没有返回 token")
}

fn game_token(
    client: &reqwest::blocking::Client,
    auth_api: &str,
    code: &str,
    devices: &(String, String, String),
) -> Result<(String, String)> {
    // u8 签名对键值串按插入顺序做 HMAC-SHA1，键值内容与请求体一致。
    let extension = serde_json::to_string(&json!({ "code": code, "isSuc": true, "type": 2 }))?;
    let fields: Vec<(&str, String)> = vec![
        ("appId", "1".to_owned()),
        ("channelId", CHANNEL_ID.to_owned()),
        ("extension", extension),
        ("worldId", WORLD_ID.to_owned()),
        ("platform", PLATFORM.to_string()),
        ("subChannel", SUB_CHANNEL.to_owned()),
        ("deviceId", devices.0.clone()),
        ("deviceId2", devices.1.clone()),
        ("deviceId3", devices.2.clone()),
    ];
    let message = fields
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&");
    let sign = crate::hex::encode(&hmac_sha1(U8_SIGN_KEY.as_bytes(), message.as_bytes()));
    let mut body = Map::new();
    for (key, value) in &fields {
        body.insert(
            (*key).to_owned(),
            if *key == "platform" {
                json!(PLATFORM)
            } else {
                json!(value)
            },
        );
    }
    body.insert("sign".to_owned(), json!(sign));
    let data = post_auth(
        client,
        auth_api,
        "/u8/user/v1/getToken",
        &Value::Object(body),
        "换取游戏 token",
    )?;
    parse_game_token(&data)
}

fn parse_game_token(data: &Value) -> Result<(String, String)> {
    let pick = |name: &str| {
        data.get("data")
            .and_then(|nested| nested.get(name))
            .filter(|value| !value.is_null())
            .or_else(|| data.get(name))
    };
    let token = pick("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .context("换取游戏 token 没有返回 token")?;
    let uid = match pick("uid") {
        Some(Value::String(uid)) if !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) => {
            uid.clone()
        }
        Some(value) if value.as_u64().is_some() => value.as_u64().unwrap_or_default().to_string(),
        _ => bail!("换取游戏 token 没有返回有效 UID"),
    };
    Ok((uid, token.to_owned()))
}

fn account_login(
    client: &reqwest::blocking::Client,
    game_api: &str,
    uid: &str,
    token: &str,
    version: &Version,
    devices: &(String, String, String),
) -> Result<(String, u64)> {
    let url = format!("{game_api}/account/login");
    let response = request(client, &url)
        // 官方客户端的 /account/login 自带 seqnum:0。
        .header("seqnum", "0")
        .body(serde_json::to_vec(&json!({
            "networkVersion": NETWORK_VERSION,
            "uid": uid,
            "token": token,
            "assetsVersion": version.res_version,
            "clientVersion": version.client_version,
            "platform": PLATFORM,
            "deviceId": devices.0,
            "deviceId2": devices.1,
            "deviceId3": devices.2,
        }))?)
        .send()
        .map_err(|error| anyhow::anyhow!("/account/login 请求失败：{}", error.without_url()))?;
    let seqnum = response
        .headers()
        .get("seqnum")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seqnum| *seqnum > 0)
        .unwrap_or(1);
    let value = read_json(response, "/account/login")?;
    if let Some(secret) = value
        .get("secret")
        .and_then(Value::as_str)
        .filter(|secret| !secret.is_empty())
    {
        return Ok((secret.to_owned(), seqnum));
    }
    match value.get("result").and_then(Value::as_u64) {
        Some(0) | None => bail!("/account/login 没有返回 secret"),
        Some(result) => bail!("/account/login 失败（result={result}）；请稍后重试或更换网络"),
    }
}

/// 与手机号绑定的稳定设备指纹：同一账号重复登录看起来是同一台设备。
fn device_ids(phone: &str) -> (String, String, String) {
    let digest = |label: &str| format!("{:x}", Md5::digest(format!("{label}:{phone}").as_bytes()));
    let digits: String = digest("dtnext-device-2")
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let mut device_id2 = String::from("85");
    device_id2.push_str(&digits);
    device_id2.truncate(15);
    while device_id2.len() < 15 {
        device_id2.push('0');
    }
    (
        digest("dtnext-device-1"),
        device_id2,
        digest("dtnext-device-3"),
    )
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    const BLOCK: usize = 64;
    let mut normalized = [0u8; BLOCK];
    if key.len() > BLOCK {
        normalized[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        normalized[..key.len()].copy_from_slice(key);
    }
    let mut pad = [0u8; BLOCK];
    let mut inner = Sha1::new();
    for (slot, byte) in pad.iter_mut().zip(normalized) {
        *slot = byte ^ 0x36;
    }
    inner.update(pad);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha1::new();
    for (slot, byte) in pad.iter_mut().zip(normalized) {
        *slot = byte ^ 0x5c;
    }
    outer.update(pad);
    outer.update(inner);
    let mut result = [0u8; 20];
    result.copy_from_slice(&outer.finalize());
    result
}

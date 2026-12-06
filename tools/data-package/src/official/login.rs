//! 手机号密码三段登录：版本配置 → 账号 token → OAuth 授权 → u8 getToken → /account/login，
//! 随后读取一次 `/account/syncData`，写出会话与账号数据并打印只读摘要。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use dtnext_data::Package;
use md5::{Digest as _, Md5};
use serde_json::{json, Map, Value};
use sha1::Sha1;

use super::{
    client, read_json, request, Session, APP_CODE, AUTH_API, CHANNEL_ID, GAME_API,
    NETWORK_VERSION, PLATFORM, SUB_CHANNEL, U8_SIGN_KEY, VERSION_URL, WORLD_ID,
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
    if phone.len() < 6 || phone.len() > 20 || !phone.bytes().all(|b| b.is_ascii_digit()) {
        bail!("手机号须为 6–20 位数字");
    }
    if login.password.is_empty() || login.password.len() > 128 {
        bail!("密码不能为空且不超过 128 个字符");
    }
    fs::create_dir_all(&login.directory).context("创建官服账号目录失败")?;
    let client = client(Duration::from_secs(30))?;

    eprintln!("DTNEXT-PHASE 正在读取官服版本…");
    let version = fetch_version(&client)?;

    eprintln!("DTNEXT-PHASE 正在用手机号密码换取账号 token…");
    let account_token = account_token(&client, phone, &login.password)?;

    eprintln!("DTNEXT-PHASE 正在授权游戏登录…");
    let code = oauth_code(&client, &account_token)?;
    let devices = device_ids(phone);
    let (uid, token) = game_token(&client, &code, &devices)?;

    eprintln!("DTNEXT-PHASE 正在登录游戏服…");
    let (secret, seqnum) = account_login(&client, &uid, &token, &version, &devices)?;

    let logged_in_at = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
    let session_path = login.directory.join("session.json");
    let document = json!({
        "uid": uid,
        "secret": secret,
        "seqnum": seqnum,
        "base_url": GAME_API,
        "res_version": version.res_version,
        "client_version": version.client_version,
        "device_id": devices.0,
        "device_id2": devices.1,
        "device_id3": devices.2,
        "logged_in_at": logged_in_at,
    });
    Session::write(&session_path, &document)?;

    eprintln!("DTNEXT-PHASE 正在读取官服账号数据…");
    let mut summary = fetch_account(
        &session_path,
        &login.directory,
        login.package.as_deref(),
        &Meta {
            res_version: version.res_version,
            client_version: version.client_version,
            logged_in_at,
        },
    )?;
    summary["kind"] = json!("login");
    Ok(summary)
}

/// 用已有会话重新读取账号数据，不需要密码。
pub(crate) fn sync(session_path: &Path, directory: &Path, package: Option<&Path>) -> Result<Value> {
    let meta = session_meta(session_path)?;
    eprintln!("DTNEXT-PHASE 正在读取官服账号数据…");
    let mut summary = fetch_account(session_path, directory, package, &meta)?;
    summary["kind"] = json!("sync");
    Ok(summary)
}

struct Meta {
    res_version: String,
    client_version: String,
    logged_in_at: i64,
}

fn session_meta(session_path: &Path) -> Result<Meta> {
    let bytes = fs::read(session_path).context("读取官服会话失败，请重新登录")?;
    let value: Value = serde_json::from_slice(&bytes).context("官服会话不是有效 JSON")?;
    Ok(Meta {
        res_version: value["res_version"].as_str().unwrap_or("—").to_owned(),
        client_version: value["client_version"].as_str().unwrap_or("—").to_owned(),
        logged_in_at: value["logged_in_at"].as_i64().unwrap_or(0),
    })
}

fn fetch_account(
    session_path: &Path,
    directory: &Path,
    package: Option<&Path>,
    meta: &Meta,
) -> Result<Value> {
    fs::create_dir_all(directory).context("创建官服账号目录失败")?;
    let client = client(Duration::from_secs(30))?;
    let mut session = Session::open(session_path)?;
    let sync = session.post(&client, "/account/syncData", json!({ "platform": PLATFORM }))?;
    let user = sync
        .get("user")
        .filter(|user| user.is_object())
        .cloned()
        .context("官服没有返回账号数据")?;
    let sync_path = directory.join("syncData.json");
    write_json(&sync_path, &user)?;

    let package = package
        .map(|path| Package::open(path).with_context(|| format!("打开内容包失败：{}", path.display())))
        .transpose()?;
    let mut summary = summarize(&user, package.as_ref());
    summary["loggedInAt"] = json!(meta.logged_in_at);
    summary["resVersion"] = json!(meta.res_version);
    summary["clientVersion"] = json!(meta.client_version);
    summary["session"] = json!(session_path.display().to_string());
    summary["syncData"] = json!(sync_path.display().to_string());
    Ok(summary)
}

struct Version {
    res_version: String,
    client_version: String,
}

fn fetch_version(client: &reqwest::blocking::Client) -> Result<Version> {
    let response = client
        .get(VERSION_URL)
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
    Ok(Version {
        res_version: field("resVersion")?,
        client_version: field("clientVersion")?,
    })
}

/// 账号服务的业务错误是 HTTP 200 + `{status, msg}`；只把原因转成可读错误，不回显正文。
fn auth_payload(value: &Value, label: &str) -> Result<Value> {
    let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status != 0 {
        let reason = value
            .get("msg")
            .and_then(Value::as_str)
            .unwrap_or("官服未给出原因");
        bail!("{label}失败：{reason}");
    }
    Ok(value
        .get("data")
        .cloned()
        .unwrap_or_else(|| json!({})))
}

fn post_auth(
    client: &reqwest::blocking::Client,
    path: &str,
    body: &Value,
    label: &str,
) -> Result<Value> {
    let url = format!("{AUTH_API}{path}");
    let response = request(client, &url)
        .body(serde_json::to_vec(body)?)
        .send()
        .map_err(|error| anyhow::anyhow!("{label}请求失败：{}", error.without_url()))?;
    let value = read_json(response, label)?;
    auth_payload(&value, label)
}

fn account_token(client: &reqwest::blocking::Client, phone: &str, password: &str) -> Result<String> {
    let data = post_auth(
        client,
        "/user/auth/v1/token_by_phone_password",
        &json!({ "phone": phone, "password": password }),
        "手机号密码登录",
    )?;
    data.get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .context("手机号密码登录没有返回 token")
}

fn oauth_code(client: &reqwest::blocking::Client, token: &str) -> Result<String> {
    let data = post_auth(
        client,
        "/user/oauth2/v2/grant",
        &json!({ "token": token, "appCode": APP_CODE, "type": 1 }),
        "OAuth 授权",
    )?;
    data.get("token")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .map(str::to_owned)
        .context("OAuth 授权没有返回 token")
}

fn game_token(
    client: &reqwest::blocking::Client,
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
        body.insert((*key).to_owned(), json!(value));
    }
    body.insert("sign".to_owned(), json!(sign));
    let data = post_auth(
        client,
        "/u8/user/v1/getToken",
        &Value::Object(body),
        "换取游戏 token",
    )?;
    let token = data
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .context("换取游戏 token 没有返回 token")?;
    let uid = match data.get("uid") {
        Some(Value::String(uid)) if !uid.is_empty() => uid.clone(),
        Some(value) if value.as_u64().is_some() => value.as_u64().unwrap_or_default().to_string(),
        _ => bail!("换取游戏 token 没有返回 uid"),
    };
    Ok((uid, token.to_owned()))
}

fn account_login(
    client: &reqwest::blocking::Client,
    uid: &str,
    token: &str,
    version: &Version,
    devices: &(String, String, String),
) -> Result<(String, u64)> {
    let url = format!("{GAME_API}/account/login");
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

fn write_json(path: &Path, value: &Value) -> Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec(value)?)
        .with_context(|| format!("写入 {} 失败", path.display()))?;
    fs::rename(&temporary, path).with_context(|| format!("写入 {} 失败", path.display()))?;
    Ok(())
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// 账号类标识在官服载荷里可能是数字，也可能是字符串。
fn id_text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(value) if value.as_u64().is_some() => value.as_u64().unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

/// 只读摘要：账号概况、抽卡保底、可导出录像的关卡。
fn summarize(user: &Value, package: Option<&Package>) -> Value {
    let status = user.get("status").cloned().unwrap_or_else(|| json!({}));
    let characters = package.and_then(|package| package.keys("character_table", "Characters"));
    let mut six_star = 0;
    let mut elite2 = 0;
    let mut operators = 0;
    if let Some(chars) = user["troop"]["chars"].as_object() {
        operators = chars.len();
        for character in chars.values() {
            if number(&character["evolvePhase"]) >= 2 {
                elite2 += 1;
            }
            let Some(id) = character.get("charId").and_then(Value::as_str) else {
                continue;
            };
            let rarity = package
                .and_then(|package| package.record("character_table", "Characters", id))
                .and_then(|record| record.i64("Rarity"));
            if rarity == Some(5) {
                six_star += 1;
            }
        }
    }
    let mut cleared = 0;
    let mut replays = Vec::new();
    if let Some(stages) = user["dungeon"]["stages"].as_object() {
        for (stage_id, stage) in stages {
            if number(&stage["completeTimes"]) > 0 {
                cleared += 1;
            }
            if number(&stage["hasBattleReplay"]) <= 0 {
                continue;
            }
            let record = package.and_then(|package| package.record("stage_table", "Stages", stage_id));
            replays.push(json!({
                "stageId": stage_id,
                "code": record.as_ref().and_then(|record| record.str("Code")).unwrap_or(stage_id),
                "name": record.as_ref().and_then(|record| record.str("Name")).unwrap_or(""),
            }));
        }
    }
    replays.sort_by(|a, b| text(a, "code").cmp(text(b, "code")));
    let replay_count = replays.len();
    replays.truncate(60);

    let account = json!({
        "uid": id_text(&status, "uid"),
        "nickname": text(&status, "nickname"),
        "level": number(&status["level"]),
        "exp": number(&status["exp"]),
        "ap": number(&status["ap"]),
        "maxAp": number(&status["maxAp"]),
        "gold": number(&status["gold"]),
        "originium": number(&status["androidDiamond"]),
        "orundum": number(&status["diamondShard"]),
        "socialPoint": number(&status["socialPoint"]),
        "hggShard": number(&status["hggShard"]),
        "lggShard": number(&status["lggShard"]),
        "recruitLicense": number(&status["recruitLicense"]),
        "gachaTicket": number(&status["gachaTicket"]),
        "registerTs": number(&status["registerTs"]),
        "lastOnlineTs": number(&status["lastOnlineTs"]),
        "operators": operators,
        "sixStar": characters.map(|_| six_star),
        "elite2": elite2,
        "clearedStages": cleared,
        "replayStages": replay_count,
    });

    let gacha = summarize_gacha(user, package);
    json!({
        "account": account,
        "gacha": gacha,
        "replays": replays,
        "stageCount": replay_count,
    })
}

/// 抽卡保底：官方没有逐抽历史接口，这里只有各池的保底计数。
fn summarize_gacha(user: &Value, package: Option<&Package>) -> Vec<Value> {
    let gacha = &user["gacha"];
    let mut pools: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for (field, section) in [
        ("normal", "normal"),
        ("attain", "attain"),
        ("single", "single"),
        ("limit", "limit"),
    ] {
        let Some(section) = gacha.get(section).and_then(Value::as_object) else {
            continue;
        };
        for (pool_id, values) in section {
            if !pools.contains_key(pool_id) {
                pools.insert(pool_id.clone(), base_pool(pool_id, package));
            }
            let Some(pool) = pools.get_mut(pool_id) else {
                continue;
            };
            match field {
                "normal" => {
                    pool.insert("pulls".into(), json!(number(&values["cnt"])));
                    pool.insert("fiveStarMax".into(), json!(number(&values["maxCnt"])));
                    pool.insert(
                        "fiveStarUsed".into(),
                        json!(values["avail"].as_bool().unwrap_or(false)),
                    );
                }
                "attain" => {
                    pool.insert(
                        "attain6Count".into(),
                        json!(number(&values["attain6Count"])),
                    );
                }
                "single" => {
                    pool.insert(
                        "singleEnsureCnt".into(),
                        json!(number(&values["singleEnsureCnt"])),
                    );
                    let id = text(values, "singleEnsureChar");
                    let name = package
                        .and_then(|package| package.record("character_table", "Characters", id))
                        .and_then(|record| record.str("Name"))
                        .unwrap_or(id);
                    pool.insert("singleEnsureChar".into(), json!(name));
                }
                _ => {
                    pool.insert("freeRemaining".into(), json!(number(&values["leastFree"])));
                }
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default();
    let mut out: Vec<Value> = pools
        .into_iter()
        .map(|(_, mut pool)| {
            let open = match (pool.get("openTs").and_then(Value::as_i64), pool.get("endTs").and_then(Value::as_i64)) {
                (Some(open), Some(end)) if open > 0 && end > 0 => Some(open <= now && end > now),
                _ => None,
            };
            pool.insert("open".into(), json!(open));
            Value::Object(pool)
        })
        .collect();
    out.sort_by(|a, b| {
        let rank = |pool: &Value| match pool["open"].as_bool() {
            Some(true) => 0,
            None => 1,
            Some(false) => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then(number(&b["pulls"]).cmp(&number(&a["pulls"])))
            .then(text(a, "poolId").cmp(text(b, "poolId")))
    });
    out
}

fn base_pool(id: &str, package: Option<&Package>) -> Map<String, Value> {
    let mut pool = Map::new();
    pool.insert("poolId".into(), json!(id));
    pool.insert("name".into(), json!(id));
    if let Some(record) =
        package.and_then(|package| package.record("gacha_table", "GachaPoolClient", id))
    {
        pool.insert(
            "name".into(),
            json!(record.str("GachaPoolName").unwrap_or(id)),
        );
        pool.insert("openTs".into(), json!(record.i64("OpenTime").unwrap_or(0)));
        pool.insert("endTs".into(), json!(record.i64("EndTime").unwrap_or(0)));
    }
    pool
}

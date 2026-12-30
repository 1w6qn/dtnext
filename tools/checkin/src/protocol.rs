pub(crate) mod yostar;
use crate::config::{merge, Account};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};
use reqwest::blocking::{Client, RequestBuilder, Response};
use ring::hmac;
use rsa::{pkcs1::DecodeRsaPublicKey, pkcs8::DecodePublicKey, Pkcs1v15Encrypt, RsaPublicKey};
use serde_json::{json, Value};
use sha2::Sha256;
use std::{collections::BTreeMap, io::Read, time::Duration};
use zeroize::Zeroizing;

pub(crate) fn md5(s: impl AsRef<[u8]>) -> String {
    hex::encode(Md5::digest(s))
}

pub(crate) fn client() -> Result<Client> {
    Ok(Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(40))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()?)
}

pub(crate) fn send(request: RequestBuilder, operation: &str) -> Result<Response> {
    request
        .send()
        .map_err(|e| anyhow!("{operation} 请求失败，{}", e.without_url()))
}

pub(crate) fn decode(response: Response, operation: &str) -> Result<Value> {
    let status = response.status();
    let mut bytes = Vec::new();
    response
        .take(64 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .context("读取接口响应失败")?;
    let body = serde_json::from_slice::<Value>(&bytes);
    if !status.is_success() {
        let code = body.as_ref().ok().and_then(result_code);
        let message = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
        let hint = [
            "gacha pool not open",
            "buy count exceed max count",
            "refresh not enough",
            "activity is not available",
        ]
        .into_iter()
        .find(|s| message.contains(s))
        .unwrap_or_else(|| {
            if code == Some(5847) && message.contains("not available") {
                "activity is not available"
            } else {
                ""
            }
        });
        bail!(
            "{operation} HTTP {status}{} {hint}",
            code.map(|n| format!("，code={n}")).unwrap_or_default()
        )
    }
    body.with_context(|| format!("{operation} 返回的 JSON 无效"))
}

pub(crate) fn request(req: RequestBuilder, name: &str) -> Result<Value> {
    decode(send(req, name)?, name)
}

fn result_code(value: &Value) -> Option<i64> {
    ["code", "result", "status", "errorCode", "error", "info"]
        .iter()
        .filter_map(|name| {
            let v = &value[*name];
            v.as_i64().or_else(|| v.as_str()?.parse().ok())
        })
        .find(|v| *v != 0)
}

fn required<'a>(obj: &'a Value, key: &str, operation: &str) -> Result<&'a str> {
    obj[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| {
            format!(
                "{operation} 未返回 {key}（code={}），请检查账号、凭据及验证状态",
                result_code(obj).unwrap_or_default()
            )
        })
}

fn id(obj: &Value, op: &str) -> Result<String> {
    if let Some(uid) = obj["uid"].as_u64() {
        return Ok(uid.to_string());
    }
    Ok(required(obj, "uid", op)?.to_owned())
}

struct Region {
    version: &'static str,
    auth: &'static str,
    gs: &'static str,
    channel: &'static str,
    network: &'static str,
}

impl Region {
    fn new(name: &str) -> Result<Self> {
        let (version,auth,gs,channel,network) = match name {
            "cn" | "bilibili" => {
                let (gs,channel)=if name=="cn" {("https://ak-gs-gf.hypergryph.com","1")} else {("https://ak-gs-b.hypergryph.com","2")};
                ("https://ak-conf.hypergryph.com/config/prod/official/Android/version","https://as.hypergryph.com",gs,channel,"5")
            }
            "en" => ("https://ark-us-static-online.yo-star.com/assetbundle/official/Android/version","https://as.arknights.global","https://gs.arknights.global:8443","3","1"),
            "jp" => ("https://ark-jp-static-online.yo-star.com/assetbundle/official/Android/version","https://as.arknights.jp","https://gs.arknights.jp:8443","3","1"),
            "kr" => ("https://ark-kr-static-online-1300509597.yo-star.com/assetbundle/official/Android/version","https://as.arknights.kr:443","https://gs.arknights.kr:443","3","1"),
            _ => bail!("区服须为 cn、bilibili、en、jp 或 kr"),
        };
        Ok(Self {
            version,
            auth,
            gs,
            channel,
            network,
        })
    }
}

pub(crate) fn devices(state: &mut Value, key: &str, salt: &str) -> Value {
    if !["deviceId", "deviceId2", "deviceId3"]
        .iter()
        .all(|k| state[*k].as_str().is_some_and(|s| !s.is_empty()))
    {
        let seed = format!("{salt}:{key}");
        let digits: String = hex::encode(Sha256::digest(format!("deviceId2:{seed}")))
            .chars()
            .filter(char::is_ascii_digit)
            .chain(std::iter::repeat('0'))
            .take(13)
            .collect();
        state["deviceId"] = json!(md5(format!("deviceId:{seed}")));
        state["deviceId2"] = json!(format!("85{digits}"));
        state["deviceId3"] = json!(md5(format!("deviceId3:{seed}")));
    }
    json!({"deviceId":state["deviceId"],"deviceId2":state["deviceId2"],"deviceId3":state["deviceId3"]})
}

fn bili_request(http: &Client, path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    let ts = chrono::Utc::now().timestamp().to_string();
    let mut body = BTreeMap::from([
        ("merchant_id", "328"),
        ("game_id", "952"),
        ("server_id", "1178"),
        ("version", "3"),
        ("timestamp", ts.as_str()),
    ]);
    body.extend(fields.iter().copied());
    let sig = md5(body.values().copied().collect::<String>() + "8783abfb533544c59e598cddc933d1bf");
    body.insert("sign", &sig);
    let reply = request(
        http.post(format!(
            "https://line1-sdk-center-login-sh.biligame.net/api/external/{path}/v3"
        ))
        .header(
            "User-Agent",
            "Mozilla/5.0 (Linux; Android 11) AppleWebKit/537.36",
        )
        .form(&body),
        "B 站登录",
    )?;
    ensure!(
        reply["need_captch"].is_null() || reply["need_captch"] == 0 || reply["need_captch"] == "0",
        "请在常用设备完成 B 站二次验证"
    );
    ensure!(
        reply["code"] == 0 || reply["code"] == "0",
        "B 站登录失败（code={}）",
        result_code(&reply).unwrap_or_default()
    );
    Ok(reply)
}

fn extension(http: &Client, region: &Region, account: &Account, device: &Value) -> Result<Value> {
    let phone = &account.phone;
    let password = account.password.as_str();
    match region.channel {
        "1" => {
            let auth = request(
                http.post(format!(
                    "{}/user/auth/v1/token_by_phone_password",
                    region.auth
                ))
                .json(&json!({"phone":phone,"password":password})),
                "鹰角账号登录",
            )?;
            let token = required(&auth["data"], "token", "鹰角账号登录")?;
            let grant = request(
                http.post(format!("{}/user/oauth2/v2/grant", region.auth))
                    .json(&json!({"token":token,"appCode":"7318def77669979d","type":1})),
                "鹰角账号授权",
            )?;
            Ok(
                json!({"code":required(&grant["data"],"token","鹰角账号授权")?,"isSuc":true,"type":2}),
            )
        }
        "2" => {
            let key = bili_request(http, "issue/cipher", &[("cipher_type", "bili_login_rsa")])?;
            let pem = required(&key, "cipher_key", "B 站登录")?;
            let rsa = RsaPublicKey::from_public_key_pem(pem)
                .or_else(|_| RsaPublicKey::from_pkcs1_pem(pem))?;
            let text = Zeroizing::new(format!("{}{password}", required(&key, "hash", "B 站登录")?));
            let pwd = STANDARD.encode(rsa.encrypt(
                &mut rand::rngs::OsRng,
                Pkcs1v15Encrypt,
                text.as_bytes(),
            )?);
            let login = bili_request(
                http,
                "login",
                &[
                    ("bd_id", required(device, "deviceId3", "设备")?),
                    ("user_id", phone),
                    ("pwd", &pwd),
                ],
            )?;
            Ok(
                json!({"uid":id(&login,"B 站登录")?,"access_token":required(&login,"access_key","B 站登录")?}),
            )
        }
        _ => Ok(json!({"type":1,"uid":phone,"token":password})),
    }
}

fn game(req: RequestBuilder) -> RequestBuilder {
    if std::env::var("CHECKIN_LEGACY_HEADERS").as_deref() == Ok("1") {
        req.header(
            "User-Agent",
            "Dalvik/2.1.0 (Linux; U; Android 6.0.1; X Build/V417IR)",
        )
        .header("X-Unity-Version", "2017.4.39f1")
        .header("Connection", "Keep-Alive")
    } else {
        req.header(
            "User-Agent",
            "UnityPlayer/2021.3.39f1 (UnityWebRequest/1.0, libcurl/8.5.0-DEV)",
        )
        .header("X-Unity-Version", "2021.3.39f1")
        .header("Accept-Encoding", "deflate, gzip")
    }
}

pub(crate) struct Session {
    http: Client,
    region: Region,
    uid: String,
    secret: Zeroizing<String>,
    seqnum: u64,
}

impl Session {
    pub(crate) fn login(account: &Account, device: Value) -> Result<Self> {
        let region = Region::new(account.region())?;
        let http = client()?;
        let version = request(game(http.get(region.version)), "游戏版本")?;
        let res = required(&version, "resVersion", "游戏版本")?;
        let client = required(&version, "clientVersion", "游戏版本")?;
        let ext = extension(&http, &region, account, &device)?;
        let mut u8 = json!({"appId":"1","channelId":region.channel,"extension":ext.to_string(),"worldId":region.channel,
            "platform":1,"subChannel":region.channel});
        merge(&mut u8, &device);
        // U8 按请求字段的插入顺序签名，extension 本身也是 JSON 字符串。
        let text = u8
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                format!(
                    "{k}={}",
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join("&");
        let key = hmac::Key::new(
            hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            b"91240f70c09a08a6bc72af1a5c8d4670",
        );
        u8["sign"] = json!(hex::encode(hmac::sign(&key, text.as_bytes()).as_ref()));
        let auth = request(
            http.post(format!("{}/u8/user/v1/getToken", region.auth))
                .json(&u8),
            "游戏授权",
        )?;
        let data = if auth["data"].is_object() {
            &auth["data"]
        } else {
            &auth
        };
        let uid = id(data, "游戏授权")?;
        let token = required(data, "token", "游戏授权")?;
        let mut body = json!({"networkVersion":region.network,"uid":uid,"token":token,"assetsVersion":res,"clientVersion":client,"platform":1});
        merge(&mut body, &device);
        let login = send(
            game(http.post(format!("{}/account/login", region.gs)))
                .header("seqnum", "0")
                .json(&body),
            "游戏登录",
        )?;
        let seqnum = sequence(&login).unwrap_or(1).max(1);
        let login = decode(login, "游戏登录")?;
        let secret = Zeroizing::new(required(&login, "secret", "游戏登录")?.to_owned());
        Ok(Self {
            http,
            region,
            uid,
            secret,
            seqnum,
        })
    }

    pub(crate) fn post(&mut self, path: &str, body: &Value, data: &mut Value) -> Result<Value> {
        let req = game(self.http.post(format!("{}{path}", self.region.gs)))
            .header("uid", &self.uid)
            .header("secret", self.secret.as_str())
            .header("seqnum", self.seqnum)
            .json(body);
        self.seqnum += 1;
        let response = send(req, path)?;
        if let Some(seq) = sequence(&response).filter(|seq| *seq != self.seqnum - 1) {
            self.seqnum = seq;
        }
        let mut result = decode(response, path)?;
        ensure!(result.is_object(), "{path} 响应为空");
        if path == "/account/syncData" {
            ensure!(result["user"]["status"].is_object(), "同步响应缺少玩家状态");
        }
        if result["user"].is_object() {
            *data = result["user"].take();
        }
        let delta = &result["playerDataDelta"];
        if delta["modified"].is_object() {
            merge(data, &delta["modified"]);
        }
        remove(data, &delta["deleted"]);
        Ok(result)
    }
}

fn sequence(response: &Response) -> Option<u64> {
    response
        .headers()
        .get("seqnum")?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

fn remove(target: &mut Value, patch: &Value) {
    if let (Some(dest), Some(keys)) = (target.as_object_mut(), patch.as_object()) {
        for (k, v) in keys {
            if v.is_object() && dest.get(k).is_some_and(Value::is_object) {
                remove(&mut dest[k], v);
            } else {
                dest.shift_remove(k);
            }
        }
    }
}

pub(crate) fn read_only(path: &str) -> bool {
    matches!(
        path,
        "/account/syncData"
            | "/mail/getMetaInfoList"
            | "/shop/getSocialGoodList"
            | "/building/getClueFriendList"
            | "/quest/getBattleReplay"
    )
}

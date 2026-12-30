use super::{client, md5, request};
use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde_json::{json, Value};

const SIGN_KEY: &str = "886c085e4a8d30a703367b120dd8353948405ec2";

struct Sdk<'a> {
    http: Client,
    url: &'static str,
    pid: &'static str,
    lang: &'static str,
    device: &'a str,
}

impl<'a> Sdk<'a> {
    fn new(region: &str, device: &'a str) -> Result<Self> {
        let (url, pid, lang) = match region {
            "en" => ("https://en-sdk-api.yostarplat.com", "US-ARKNIGHTS", "en"),
            "jp" => ("https://jp-sdk-api.yostarplat.com", "JP-AK", "jp"),
            "kr" => ("https://jp-sdk-api.yostarplat.com", "KR-ARKNIGHTS", "ko"),
            _ => bail!("YoStar 邮箱登录仅支持国际服、日服和韩服"),
        };
        Ok(Self {
            http: client()?,
            url,
            pid,
            lang,
            device,
        })
    }

    fn post(&self, endpoint: &str, payload: Value, label: &str) -> Result<Value> {
        // Head 按 SDK 字段顺序签名，请求正文直接使用参与签名的序列化结果。
        let head = json!({
            "PID": self.pid, "Channel": "googleplay", "Platform": "android",
            "Version": "4.10.0", "GVersionNo": "2000112", "GBuildNo": "",
            "Lang": self.lang, "DeviceID": self.device, "DeviceModel": "F9",
            "UID": "", "Token": "", "Time": chrono::Utc::now().timestamp(),
        });
        let body = serde_json::to_string(&payload)?;
        let signature = md5(format!("{head}{body}{SIGN_KEY}")).to_ascii_uppercase();
        let authorization = json!({"Head":head, "Sign":signature}).to_string();
        let req = self
            .http
            .post(format!("{}/{}", self.url, endpoint))
            .header("Content-Type", "application/json")
            .header("Authorization", authorization)
            .body(body);
        let mut reply = request(req, label)?;
        let code = reply["Code"]
            .as_i64()
            .with_context(|| format!("{label}未返回状态码"))?;
        ensure!(code == 200, "{label}失败（YoStar Code={code}）");
        Ok(reply["Data"].take())
    }
}

pub(crate) fn send_code(region: &str, email: &str) -> Result<Value> {
    let email = email.trim();
    ensure!(
        email.split_once('@').is_some_and(|(local, host)| {
            !local.is_empty() && !host.is_empty() && !host.contains('@')
        }) && !email.chars().any(char::is_whitespace),
        "请填写有效的 YoStar 登录邮箱"
    );
    let mut uuid = rand::random::<[u8; 16]>();
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    let device = hex::encode(uuid);
    Sdk::new(region, &device)?.post(
        "yostar/send-code",
        json!({"Account":email, "Randstr":"", "Ticket":""}),
        "发送 YoStar 邮箱验证码",
    )?;
    Ok(json!({"region":region, "email":email, "deviceId":device}))
}

pub(crate) fn exchange(
    region: &str,
    email: &str,
    code: &str,
    state: &Value,
) -> Result<(String, String)> {
    let email = email.trim();
    let code = code.trim();
    ensure!(!code.is_empty(), "请填写 YoStar 邮箱验证码");
    ensure!(
        state["region"] == region && state["email"] == email,
        "区服或邮箱已变化，请重新获取验证码"
    );
    let device = state["deviceId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .context("登录状态已失效，请重新获取验证码")?;
    let sdk = Sdk::new(region, device)?;
    let auth = sdk.post(
        "yostar/get-auth",
        json!({"Account":email,"Code":code}),
        "验证 YoStar 邮箱验证码",
    )?;
    let temporary = auth["Token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("YoStar 未返回一次性登录凭据")?;
    let data = sdk.post("user/login", json!({
        "CheckAccount":0,
        "Geetest":{"CaptchaID":null, "CaptchaOutput":null, "GenTime":null, "LotNumber":null, "PassToken":null},
        "OpenID":email, "Secret":"", "Token":temporary, "Type":"yostar", "UserName":email,
    }), "YoStar 渠道登录")?;
    let info = &data["UserInfo"];
    let uid = info["ID"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| info["ID"].as_u64().map(|n| n.to_string()))
        .context("YoStar 未返回渠道 UID")?;
    let token = info["Token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("YoStar 未返回渠道 Token")?;
    Ok((uid, token.to_owned()))
}

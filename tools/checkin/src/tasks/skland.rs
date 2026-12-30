mod device;
mod profile;
pub(crate) use profile::sync_profile;

use super::{Account, Context};
use crate::protocol::{self, md5, request};
use anyhow::{bail, ensure, Context as _, Result};
use chrono::Utc;
use reqwest::blocking::{Client, RequestBuilder};
use ring::hmac;
use serde_json::{json, Value};
use std::env;
use zeroize::Zeroizing;

const AS: &str = "https://as.hypergryph.com";
const API: &str = "https://zonai.skland.com";
const UA:&str="Mozilla/5.0 (Linux; Android 12; SM-A5560 Build/V417IR; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/101.0.4951.61 Safari/537.36; SKLand/1.52.1";
const WEB_UA:&str="Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/129.0.0.0 Safari/537.36";

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        s.trim().to_owned()
    } else if v.is_number() {
        v.to_string()
    } else {
        String::new()
    }
}

fn app(request: RequestBuilder, device: &str) -> RequestBuilder {
    request
        .header("User-Agent", UA)
        .header("X-Requested-With", "com.hypergryph.skland")
        .header("dId", device)
}

fn phone_token(account: &Account, http: &Client, device: &str) -> Result<String> {
    ensure!(
        account.region() == "cn",
        "非官服账号请单独配置 skland.token"
    );
    let value = request(
        app(
            http.post(format!("{AS}/user/auth/v1/token_by_phone_password")),
            device,
        )
        .json(&json!({"phone":account.phone,"password":account.password.as_str()})),
        "森空岛登录",
    )?;
    Ok(value["data"]["token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("森空岛登录失败，请检查鹰角账号或更新令牌")?
        .to_owned())
}

struct Skland {
    http: Client,
    device: String,
    source: Zeroizing<String>,
    cred: Zeroizing<String>,
    token: Zeroizing<String>,
    offset: i64,
}

impl Skland {
    fn authorize(&mut self) -> Result<()> {
        let auth = request(
            app(
                self.http.post(format!("{AS}/user/oauth2/v2/grant")),
                &self.device,
            )
            .json(&json!({"appCode":"4ca99fa6b56cc2ba","token":self.source.as_str(),"type":0})),
            "森空岛授权",
        )?;
        let code = auth["data"]["code"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("森空岛授权令牌无效或已过期")?;
        let r = request(
            self.http
                .post(format!("{API}/web/v1/user/auth/generate_cred_by_code"))
                .header("User-Agent", WEB_UA)
                .header("Referer", "https://www.skland.com/")
                .header("Origin", "https://www.skland.com")
                .header("dId", &self.device)
                .header("platform", "3")
                .header("timestamp", Utc::now().timestamp().to_string())
                .header("vName", "1.0.0")
                .json(&json!({"code":code,"kind":1})),
            "森空岛凭证",
        )?;
        self.cred = Zeroizing::new(
            r["data"]["cred"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("森空岛换取凭证失败，请检查授权或设备信息")?
                .to_owned(),
        );
        self.token = Zeroizing::new(
            r["data"]["token"]
                .as_str()
                .unwrap_or(&self.source)
                .to_owned(),
        );
        Ok(())
    }

    fn signed(
        &mut self,
        path: &str,
        post: bool,
        query: &str,
        body: Option<&Value>,
        role: &str,
    ) -> Result<Value> {
        let mut url = format!("{API}{path}");
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        let ts = (Utc::now().timestamp() + self.offset - 2).to_string();
        let header = json!({"platform":"3","timestamp":ts,"dId":self.device,"vName":"1.0.0"});
        let body = body.map(ToString::to_string).unwrap_or_default();
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.token.as_bytes());
        let signed = hmac::sign(&key, format!("{path}{query}{body}{ts}{header}").as_bytes());
        let req = if post {
            self.http.post(url)
        } else {
            self.http.get(url)
        };
        let mut req = app(req, &self.device)
            .header("platform", "3")
            .header("timestamp", ts)
            .header("vName", "1.0.0")
            .header("sign", md5(hex::encode(signed.as_ref())))
            .header("cred", self.cred.as_str());
        if !role.is_empty() {
            req = req
                .header("Content-Type", "application/json")
                .header("sk-game-role", role)
                .header("Referer", "https://game.skland.com/")
                .header("Origin", "https://game.skland.com/");
        }
        if !body.is_empty() {
            req = req.header("Content-Type", "application/json").body(body);
        }
        let response = protocol::send(req, "森空岛")?;
        if let Some(date) = response
            .headers()
            .get("date")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| chrono::DateTime::parse_from_rfc2822(s).ok())
        {
            self.offset = date.timestamp() - Utc::now().timestamp();
        }
        protocol::decode(response, "森空岛")
    }

    fn call(
        &mut self,
        path: &str,
        post: bool,
        query: &str,
        body: Option<&Value>,
        role: &str,
    ) -> Result<Value> {
        let mut r = self.signed(path, post, query, body, role)?;
        if matches!(r["code"].as_i64(), Some(10000 | 10002)) {
            let refresh = self.signed("/web/v1/auth/refresh", false, "", None, "")?;
            if let Some(token) = refresh["data"]["token"].as_str() {
                self.token = Zeroizing::new(token.into());
            } else {
                self.authorize()?;
            }
            r = self.signed(path, post, query, body, role)?;
        }
        let msg = text(&r["message"]).to_lowercase();
        if post
            && [
                "已签到",
                "已经签到",
                "重复签到",
                "请勿重复",
                "already signed",
            ]
            .iter()
            .any(|s| msg.contains(s))
        {
            return Ok(json!({"already":true}));
        }
        ensure!(
            r["code"] == 0,
            "森空岛 {path} 返回 code={}",
            r["code"].as_i64().unwrap_or(-1)
        );
        Ok(r["data"].take())
    }

    fn attend(&mut self, target: &Target) -> Result<Option<String>> {
        let path = if target.endfield {
            "/api/v1/game/endfield/attendance"
        } else {
            "/api/v1/game/attendance"
        };
        let query = if target.endfield {
            String::new()
        } else {
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("uid", &target.uid)
                .append_pair("gameId", &target.game_id.to_string())
                .finish()
        };
        let status = self.call(path, false, &query, None, &target.role)?;
        let today = |t: i64| (t + 8 * 3600).div_euclid(86400);
        let current = text(&status["currentTs"])
            .parse()
            .unwrap_or_else(|_| Utc::now().timestamp());
        if status["hasToday"] == true
            || list(&status["records"]).iter().any(|r| {
                text(&r["ts"])
                    .parse::<i64>()
                    .is_ok_and(|ts| today(ts) == today(current))
            })
        {
            return Ok(None);
        }
        let body = (!target.endfield).then(|| json!({"uid":target.uid,"gameId":target.game_id}));
        let data = self.call(path, true, "", body.as_ref(), &target.role)?;
        if data["already"] == true {
            return Ok(None);
        }
        let mut awards = Vec::new();
        for a in list(&data["awards"]) {
            awards.push(format!(
                "{} × {}",
                text(&a["resource"]["name"]),
                a["count"].as_i64().unwrap_or(1)
            ));
        }
        for a in list(&data["awardIds"]) {
            let item = &data["resourceInfoMap"][text(&a["id"])];
            awards.push(format!(
                "{} × {}",
                text(&item["name"]),
                item["count"].as_i64().unwrap_or(1)
            ));
        }
        Ok(Some(awards.join("、")))
    }
}

struct Target {
    endfield: bool,
    game_id: i64,
    uid: String,
    role: String,
    label: String,
}

fn targets(bindings: &Value, games: &Value) -> Vec<Target> {
    let mut out = Vec::new();
    for app in list(&bindings["list"]) {
        let kind = text(&app["appCode"]);
        if !matches!(kind.as_str(), "arknights" | "endfield") || games[&kind] == false {
            continue;
        }
        for b in list(&app["bindingList"]) {
            let game_id =
                text(&b["gameId"])
                    .parse()
                    .unwrap_or(if kind == "endfield" { 3 } else { 1 });
            if kind == "arknights" {
                out.push(Target {
                    game_id,
                    endfield: false,
                    uid: text(&b["uid"]),
                    role: String::new(),
                    label: format!("明日方舟 {}", text(&b["nickName"])),
                });
            } else {
                let roles = list(&b["roles"]);
                let roles = if roles.is_empty() {
                    std::slice::from_ref(&b["defaultRole"])
                } else {
                    roles
                };
                for entry in roles {
                    let role = text(&entry["roleId"]);
                    let server = text(&entry["serverId"]);
                    let role = if role.is_empty() || server.is_empty() {
                        String::new()
                    } else {
                        format!("{game_id}_{role}_{server}")
                    };
                    out.push(Target {
                        game_id,
                        endfield: true,
                        uid: String::new(),
                        role,
                        label: format!(
                            "终末地 {} {}",
                            text(&entry["serverName"]),
                            text(&entry["nickname"])
                        ),
                    });
                }
            }
        }
    }
    out
}

fn connect(account: &Account, state: &mut Value, notes: &mut Vec<String>) -> Result<Skland> {
    let http = protocol::client()?;
    let device = device::id(account, state, notes, &http)?;
    let configured = account.config["skland"]["token"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            env::var("SKLAND_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    let token = if let Some(raw) = &configured {
        if raw.trim_start().starts_with('{') {
            let v: Value = serde_json::from_str(raw).context("森空岛令牌格式无效")?;
            v["data"]["content"]
                .as_str()
                .context("森空岛令牌缺少 data.content")?
                .trim()
                .to_owned()
        } else {
            raw.trim().trim_matches(['\'', '"']).to_owned()
        }
    } else {
        phone_token(account, &http, &device)?
    };
    let mut client = Skland {
        http,
        device,
        source: Zeroizing::new(token),
        cred: Zeroizing::default(),
        token: Zeroizing::default(),
        offset: 0,
    };
    if let Err(e) = client.authorize() {
        if account.region() != "cn"
            || configured.is_none()
            || !e.to_string().contains("授权令牌无效")
        {
            return Err(e);
        }
        client.source = Zeroizing::new(phone_token(account, &client.http, &client.device)?);
        client.authorize()?;
    }
    Ok(client)
}

pub(crate) fn skland(ctx: &mut Context) -> Result<String> {
    if ctx.dry {
        return Ok("演练不登录森空岛，也不签到".into());
    }
    let mut notes = Vec::new();
    let login = connect(&ctx.account, &mut ctx.state, &mut notes);
    for note in notes {
        ctx.detail(note);
    }
    let mut client = login?;
    let bindings = client.call("/api/v1/game/player/binding", false, "", None, "")?;
    let targets = targets(&bindings, &ctx.config["skland"]["games"]);
    if targets.is_empty() {
        return Ok("未找到已绑定的游戏角色".into());
    }
    let (mut signed, mut already, mut failed, mut skipped) = (0, 0, 0, 0);
    for target in targets {
        ctx.checkpoint()?;
        let message = if target.uid.is_empty() && target.role.is_empty() {
            skipped += 1;
            "绑定信息不全，跳过".into()
        } else {
            match client.attend(&target) {
                Ok(Some(awards)) => {
                    signed += 1;
                    format!("签到成功 {awards}")
                }
                Ok(None) => {
                    already += 1;
                    "今天已签到".into()
                }
                Err(e) => {
                    failed += 1;
                    format!("签到失败，{e}")
                }
            }
        };
        ctx.detail(format!("{} · {message}", target.label));
    }
    ctx.metrics = json!({"signed":signed,"already":already,"failed":failed,"skipped":skipped});
    let summary =
        format!("签到 {signed} 个，已签到 {already} 个，跳过 {skipped} 个，失败 {failed} 个");
    if failed > 0 {
        bail!("{summary}");
    }
    Ok(summary)
}

use super::{
    content, error, redirect, reply,
    store::{self, items, string},
    ui, App, Reply,
};
use crate::{
    config,
    protocol::yostar,
    tasks::{plan, TASKS},
};
use anyhow::{ensure, Context, Result};
use hyper::header;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

struct EmailLogin {
    email: String,
    region: String,
    session: String,
    expires: Instant,
    state: Value,
}

#[derive(Default)]
pub(super) struct Auth {
    sessions: BTreeMap<String, Instant>,
    emails: BTreeMap<String, EmailLogin>,
    attempts: VecDeque<Instant>,
}

impl Auth {
    fn active(&mut self, token: &str) -> bool {
        let now = Instant::now();
        self.sessions.retain(|_, expires| *expires > now);
        self.emails
            .retain(|_, v| v.expires > now && self.sessions.contains_key(&v.session));
        self.sessions.contains_key(token)
    }

    fn logged_in(&mut self) -> Reply {
        let token = hex::encode(rand::random::<[u8; 32]>());
        self.sessions
            .insert(token.clone(), Instant::now() + Duration::from_secs(604800));
        with_cookie(reply(200, json!({"ok":true})), &token, 604800)
    }
}

fn with_cookie(mut response: Reply, token: &str, seconds: u32) -> Reply {
    response.headers_mut().insert(
        header::SET_COOKIE,
        format!("checkin_session={token}; Max-Age={seconds}; Path=/; HttpOnly; SameSite=Strict")
            .parse()
            .unwrap(),
    );
    response
}

impl App {
    fn login(&self, body: &Value, setup: bool) -> Result<Reply> {
        let mut auth = self.auth.lock().unwrap();
        if setup {
            if self.store.ready() {
                return Ok(error(409, "控制台已初始化"));
            }
            self.store.setup(body)?;
        } else {
            if !self.store.ready() {
                return Ok(error(409, "请先初始化控制台"));
            }
            while auth
                .attempts
                .front()
                .is_some_and(|ts| ts.elapsed() > Duration::from_secs(60))
            {
                auth.attempts.pop_front();
            }
            if auth.attempts.len() >= 8 {
                return Ok(error(429, "尝试次数过多，请稍后再试"));
            }
            if store::verify(
                &self.store.read(),
                string(body, "username"),
                string(body, "password"),
            )
            .is_err()
            {
                auth.attempts.push_back(Instant::now());
                return Ok(error(401, "用户名或密码错误"));
            }
            auth.attempts.clear();
        }
        Ok(auth.logged_in())
    }

    fn email_login(&self, token: &str, body: &Value) -> Result<Reply> {
        let region = string(body, "region");
        let email = string(body, "email").trim();
        ensure!(body["confirm"] == true, "发送验证码需要确认");
        ensure!(
            matches!(region, "en" | "jp" | "kr") && email.contains('@'),
            "请填写外服渠道和邮箱"
        );
        let state = yostar::send_code(region, email)?;
        let ticket = store::random_id();
        self.auth.lock().unwrap().emails.insert(
            ticket.clone(),
            EmailLogin {
                email: email.into(),
                region: region.into(),
                session: token.into(),
                state,
                expires: Instant::now() + Duration::from_secs(600),
            },
        );
        Ok(reply(200, json!({"ticket":ticket})))
    }

    fn edit_account(&self, id: Option<&str>, token: &str, mut body: Value) -> Result<Reply> {
        if let Some(id) = id {
            ensure!(
                !self.live.contains(id),
                "实时会话已占用该账号，请先关闭会话"
            );
            ensure!(!self.jobs.lock().unwrap().busy(id), "该账号有任务正在运行");
        }
        if let Some(ticket) = body["ticket"].as_str().filter(|s| !s.is_empty()) {
            let login = self
                .auth
                .lock()
                .unwrap()
                .emails
                .remove(ticket)
                .context("验证码会话已过期")?;
            ensure!(
                login.session == token
                    && login.region == body["config"]["region"]
                    && login.expires > Instant::now(),
                "验证码会话不匹配"
            );
            let (uid, password) = yostar::exchange(
                &login.region,
                &login.email,
                string(&body, "code"),
                &login.state,
            )?;
            body["phone"] = json!(uid);
            body["password"] = json!(password);
        }
        let (account, changed) = self.store.update(|doc| {
            let previous = items(doc, "accounts")
                .iter()
                .find(|a| a["id"].as_str() == id);
            let changed = previous.is_some_and(|a| {
                !string(&body, "phone").is_empty()
                    || !string(&body, "sklandToken").is_empty()
                    || body.get("sklandToken").is_some_and(Value::is_null)
                    || body["config"]["skland"]["uid"] != a["config"]["skland"]["uid"]
                    || body["config"]["region"] != a["config"]["region"]
            });
            Ok((store::put(doc, &body, id)?, changed))
        })?;
        if let Some(id) = id.filter(|_| changed) {
            self.jobs.lock().unwrap().profiles.remove(id);
        }
        Ok(reply(200, json!({"account":account})))
    }

    pub(super) fn route(
        self: &Arc<Self>,
        path: &str,
        post: bool,
        token: &str,
        body: Value,
    ) -> Result<Reply> {
        match (post, path) {
            (false, "/api/health") => {
                return Ok(reply(
                    200,
                    json!({"ok":true,"setupRequired":!self.store.ready(),"version":env!("CARGO_PKG_VERSION")}),
                ))
            }
            (false, "/ui.css") => {
                return Ok(content(
                    200,
                    "text/css; charset=utf-8",
                    include_str!("ui.css"),
                ))
            }
            (false, "/ui.js") => {
                return Ok(content(
                    200,
                    "text/javascript; charset=utf-8",
                    concat!(include_str!("planning.js"), "\n", include_str!("ui.js")),
                ))
            }
            (false, "/favicon.ico") => return Ok(content(204, "image/x-icon", "")),
            (true, "/api/setup") => return self.login(&body, true),
            (true, "/api/login") => return self.login(&body, false),
            (true, "/api/logout") => {
                self.auth.lock().unwrap().sessions.remove(token);
                return Ok(with_cookie(reply(200, json!({"ok":true})), "", 0));
            }
            _ => {}
        }
        let authorized = self.auth.lock().unwrap().active(token);
        if !post && !path.starts_with("/api/") {
            if !self.store.ready() && path != "/setup" {
                return Ok(redirect("/setup"));
            }
            if self.store.ready() && !authorized && path != "/login" {
                return Ok(redirect("/login"));
            }
            if authorized && matches!(path, "/" | "/login" | "/setup") {
                return Ok(redirect("/dashboard"));
            }
            let page = ui::render(
                path,
                if authorized {
                    self.dashboard()
                } else {
                    Value::Null
                },
            )?;
            return Ok(content(200, "text/html; charset=utf-8", page));
        }
        if !authorized {
            return Ok(error(401, "请重新登录"));
        }
        let parts = path.trim_start_matches('/').split('/').collect::<Vec<_>>();
        let ok = json!({"ok":true});
        let result = match (post, parts.as_slice()) {
            (false, ["api", "dashboard"]) => self.dashboard(),
            (false, ["api", "meta", "tasks"]) => {
                json!({"tasks":TASKS,"defaults":config::defaults()})
            }
            (false, ["api", "meta", "planning"]) => super::planning::options()?,
            (true, ["api", "preview"]) => self.preview(body)?,
            (true, ["api", "pipeline"]) => {
                json!({"pipeline":plan::parse_dsl(string(&body,"text"))?})
            }
            (false, ["api", "accounts"]) => {
                let doc = self.store.read();
                json!({"accounts":items(&doc,"accounts").iter().map(store::public).collect::<Vec<_>>()})
            }
            (true, ["api", "accounts"]) => return self.edit_account(None, token, body),
            (true, ["api", "accounts", id]) => return self.edit_account(Some(id), token, body),
            (true, ["api", "accounts", id, "skland"]) => self.skland_profile(id, &body)?,
            (true, ["api", "accounts", id, "delete"]) => {
                ensure!(body["confirm"] == true, "删除账号需要确认");
                ensure!(
                    !self.live.contains(id) && !self.jobs.lock().unwrap().busy(id),
                    "有任务正在运行或实时会话已占用该账号"
                );
                self.store.update(|doc| store::delete(doc, id))?;
                self.jobs.lock().unwrap().profiles.remove(*id);
                ok
            }
            (true, ["api", "yostar", "send"]) => return self.email_login(token, &body),
            (false, ["api", "settings"]) => store::safe_settings(&self.store.read()),
            (true, ["api", "settings"]) => {
                self.store.settings(&body)?;
                store::safe_settings(&self.store.read())
            }
            (true, ["api", "password"]) => {
                self.store.change_password(&body)?;
                let mut auth = self.auth.lock().unwrap();
                auth.sessions.clear();
                return Ok(auth.logged_in());
            }
            (false, ["api", "runs"]) => self.jobs.lock().unwrap().list(),
            (false, ["api", "runs", id]) => json!({"run":self.jobs.lock().unwrap().detail(id)?}),
            (true, ["api", "runs"]) | (true, ["api", "live", "run"]) => {
                let trigger = if parts[1] == "live" { "live" } else { "manual" };
                let id = self.launch(&body, trigger)?;
                return Ok(reply(202, json!({"run":{"id":id}})));
            }
            (true, ["api", "runs", id, "cancel"]) => {
                self.jobs.lock().unwrap().cancel(id)?;
                ok
            }
            (true, ["api", "runs", id, "approval"]) => {
                self.jobs.lock().unwrap().answer(id, &body)?;
                ok
            }
            (false, ["api", "live"]) => self.live.list(),
            (true, ["api", "live", "open"]) => self.live.open(&self.store.read(), &body)?,
            (true, ["api", "live", "close"]) => {
                self.live.close(string(&body, "accountId"))?;
                ok
            }
            (true, ["api", "live", "probe"]) => json!({"result":self.live.probe(&body)?}),
            _ => return Ok(error(404, "没有此接口")),
        };
        Ok(reply(200, result))
    }
}

use super::os;
use anyhow::{Result, anyhow, bail, ensure};
use reqwest::{
    StatusCode,
    blocking::{Body, Client, Response},
    header::{CONTENT_TYPE, COOKIE, HeaderValue, SET_COOKIE},
};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io::{BufReader, Cursor},
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

mod service;
pub(crate) use service::{Host, control, directory};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Dashboard {
    pub(crate) accounts: Vec<Account>,
    pub(crate) running_count: usize,
    pub(crate) schedule: Schedule,
    pub(crate) counts: Counts,
    pub(crate) account_status: HashMap<String, AccountStatus>,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Account {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) enabled: bool,
    #[serde(rename = "config", deserialize_with = "account_region")]
    pub(crate) region: String,
}

fn account_region<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    struct Config {
        region: Option<String>,
    }
    Ok(Config::deserialize(input)?.region.unwrap_or_else(|| "cn".into()))
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Schedule {
    pub(crate) next_run_at: Option<String>,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Counts {
    pub(crate) done: usize,
    pub(crate) failed: usize,
    pub(crate) pending: usize,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountStatus {
    pub(crate) status: String,
    pub(crate) ok_count: usize,
    pub(crate) skip_count: usize,
    pub(crate) failed_count: usize,
}

#[derive(Clone, Deserialize)]
pub(crate) struct Task {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) description: String,
}

#[derive(Clone)]
struct WebUi {
    port: u16,
    pid: u32,
    client: Client,
}

#[derive(Clone)]
pub(crate) struct Session {
    web: WebUi,
    cookie: Arc<Zeroizing<String>>,
}

fn unconfirmed_run() -> anyhow::Error {
    anyhow!(tr_format!(
        "无法确认任务是否已启动，请先在 WebUI 查看运行记录。",
        "Could not confirm the run. Check the run history in WebUI before trying again."
    ))
}

impl WebUi {
    fn send(&self, path: &str, cookie: Option<&str>, body: Option<Body>) -> Result<Response> {
        let url = format!("http://127.0.0.1:{}/api/{path}", self.port);
        let mut request = match body {
            Some(body) => self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .header("X-Requested-With", "checkin-webui")
                .body(body),
            None => self.client.get(url),
        };
        if let Some(cookie) = cookie {
            let mut value = HeaderValue::from_bytes(cookie.as_bytes())?;
            value.set_sensitive(true);
            request = request.header(COOKIE, value);
        }
        ensure!(
            os::listening(self.port, self.pid),
            tr_format!(
                "本机 Checkin 服务已停止。",
                "The local Checkin service has stopped."
            )
        );
        let response = request.send().map_err(|error| {
            if path == "runs" && !error.is_connect() {
                unconfirmed_run()
            } else {
                anyhow!(tr_format!(
                    "无法连接本机 Checkin 服务。",
                    "Could not reach the local Checkin service."
                ))
            }
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let message = match (path, status) {
            ("login", StatusCode::UNAUTHORIZED) => tr_format!(
                "WebUI 用户名或口令错误。",
                "Incorrect WebUI username or password."
            ),
            ("login", StatusCode::CONFLICT) => {
                tr_format!("请先在 WebUI 完成初始化。", "Complete setup in WebUI first.")
            }
            (_, StatusCode::UNAUTHORIZED) => tr_format!(
                "WebUI 会话已过期，请重新登录。",
                "WebUI session expired. Sign in again."
            ),
            (_, StatusCode::TOO_MANY_REQUESTS) => tr_format!(
                "请求过于频繁，请稍后再试。",
                "Too many requests. Try again later."
            ),
            ("runs", StatusCode::CONFLICT) => tr_format!(
                "当前账号或服务正忙，请先查看运行记录和实时会话。",
                "The account or service is busy. Check active runs and live sessions."
            ),
            ("runs", _) if status.is_server_error() => return Err(unconfirmed_run()),
            _ => tr_format!(
                "Checkin 请求失败，HTTP {}",
                "Checkin request failed, HTTP {}",
                status.as_u16()
            ),
        };
        bail!(message)
    }
}

impl Session {
    pub(crate) fn login(port: u16, pid: u32, username: String, password: Zeroizing<String>) -> Result<Self> {
        #[derive(Serialize)]
        struct Login<'a> {
            username: &'a str,
            password: &'a str,
        }
        let web = WebUi {
            port,
            pid,
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(15))
                .build()?,
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&Login {
            username: &username,
            password: &password,
        })?);
        drop(password);
        let len = bytes.len() as u64;
        let body = Body::sized(Cursor::new(bytes), len);
        let response = web.send("login", None, Some(body))?;
        let cookie = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok()?.split(';').next())
            .find(|pair| {
                pair.strip_prefix("checkin_session=")
                    .is_some_and(|s| !s.is_empty())
            })
            .ok_or_else(|| {
                anyhow!(tr_format!(
                    "WebUI 缺少会话凭据。",
                    "WebUI did not return a session cookie."
                ))
            })?;
        Ok(Self {
            web,
            cookie: Arc::new(Zeroizing::new(cookie.to_owned())),
        })
    }

    fn read<T: DeserializeOwned>(&self, path: &str, body: Option<Body>) -> Result<T> {
        let response = self.web.send(path, Some(&self.cookie), body)?;
        serde_json::from_reader(BufReader::new(response)).map_err(|_| {
            if path == "runs" {
                unconfirmed_run()
            } else {
                anyhow!(tr_format!(
                    "Checkin 返回的数据无效。",
                    "Invalid response from Checkin."
                ))
            }
        })
    }

    pub(crate) fn dashboard(&self) -> Result<Dashboard> {
        self.read("dashboard", None)
    }

    pub(crate) fn tasks(&self) -> Result<Vec<Task>> {
        #[derive(Deserialize)]
        struct Catalog {
            tasks: Vec<Task>,
        }
        Ok(self.read::<Catalog>("meta/tasks", None)?.tasks)
    }

    pub(crate) fn run(&self, accounts: &[String], tasks: &[String], dry: bool) -> Result<String> {
        #[derive(Deserialize)]
        struct Started {
            run: Run,
        }
        #[derive(Deserialize)]
        struct Run {
            id: String,
        }
        ensure!(
            !accounts.is_empty() && !tasks.is_empty(),
            tr_format!(
                "请至少选择一个账号和一项任务。",
                "Select at least one account and one task."
            )
        );
        let body = serde_json::to_vec(&serde_json::json!({
            "mode": if dry { "dry" } else { "full" },
            "accountIds": accounts,
            "tasks": tasks,
            "confirm": true,
        }))?;
        Ok(self.read::<Started>("runs", Some(body.into()))?.run.id)
    }

    pub(crate) fn logout(&self) -> Result<()> {
        self.web.send("logout", Some(&self.cookie), Some("{}".into()))?;
        Ok(())
    }
}

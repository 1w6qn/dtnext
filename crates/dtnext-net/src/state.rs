//! 网络层持有账号凭据、鉴权配置和分片路由。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use dtnext_rules::autochess::simulation::cooperative::ReleaseHint;

use dtnext_shard::{ShardHandle, ShardRouter};

use crate::capture::Capture;
use dtnext_social::SocialStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// 单账号开发模式使用固定 uid 和 secret。
    Single,
    /// 仅限本机压测或多玩家开发，token 即 uid，共用 dev_secret。
    Dev,
    /// 持久化本地账号与短期会话。
    Managed,
}

impl AuthMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "single" => Some(AuthMode::Single),
            "dev" => Some(AuthMode::Dev),
            "managed" => Some(AuthMode::Managed),
            _ => None,
        }
    }
}

pub struct ServerState {
    pub uid: String,
    pub secret: String,
    pub major_version: String,
    auth_mode: AuthMode,
    pub(crate) accounts: Option<Arc<crate::user_accounts::Accounts>>,
    router: Arc<ShardRouter>,
    social: SocialStore,
    pub(crate) assist_refresh: crate::server::assist::AssistRefresh,
    local_quest_assists: dtnext_rules::social::LocalQuestAssistCatalog,
    capture: Arc<Capture>,
    pub(crate) external_pay: Option<crate::server::external_pay::Gateway>,
    survey_urls: std::collections::BTreeMap<String, url::Url>,
    pub(crate) building_emoji_catalog: std::collections::BTreeMap<String, Vec<String>>,
    arkhub: crate::arkhub::Gateway,
    arkhub_pixel_review_token: Option<[u8; 32]>,
    pub(crate) arkhub_pixel_public_origin: Option<url::Url>,
    autochess: Option<(u16, Option<String>)>,
    // Only non-sensitive version fields from successful logins; never a
    // credential, device identifier or raw login request.
    observed_builds: Mutex<std::collections::BTreeMap<String, (Instant, ReleaseHint)>>,
    enemy_duel: crate::enemy_duel::Gateway,
    multiplay: crate::multiplay::Gateway,
    pub(crate) multiplay_policy: dtnext_config::MultiplayPolicy,
    pub(crate) multiplay_client_logs: Option<crate::multiplay_client_logs::Sink>,
    multiplay_v3: crate::multiplay_v3::Gateway,
}

impl ServerState {
    pub fn new(
        uid: String,
        secret: String,
        major_version: String,
        auth_mode: AuthMode,
        router: Arc<ShardRouter>,
        social: SocialStore,
        capture: Arc<Capture>,
    ) -> Self {
        Self {
            uid,
            secret,
            major_version,
            auth_mode,
            accounts: None,
            router,
            social,
            assist_refresh: Default::default(),
            local_quest_assists: Default::default(),
            capture,
            external_pay: None,
            survey_urls: Default::default(),
            building_emoji_catalog: Default::default(),
            arkhub: crate::arkhub::Gateway::default(),
            arkhub_pixel_review_token: None,
            arkhub_pixel_public_origin: None,
            autochess: None,
            observed_builds: Default::default(),
            enemy_duel: crate::enemy_duel::Gateway::default(),
            multiplay: crate::multiplay::Gateway::default(),
            multiplay_policy: Default::default(),
            multiplay_client_logs: None,
            multiplay_v3: crate::multiplay_v3::Gateway::default(),
        }
    }

    pub fn with_local_quest_assists(
        mut self,
        catalog: dtnext_rules::social::LocalQuestAssistCatalog,
    ) -> Self {
        self.local_quest_assists = catalog;
        self
    }

    pub(crate) fn local_quest_assists(&self, uid: &str) -> Option<&dtnext_rules::social::LocalQuestAssistCatalog> {
        let catalog = &self.local_quest_assists;
        if self.auth_mode != AuthMode::Single || catalog.display_limit == 0 {
            return None;
        }
        let registered = self.registered_social_ids()?;
        (registered.len() == 1 && registered[0] == uid).then_some(catalog)
    }

    pub fn with_user_accounts(
        mut self,
        cfg: Option<&dtnext_config::UserAccountsConfig>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            (self.auth_mode == AuthMode::Managed) == cfg.is_some(),
            "auth_mode=managed and [user_accounts] must be configured together"
        );
        self.accounts = cfg.map(crate::user_accounts::Accounts::open).transpose()?;
        Ok(self)
    }

    pub fn with_external_pay(
        mut self,
        cfg: Option<&dtnext_config::ExternalPayConfig>,
        durable: bool,
        free_cash: bool,
    ) -> dtnext_config::Result<Self> {
        if let Some(cfg) = cfg {
            if !durable || free_cash || self.auth_mode != AuthMode::Single {
                return Err(dtnext_config::Error::config("外部支付需要单账号模式及分片持久化，且必须关闭免费现金购买"));
            }
            self.external_pay = Some(crate::server::external_pay::Gateway::new(cfg)
                .map_err(|_| dtnext_config::Error::config("外部支付配置无效：请核对商户、证书、环境变量及核价表"))?);
        }
        Ok(self)
    }

    pub fn with_building_emoji_catalog(
        mut self,
        catalog: &std::collections::BTreeMap<String, Vec<String>>,
    ) -> dtnext_config::Result<Self> {
        let valid = |id: &str| !id.is_empty() && id.len() <= 96
            && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
        if catalog.iter().any(|(emoji, items)| !valid(emoji) || items.iter().any(|item| !valid(item))) {
            return Err(dtnext_config::Error::config("基建表情目录含无效 ID"));
        }
        self.building_emoji_catalog = catalog.clone();
        Ok(self)
    }

    pub fn with_survey_urls(
        mut self,
        urls: &std::collections::BTreeMap<String, String>,
    ) -> dtnext_config::Result<Self> {
        for (id, raw) in urls {
            let url = url::Url::parse(raw)
                .ok()
                .filter(|url| {
                    url.scheme() == "https"
                        && url.has_host()
                        && url.username().is_empty()
                        && url.password().is_none()
                })
                .filter(|_| !id.is_empty() && id.trim() == id)
                .ok_or_else(|| dtnext_config::Error::config(format!("无效问卷配置：{id}")))?;
            self.survey_urls.insert(id.clone(), url);
        }
        Ok(self)
    }

    pub(crate) fn survey_url(&self, id: &str) -> Option<&str> {
        self.survey_urls.get(id).map(url::Url::as_str)
    }

    pub fn with_arkhub(mut self, port: u16, host: Option<String>) -> Self {
        self.arkhub = crate::arkhub::Gateway::new(port, host);
        self
    }

    pub fn with_arkhub_pixel_review(mut self, env: Option<&str>, origin: Option<&str>) -> dtnext_config::Result<Self> {
        use sha2::{Digest, Sha256};
        if let Some(env) = env {
            let token = std::env::var(env).ok().filter(|value| {
                (32..=256).contains(&value.len()) &&
                    value.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            }).ok_or_else(|| dtnext_config::Error::config("奇象巡展画像审核凭据无效"))?;
            if token == self.secret {
                return Err(dtnext_config::Error::config("画像审核凭据不得与游戏凭据相同"));
            }
            self.arkhub_pixel_review_token = Some(Sha256::digest(token).into());
        }
        if let Some(origin) = origin {
            let parsed = url::Url::parse(origin).ok().filter(|url| {
                matches!(url.scheme(), "http" | "https") && url.host().is_some()
                    && url.username().is_empty() && url.password().is_none()
                    && url.path() == "/" && url.query().is_none() && url.fragment().is_none()
            }).ok_or_else(|| dtnext_config::Error::config("画像公开源站必须为 HTTP(S) origin"))?;
            self.arkhub_pixel_public_origin = Some(parsed);
        }
        Ok(self)
    }

    pub(crate) fn arkhub_pixel_reviewer(&self, headers: &http::HeaderMap) -> bool {
        use sha2::{Digest, Sha256};
        use subtle::ConstantTimeEq;
        let mut values = headers.get_all(http::header::AUTHORIZATION).iter();
        let token = values.next().and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        token.zip(self.arkhub_pixel_review_token).is_some_and(|(token, expected)| {
            let actual: [u8; 32] = Sha256::digest(token).into();
            values.next().is_none() && actual.ct_eq(&expected).into()
        })
    }

    pub(crate) fn arkhub(&self) -> &crate::arkhub::Gateway {
        &self.arkhub
    }

    pub fn with_autochess(mut self, port: Option<u16>, host: Option<String>) -> Self {
        self.autochess = port.map(|port| (port, host));
        self
    }

    pub fn with_enemy_duel(mut self, port: Option<u16>, host: Option<String>) -> Self {
        self.enemy_duel = crate::enemy_duel::Gateway::new(port, host);
        self
    }

    pub(crate) fn enemy_duel(&self) -> &crate::enemy_duel::Gateway {
        &self.enemy_duel
    }

    pub fn with_multiplay(mut self, port: Option<u16>, host: Option<String>) -> Self {
        self.multiplay = crate::multiplay::Gateway::new(port, host);
        self
    }

    pub fn with_multiplay_outbox(mut self, path: Option<&std::path::Path>) -> anyhow::Result<Self> {
        self.multiplay = self.multiplay.with_outbox(path)?;
        Ok(self)
    }

    pub fn with_multiplay_policy(mut self, policy: dtnext_config::MultiplayPolicy) -> std::io::Result<Self> {
        self.multiplay_client_logs = policy.client_log_dir.as_deref()
            .map(crate::multiplay_client_logs::Sink::open).transpose()?;
        self.multiplay_policy = policy;
        Ok(self)
    }

    pub(crate) fn multiplay(&self) -> &crate::multiplay::Gateway {
        &self.multiplay
    }

    pub fn with_multiplay_v3(mut self, port: Option<u16>, host: Option<String>) -> Self {
        self.multiplay_v3 = crate::multiplay_v3::Gateway::new(port, host);
        self
    }

    pub(crate) fn multiplay_v3(&self) -> &crate::multiplay_v3::Gateway {
        &self.multiplay_v3
    }

    pub(crate) fn is_team_quest(&self, activity_id: &str) -> bool {
        self.router.is_team_quest(activity_id)
    }

    pub(crate) fn is_multiplay_v3(&self, activity_id: &str) -> bool {
        self.router.is_multiplay_v3(activity_id)
    }

    pub(crate) fn autochess_address(&self, request_host: &str) -> Option<String> {
        let (port, host) = self.autochess.as_ref()?;
        let host = host.as_deref().unwrap_or(request_host);
        crate::gateway_address::hostname(host, *port)
    }

    pub(crate) fn autochess_uid_is_valid(&self, uid: &str) -> bool {
        match self.auth_mode {
            AuthMode::Single => uid == self.uid,
            AuthMode::Dev => valid_dev_uid(uid),
            AuthMode::Managed => self.accounts.as_ref().is_some_and(|a| a.has_account(uid)),
        }
    }

    /// 服务端 HTTP 抓包环（管理控制台「抓包」页的数据源）。
    pub fn capture(&self) -> &Arc<Capture> {
        &self.capture
    }

    pub fn auth_mode(&self) -> AuthMode {
        self.auth_mode
    }

    /// 登录响应体（失败只返回 result 3：body 来自契约 results 表，与旧实现逐字节一致）。
    ///
    /// single 模式接受任意 token（包括空值），dev 模式要求合法的开发账号 UID。
    pub fn login_body(&self, token: &str) -> Vec<u8> {
        self.login_with_build(token, None, None)
    }

    pub(crate) fn observed_build(&self, uid: &str) -> Option<ReleaseHint> {
        let builds = self.observed_builds.lock().ok()?;
        let (at, build) = builds.get(uid)?;
        (at.elapsed() <= Duration::from_secs(12 * 3600)).then(|| build.clone())
    }

    pub(crate) fn login_with_build(&self, token: &str, client: Option<&str>, assets: Option<&str>) -> Vec<u8> {
        let observe = |uid: &str| {
            let Ok(mut builds) = self.observed_builds.lock() else { return; };
            builds.remove(uid);
            if let Some(hint) = ReleaseHint::new(client, assets) {
                if builds.len() >= 4096 {
                    let oldest = builds.iter().min_by_key(|(_, entry)| entry.0).map(|(key, _)| key.clone());
                    if let Some(oldest) = oldest { builds.remove(&oldest); }
                }
                builds.insert(uid.to_owned(), (Instant::now(), hint));
            }
        };
        let token = token.trim();
        let uid = match self.auth_mode {
            AuthMode::Managed => {
                if let Some(uid) = self.accounts.as_ref().and_then(|a| a.game_uid(token)) {
                    observe(&uid);
                    return serde_json::json!({
                        "result": 0, "uid": uid, "secret": token, "serviceLicenseVersion": 0,
                        "majorVersion": self.major_version
                    }).to_string().into_bytes();
                }
                return dtnext_contract::results::body_bytes(
                    dtnext_contract::results::LOGIN_INVALID_TOKEN,
                ).to_vec();
            }
            AuthMode::Single => self.uid.as_str(),
            AuthMode::Dev => {
                if !valid_dev_uid(token) {
                    return dtnext_contract::results::body_bytes(
                        dtnext_contract::results::LOGIN_INVALID_TOKEN,
                    )
                    .to_vec();
                }
                token
            }
        };
        observe(uid);
        format!(
            r#"{{"result":0,"uid":"{}","secret":"{}","serviceLicenseVersion":0,"majorVersion":"{}"}}"#,
            uid, self.secret, self.major_version
        )
        .into_bytes()
    }

    /// 校验请求凭据；成功返回该请求对应的玩家 uid。
    pub fn authenticate(&self, uid: Option<&str>, secret: Option<&str>) -> Option<String> {
        if self.auth_mode == AuthMode::Managed {
            let actual = self.accounts.as_ref()?.game_uid(secret?)?;
            return (uid? == actual).then_some(actual);
        }
        if !matches!(secret, Some(value) if value == self.secret) {
            return None;
        }
        match self.auth_mode {
            AuthMode::Managed => None,
            AuthMode::Single => match uid {
                Some(value) if value == self.uid => Some(self.uid.clone()),
                _ => None,
            },
            AuthMode::Dev => match uid {
                Some(value) if valid_dev_uid(value) => Some(value.to_string()),
                _ => None,
            },
        }
    }

    /// SDK 会话端点（/user/auth 等）用的 uid 解析：single 固定账号、dev 按 token 即 uid
    /// （token 非法时退回固定账号，这些端点在客户端登录链早期、不能把流程卡住）。
    pub fn sdk_uid(&self, token: &str) -> String {
        match self.auth_mode {
            AuthMode::Managed => self.accounts.as_ref().and_then(|a| a.game_uid(token)).unwrap_or_default(),
            AuthMode::Single => self.uid.clone(),
            AuthMode::Dev => {
                let token = token.trim();
                if valid_dev_uid(token) {
                    token.to_string()
                } else {
                    self.uid.clone()
                }
            }
        }
    }

    pub fn check_auth(&self, uid: Option<&str>, secret: Option<&str>) -> bool {
        self.authenticate(uid, secret).is_some()
    }

    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        self.router.handle_for(uid)
    }

    /// 社交关系存储（好友/申请/星标）。
    pub fn social(&self) -> &SocialStore {
        &self.social
    }

    pub(crate) fn registered_social_ids(&self) -> Option<Arc<[String]>> {
        self.router.registered_social_ids()
    }

    pub(crate) fn social_name_candidates(&self, name: &str) -> Option<Vec<String>> {
        self.router.social_name_candidates(name)
    }

    pub fn shard_count(&self) -> usize {
        self.router.len()
    }

    pub fn shard_handle_at(&self, index: usize) -> Option<&dtnext_shard::ShardHandle> {
        self.router.handle_at(index)
    }

    /// 优雅关停：让每个分片写最终快照、关闭 WAL 后退出（阻塞直到完成）。
    pub fn shutdown(&self) -> anyhow::Result<()> {
        self.router.shutdown()
    }
}

/// dev 模式的 uid 约束：非空、≤64、字母数字开头、仅 [A-Za-z0-9_.-]。
pub(crate) fn valid_dev_uid(uid: &str) -> bool {
    if uid.is_empty() || uid.len() > 64 {
        return false;
    }
    let mut chars = uid.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

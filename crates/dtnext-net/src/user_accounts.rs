//! Managed local accounts. The operator's gateway sends SMS and verifies identity;
//! it never receives passwords, session tokens or player state.
use anyhow::{bail, ensure, Context, Result};
use dtnext_contract::{Body, handler::Account as Handler};
use dtnext_config::UserAccountsConfig;
use dtnext_store::AuxStore;
use rand::{rngs::OsRng, Rng, RngCore};
use ring::{digest, hmac, pbkdf2};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::IpAddr,
    num::NonZeroU32,
    path::Path,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const UNKNOWN: i32 = 65_535;
const SESSION_TTL: u64 = 86_400;
const GAME_NOT_ALLOWED: i64 = i64::MAX;
const CODE_TTL: u64 = 300;
const MAX_TRANSIENT: usize = 16_384;
const PASSWORD_ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

type Key = [u8; 32];

pub(crate) struct Accounts {
    db: AuxStore,
    inner: Mutex<Inner>,
    pepper: hmac::Key,
    agreement: u64,
    require_identity: bool,
    gateway: Option<Gateway>,
    work: Arc<tokio::sync::Semaphore>,
}

struct Gateway {
    client: reqwest::Client,
    base: url::Url,
    token: Zeroizing<String>,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<Key, Session>,
    codes: HashMap<(Key, i64), Challenge>,
    // Separate buckets for SMS, password, and identity. Keys are not loggable PII.
    limits: HashMap<(Key, u8), (u64, u8)>,
}

struct Session {
    uid: String,
    game: Arc<GameSession>,
}

/// An ArkHub connection keeps this grant so it can check revocation without locking account storage.
pub(crate) struct GameSession {
    issued: u64,
    game_on: AtomicI64,
}

impl GameSession {
    pub(crate) fn active(&self) -> bool {
        self.active_at(now())
    }

    fn active_at(&self, at: u64) -> bool {
        at.saturating_sub(self.issued) < SESSION_TTL
            && self.game_on.load(Ordering::Acquire) <= china_day(at)
    }

    fn set_game_on(&self, day: Option<i64>) {
        self.game_on.store(day.unwrap_or(GAME_NOT_ALLOWED), Ordering::Release);
    }
}

struct Challenge {
    digest: Key,
    issued: u64,
    tries: u8,
    ready: bool,
}

#[derive(Serialize, Deserialize)]
struct Account {
    uid: String,
    phone: Key,
    salt: [u8; 16],
    password: Key,
    adult_on: Option<i64>,
    agreement: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verdict {
    verified: bool,
    is_minor: Option<bool>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn phone_format(s: &str) -> bool {
    s.len() == 11
        && s.starts_with('1')
        && matches!(s.as_bytes()[1], b'3'..=b'9')
        && s.bytes().all(|x| x.is_ascii_digit())
}

fn pw_format(s: &str) -> bool {
    (8..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!@#$%^&*".contains(&b))
        && s.bytes().any(|b| b.is_ascii_alphabetic())
        && s.bytes().any(|b| b.is_ascii_digit())
}

fn random<const N: usize>() -> [u8; N] {
    let mut key = [0; N];
    OsRng.fill_bytes(&mut key);
    key
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(result, "{b:02x}");
    }
    result
}

fn token_key(token: &str) -> Option<Key> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        digest::digest(&digest::SHA256, token.as_bytes())
            .as_ref()
            .try_into()
            .ok()?,
    )
}

fn unlock_password(salt: &[u8], password: &str) -> Key {
    let mut key = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        PASSWORD_ROUNDS,
        salt,
        password.as_bytes(),
        &mut key,
    );
    key
}

fn china_day(at: u64) -> i64 {
    (at.saturating_add(8 * 3600) / 86_400) as i64
}

fn id_adult_on(id: &str, at: u64) -> Option<i64> {
    let b = id.as_bytes();
    if b.len() != 18
        || !b[..17].iter().all(u8::is_ascii_digit)
        || b[..6] == *b"000000"
        || b[14..17] == *b"000"
    {
        return None;
    }
    let weights = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let checksum: usize = b[..17]
        .iter()
        .zip(weights)
        .map(|(b, w)| usize::from(b - b'0') * w)
        .sum();
    if b"10X98765432"[checksum % 11] != b[17].to_ascii_uppercase() {
        return None;
    }
    let year: i64 = id[6..10].parse().ok()?;
    let month: usize = id[10..12].parse().ok()?;
    let day: i64 = id[12..14].parse().ok()?;
    let leap = |y| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    fn days_before(y: i64) -> i64 {
        let leap_days = |n| n / 4 - n / 100 + n / 400;
        (y - 1970) * 365 + leap_days(y - 1) - leap_days(1969)
    }
    let date = |y, m: usize, d: i64| {
        days_before(y)
            + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][m - 1]
            + i64::from(m > 2 && leap(y))
            + d
            - 1
    };
    let today = china_day(at);
    if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    let max = if month == 2 && leap(year) {
        29
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1]
    };
    if !(1..=max).contains(&day) || date(year, month, day) > today {
        return None;
    }
    Some(date(year + 18, month, day))
}

impl Gateway {
    fn open(cfg: &UserAccountsConfig) -> Result<Self> {
        let mut base =
            url::Url::parse(&cfg.gateway_url).context("invalid user account gateway URL")?;
        let loopback = base
            .host_str()
            .and_then(|s| s.trim_matches(&['[', ']'][..]).parse::<IpAddr>().ok())
            .is_some_and(|ip| ip.is_loopback());
        ensure!(
            (base.scheme() == "https" || (base.scheme() == "http" && loopback))
                && base.has_host()
                && base.username().is_empty()
                && base.password().is_none()
                && base.query().is_none()
                && base.fragment().is_none(),
            "invalid user account gateway URL"
        );
        if !base.path().ends_with('/') {
            base.path_segments_mut()
                .map_err(|_| anyhow::anyhow!("invalid account gateway path"))?
                .push("");
        }
        let token = Zeroizing::new(
            std::env::var(&cfg.gateway_token_env).context("account gateway token is missing")?,
        );
        ensure!(
            token.len() >= 32 && token.len() <= 512 && token.bytes().all(|c| c.is_ascii_graphic()),
            "invalid account gateway token"
        );
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok(Self {
            client,
            base,
            token,
        })
    }

    async fn post(&self, path: &str, value: &Value) -> Result<Vec<u8>> {
        let mut response = self
            .client
            .post(self.base.join(path)?)
            .bearer_auth(self.token.as_str())
            .json(value)
            .send()
            .await?
            .error_for_status()?;
        ensure!(
            response.status().is_success(),
            "account gateway did not accept request"
        );
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                body.len().saturating_add(chunk.len()) <= 1024,
                "account gateway response is too large"
            );
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

impl Inner {
    fn allow(&mut self, key: Key, kind: u8, at: u64, window: u64, max: u8) -> bool {
        self.limits.retain(|_, (end, _)| *end > at);
        if self.limits.len() >= MAX_TRANSIENT && !self.limits.contains_key(&(key, kind)) {
            return false;
        }
        let (_, count) = self.limits.entry((key, kind)).or_insert((at + window, 0));
        if *count >= max {
            return false;
        }
        *count += 1;
        true
    }

    fn challenge(&mut self, key: (Key, i64), candidate: &Key, at: u64) -> bool {
        let Some(code) = self.codes.get_mut(&key) else {
            return false;
        };
        if !code.ready || code.tries >= 5 || at.saturating_sub(code.issued) >= CODE_TTL {
            return false;
        }
        code.tries += 1;
        bool::from(code.digest.ct_eq(candidate))
    }
}

impl Accounts {
    pub(crate) fn open(cfg: &UserAccountsConfig) -> Result<Arc<Self>> {
        ensure!(
            cfg.agreement_version > 0,
            "account agreement version must be positive"
        );
        let pepper =
            Zeroizing::new(std::env::var(&cfg.pepper_env).context("account pepper is missing")?);
        ensure!(
            (32..=512).contains(&pepper.len()),
            "invalid account pepper length"
        );
        let pepper = hmac::Key::new(hmac::HMAC_SHA256, pepper.as_bytes());
        let gateway = if cfg.provisioned_only {
            ensure!(
                !cfg.require_identity && cfg.gateway_url.is_empty() && cfg.gateway_token_env.is_empty(),
                "provisioned-only accounts require an explicit identity policy and no gateway"
            );
            None
        } else {
            Some(Gateway::open(cfg)?)
        };
        let db = AuxStore::open(Path::new(&cfg.store_path), 8 * 1024 * 1024)?;
        let marker_domain: &[u8] = if cfg.provisioned_only {
            b"dtnext/accounts/provisioned/pepper/v1"
        } else {
            b"dtnext/accounts/pepper/v1"
        };
        let marker = hmac::sign(&pepper, marker_domain);
        match db.aux_get("account/pepper/v1")? {
            Some(previous) => ensure!(
                bool::from(previous.as_slice().ct_eq(marker.as_ref())),
                "account pepper does not match database"
            ),
            None => db.aux_set_durable("account/pepper/v1", marker.as_ref())?,
        }
        Ok(Arc::new(Self {
            db,
            inner: Mutex::new(Inner::default()),
            pepper,
            agreement: cfg.agreement_version,
            require_identity: cfg.require_identity,
            gateway,
            work: Arc::new(tokio::sync::Semaphore::new(8)),
        }))
    }

    fn keyed(&self, domain: &str, data: &str) -> Key {
        let mut h = hmac::Context::with_key(&self.pepper);
        h.update(domain.as_bytes());
        h.update(&[0]);
        h.update(data.as_bytes());
        h.sign().as_ref().try_into().expect("SHA-256 size")
    }

    fn phone(&self, phone: &str) -> Key {
        self.keyed("phone/v1", phone)
    }

    fn code_digest(&self, phone: Key, purpose: i64, code: &str) -> Key {
        self.keyed("sms/v1", &format!("{}:{purpose}:{code}", hex(&phone)))
    }

    fn lookup(&self, phone: Key) -> Result<Option<Account>> {
        let Some(uid) = self.db.aux_get(&format!("phone/{}", hex(&phone)))? else {
            return Ok(None);
        };
        self.account(std::str::from_utf8(&uid)?)
    }

    fn account(&self, uid: &str) -> Result<Option<Account>> {
        self.db
            .aux_get(&format!("account/uid/{uid}"))?
            .map(|raw| dtnext_json::from_slice(&raw).map_err(Into::into))
            .transpose()
    }

    fn game_on(&self, account: &Account) -> Option<i64> {
        if account.agreement != self.agreement {
            return None;
        }
        account
            .adult_on
            .or_else(|| (!self.require_identity).then_some(0))
    }

    pub(crate) fn game_uid(&self, token: &str) -> Option<String> {
        self.with_game_session(token, |session| session.uid.clone())
    }

    pub(crate) fn game_session(&self, uid: &str, token: &str) -> Option<Arc<GameSession>> {
        self.with_game_session(token, |session| {
            (session.uid == uid).then(|| Arc::clone(&session.game))
        }).flatten()
    }

    fn with_game_session<T>(&self, token: &str, read: impl FnOnce(&Session) -> T) -> Option<T> {
        let key = token_key(token)?;
        let lock = self.inner.lock().ok()?;
        let session = lock.sessions.get(&key)?;
        session.game.active().then(|| read(session))
    }

    /// Login notification preserves the session; logout revokes only the
    /// authenticated token, never another session belonging to that player.
    pub(crate) fn notify_game_session(
        &self,
        uid: &str,
        game_secret: &str,
        sdk_token: &str,
        logout: bool,
    ) -> bool {
        let Some(game_key) = token_key(game_secret) else {
            return false;
        };
        let Some(sdk_key) = token_key(sdk_token) else {
            return false;
        };
        if !bool::from(game_key.ct_eq(&sdk_key)) {
            return false;
        }

        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let Some(session) = inner.sessions.get(&sdk_key) else {
            return false;
        };
        if session.uid != uid || !session.game.active() {
            return false;
        }
        if logout {
            session.game.set_game_on(None);
            inner.sessions.remove(&sdk_key);
        }
        true
    }

    pub(crate) fn has_account(&self, uid: &str) -> bool {
        crate::state::valid_dev_uid(uid) && self.account(uid).ok().flatten().is_some()
    }

    fn session_account(&self, inner: &Inner, key: &Key, at: u64) -> Result<Account> {
        let session = inner
            .sessions
            .get(key)
            .filter(|s| at.saturating_sub(s.game.issued) < SESSION_TTL)
            .ok_or_else(|| anyhow::anyhow!("invalid local session"))?;
        self.account(&session.uid)?.context("local account missing")
    }

    fn fields(&self, account: &Account) -> Value {
        json!({
            "uid": account.uid, "isAuthenticate": account.adult_on.is_some(),
            "isMinor": account.adult_on.is_some_and(|day| day > china_day(now())),
            "needAuthenticate": self.require_identity && account.adult_on.is_none(),
            "isLatestUserAgreement": account.agreement == self.agreement,
            "localOnly": true
        })
    }

    fn session_available(inner: &mut Inner, at: u64) -> Result<()> {
        inner
            .sessions
            .retain(|_, s| at.saturating_sub(s.game.issued) < SESSION_TTL);
        ensure!(
            inner.sessions.len() < MAX_TRANSIENT,
            "too many active sessions"
        );
        Ok(())
    }

    fn issue(&self, inner: &mut Inner, account: &Account, at: u64, timestamp: bool) -> Value {
        let token = hex(&random::<32>());
        inner.sessions.insert(
            token_key(&token).expect("generated token"),
            Session {
                uid: account.uid.clone(),
                game: Arc::new(GameSession {
                    issued: at,
                    game_on: AtomicI64::new(self.game_on(account).unwrap_or(GAME_NOT_ALLOWED)),
                }),
            },
        );
        let mut fields = self.fields(account);
        fields["result"] = 0.into();
        fields["role"] = 1.into();
        fields["token"] = token.into();
        if timestamp {
            fields["issuedAt"] = at.into();
            fields["expiresIn"] = (at + SESSION_TTL).into();
        }
        fields
    }

    fn refresh_sessions(&self, inner: &mut Inner, account: &Account, keep: Option<&Key>) {
        let game_on = self.game_on(account);
        inner.sessions.retain(|key, session| {
            if session.uid != account.uid {
                return true;
            }
            if keep.is_some_and(|same| same != key) {
                session.game.set_game_on(None);
                return false;
            }
            session.game.set_game_on(game_on);
            true
        });
    }

    pub(crate) async fn dispatch(self: &Arc<Self>, handler: Handler, body: Body) -> Result<Value> {
        if self.gateway.is_none() {
            ensure!(
                matches!(handler, Handler::UserLogin | Handler::UserAuth | Handler::UserUpdateAgreement),
                "unavailable in provisioned-only account mode"
            );
        }
        let permit = Arc::clone(&self.work)
            .try_acquire_owned()
            .context("account service busy")?;
        match handler {
            Handler::UserSendSmsCode => self.send_sms(&body).await,
            Handler::UserAuthenticateIdentity => self.verify_identity(&body, permit).await,
            _ => {
                let service = Arc::clone(self);
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    service.local(handler, &body)
                })
                .await?
            }
        }
    }

    async fn send_sms(&self, body: &Body) -> Result<Value> {
        let number = required(body, "account", 11)?;
        let purpose = body
            .i64(&["type"])
            .ok()
            .flatten()
            .context("missing SMS purpose")?;
        ensure!(
            matches!(purpose, 0 | 1 | 101 | 102 | 103) && phone_format(&number),
            "invalid SMS request"
        );
        let phone = self.phone(&number);
        let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
        let digest = self.code_digest(phone, purpose, &code);
        let at = now();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            let exists = self.lookup(phone)?.is_some();
            if (matches!(purpose, 0 | 101) && exists)
                || (matches!(purpose, 1 | 102 | 103) && !exists)
            {
                // Same response for ineligible accounts; do not send.
                return Ok(json!({"result":0,"code":""}));
            }
            inner
                .codes
                .retain(|_, c| at.saturating_sub(c.issued) < CODE_TTL);
            ensure!(
                inner.codes.len() < MAX_TRANSIENT
                    && inner.allow(phone, 1, at, 60, 1)
                    && inner.allow(phone, 4, at, 3600, 6)
                    && inner.allow([0; 32], 1, at, 60, 30),
                "SMS send limit reached"
            );
            inner.codes.insert(
                (phone, purpose),
                Challenge {
                    digest,
                    issued: at,
                    tries: 0,
                    ready: false,
                },
            );
        }
        let payload = json!({"phone":number,"purpose":purpose,"code":code,"expiresIn":CODE_TTL});
        self.gateway.as_ref().context("account gateway disabled")?.post("sms/send", &payload).await?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        if let Some(challenge) = inner
            .codes
            .get_mut(&(phone, purpose))
            .filter(|c| c.digest == digest)
        {
            challenge.ready = true;
        }
        Ok(json!({"result":0,"code":""}))
    }

    async fn verify_identity(
        self: &Arc<Self>,
        body: &Body,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) -> Result<Value> {
        let name = required(body, "name", 96)?;
        let id = required(body, "idCardNum", 18)?.to_ascii_uppercase();
        let key = session_key(body)?;
        let at = now();
        ensure!(
            !name.trim().is_empty() && !name.chars().any(char::is_control),
            "invalid identity name"
        );
        let adult_on = id_adult_on(&id, at).context("invalid identity document")?;
        let minor = adult_on > china_day(at);
        let identity = format!("identity/{}", hex(&self.keyed("identity/v1", &id)));
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            let account = self.session_account(&inner, &key, at)?;
            ensure!(
                account.adult_on.is_none()
                    && inner.allow(self.keyed("uid/v1", &account.uid), 3, at, 3600, 5),
                "identity check unavailable"
            );
        }
        let payload = json!({"name":name,"idCardNum":id});
        let verdict: Verdict =
            dtnext_json::from_slice(&self.gateway.as_ref().context("account gateway disabled")?.post("identity/verify", &payload).await?)?;
        ensure!(
            verdict.verified && verdict.is_minor == Some(minor),
            "identity could not be verified"
        );

        let service = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            service.commit_identity(key, identity, adult_on)
        })
        .await?
    }

    fn commit_identity(&self, key: Key, identity: String, adult_on: i64) -> Result<Value> {
        let minor = adult_on > china_day(now());
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let mut account = self.session_account(&inner, &key, now())?;
        ensure!(
            account.adult_on.is_none() && self.db.aux_get(&identity)?.is_none(),
            "identity has already been bound"
        );
        account.adult_on = Some(adult_on);
        self.db.aux_apply_durable(
            &[
                (
                    format!("account/uid/{}", account.uid),
                    serde_json::to_vec(&account)?,
                ),
                (identity, account.uid.as_bytes().to_vec()),
            ],
            &[],
        )?;
        self.refresh_sessions(&mut inner, &account, None);
        Ok(json!({"result":0,"message":"OK","isMinor":minor,"localOnly":true}))
    }
}

fn required(body: &Body, field: &'static str, max: usize) -> Result<String> {
    if let Ok(Some(value)) = body.string(&[field]) {
        if !value.is_empty() && value.len() <= max {
            return Ok(value);
        }
    }
    bail!("missing or invalid account field");
}

fn session_key(body: &Body) -> Result<Key> {
    token_key(&required(body, "token", 64)?).context("invalid local session")
}

fn sms(body: &Body, field: &'static str) -> Result<String> {
    let code = required(body, field, 6)?;
    ensure!(
        code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
        "invalid SMS proof"
    );
    Ok(code)
}

pub(crate) fn failure(handler: Handler) -> Value {
    let message = "本地账户请求未通过：请核对凭据、验证码或服务配置后重试";
    match handler {
        Handler::UserAuthenticateIdentity | Handler::UserCheckIdCard => {
            json!({"result":UNKNOWN,"message":message})
        }
        Handler::UserSendSmsCode => json!({"result":UNKNOWN,"code":"LOCAL_ACCOUNT_REQUEST_FAILED"}),
        Handler::UserRegister
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck => json!({"result":UNKNOWN,"errMsg":message}),
        _ => json!({"result":UNKNOWN}),
    }
}

impl Accounts {
    fn insert_account(&self, phone: Key, salt: [u8; 16], password: Key) -> Result<Account> {
        ensure!(self.lookup(phone)?.is_none(), "phone already bound");
        let uid = (0..8)
            .find_map(|_| {
                let id = OsRng
                    .gen_range(100_000_000_000u64..1_000_000_000_000)
                    .to_string();
                match self.account(&id) {
                    Ok(None) => Some(Ok(id)),
                    Ok(Some(_)) => None,
                    Err(err) => Some(Err(err)),
                }
            })
            .context("could not allocate account UID")??;
        let account = Account {
            uid,
            phone,
            salt,
            password,
            adult_on: None,
            agreement: 0,
        };
        self.db.aux_apply_durable(
            &[
                (
                    format!("account/uid/{}", account.uid),
                    serde_json::to_vec(&account)?,
                ),
                (
                    format!("phone/{}", hex(&phone)),
                    account.uid.as_bytes().to_vec(),
                ),
            ],
            &[],
        )?;
        Ok(account)
    }

    fn password_login(&self, body: &Body, at: u64) -> Result<Value> {
        let number = required(body, "account", 11)?;
        let password = Zeroizing::new(required(body, "password", 16)?);
        ensure!(
            phone_format(&number) && pw_format(&password),
            "invalid login"
        );
        let phone = self.phone(&number);
        let account = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            ensure!(
                inner.allow(phone, 2, at, 300, 8) && inner.allow([0; 32], 2, at, 60, 120),
                "password login limit"
            );
            self.lookup(phone)?
        };
        let salt = account.as_ref().map_or([0; 16], |a| a.salt);
        let attempt = unlock_password(&salt, &password);
        let account = account.context("invalid login")?;
        ensure!(
            bool::from(attempt.ct_eq(&account.password)),
            "invalid login"
        );
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let current = self.lookup(phone)?.context("invalid login")?;
        ensure!(
            current.uid == account.uid && current.salt == salt,
            "credentials changed"
        );
        Self::session_available(&mut inner, at)?;
        Ok(self.issue(&mut inner, &current, at, false))
    }

    fn local(&self, handler: Handler, body: &Body) -> Result<Value> {
        let at = now();
        if handler == Handler::UserLogin {
            return self.password_login(body, at);
        }
        if matches!(handler, Handler::UserRegister | Handler::UserLoginBySmsCode) {
            let number = required(body, "account", 11)?;
            ensure!(phone_format(&number), "invalid phone");
            let phone = self.phone(&number);
            let code = sms(body, "smsCode")?;
            let register = handler == Handler::UserRegister;
            let purpose = if register { 0 } else { 1 };
            let proof = self.code_digest(phone, purpose, &code);
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            Self::session_available(&mut inner, at)?;
            ensure!(
                inner.challenge((phone, purpose), &proof, at),
                "invalid SMS proof"
            );
            if !register {
                let account = self.lookup(phone)?.context("invalid login")?;
                inner.codes.remove(&(phone, purpose));
                return Ok(self.issue(&mut inner, &account, at, true));
            }
            let password = Zeroizing::new(required(body, "password", 16)?);
            ensure!(pw_format(&password), "invalid password");
            let salt = random();
            // Derive outside the account lock. The proof has a single owner from here on.
            inner.codes.remove(&(phone, purpose));
            drop(inner);
            let password = unlock_password(&salt, &password);
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            let at = now();
            Self::session_available(&mut inner, at)?;
            let account = self.insert_account(phone, salt, password)?;
            return Ok(self.issue(&mut inner, &account, at, true));
        }
        let key = session_key(body)?;
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let mut account = self.session_account(&inner, &key, at)?;
        let uid_key = format!("account/uid/{}", account.uid);
        match handler {
            Handler::UserAuth => Ok(self.fields(&account)),
            Handler::UserCheckIdCard => {
                let id = required(body, "idCardNum", 18)?;
                let adult_on = id_adult_on(&id, at).context("invalid identity document")?;
                let minor = adult_on > china_day(at);
                Ok(json!({"result":0,"message":"OK","isMinor":minor,"localOnly":true}))
            }
            Handler::UserUpdateAgreement => {
                if account.agreement != self.agreement {
                    account.agreement = self.agreement;
                    self.db
                        .aux_set_durable(&uid_key, &serde_json::to_vec(&account)?)?;
                    self.refresh_sessions(&mut inner, &account, None);
                }
                Ok(json!({"result":0,"localOnly":true}))
            }
            Handler::UserChangePhoneCheck => Ok(json!({"result":0,"errMsg":""})),
            Handler::UserChangePassword => {
                let new = Zeroizing::new(required(body, "newPassword", 16)?);
                ensure!(pw_format(&new), "invalid password");
                let code = sms(body, "phoneCode")?;
                let proof = self.code_digest(account.phone, 102, &code);
                let code_key = (account.phone, 102);
                ensure!(inner.challenge(code_key, &proof, at), "invalid SMS proof");
                inner.codes.remove(&code_key);
                let old_salt = account.salt;
                let old_phone = account.phone;
                let salt = random();
                drop(inner);
                let password = unlock_password(&salt, &new);
                let mut inner = self
                    .inner
                    .lock()
                    .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
                let mut account = self.session_account(&inner, &key, now())?;
                ensure!(
                    account.salt == old_salt && account.phone == old_phone,
                    "credentials changed"
                );
                account.salt = salt;
                account.password = password;
                self.db
                    .aux_set_durable(&uid_key, &serde_json::to_vec(&account)?)?;
                inner.codes.retain(|(phone, _), _| *phone != old_phone);
                self.refresh_sessions(&mut inner, &account, Some(&key));
                Ok(json!({"result":0,"errMsg":""}))
            }
            Handler::UserChangePhone => {
                let new = required(body, "newPhone", 11)?;
                ensure!(phone_format(&new), "invalid new phone");
                let phone = self.phone(&new);
                let old = account.phone;
                ensure!(
                    old != phone && self.lookup(phone)?.is_none(),
                    "phone already bound"
                );
                let old_code = sms(body, "phoneCode")?;
                let new_code = sms(body, "newPhoneCode")?;
                let old_ok =
                    inner.challenge((old, 103), &self.code_digest(old, 103, &old_code), at);
                // Do not burn attempts for an unrelated phone without proof of the old one.
                ensure!(
                    old_ok
                        && inner.challenge(
                            (phone, 101),
                            &self.code_digest(phone, 101, &new_code),
                            at
                        ),
                    "invalid SMS proof"
                );
                account.phone = phone;
                self.db.aux_apply_durable(
                    &[
                        (uid_key, serde_json::to_vec(&account)?),
                        (
                            format!("phone/{}", hex(&phone)),
                            account.uid.as_bytes().to_vec(),
                        ),
                    ],
                    &[format!("phone/{}", hex(&old))],
                )?;
                inner
                    .codes
                    .retain(|(number, _), _| *number != old && *number != phone);
                self.refresh_sessions(&mut inner, &account, Some(&key));
                Ok(json!({"result":0,"errMsg":""}))
            }
            _ => bail!("unsupported account action"),
        }
    }
}

/// Offline operator command: the account DB is exclusively open to this process.
pub fn provision_from_reader(cfg: &UserAccountsConfig, input: impl std::io::Read) -> Result<String> {
    use std::io::Read;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        account: String,
        password: String,
    }

    ensure!(cfg.provisioned_only, "provisioning is only enabled in provisioned-only mode");
    let mut bytes = Zeroizing::new(Vec::new());
    input.take(1025).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1024, "invalid account input");
    let request: Request = dtnext_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("invalid account input"))?;
    let password = Zeroizing::new(request.password);
    ensure!(phone_format(&request.account) && password.len() >= 12 && pw_format(&password), "invalid account identifier or password");
    let accounts = Accounts::open(cfg)?;
    let phone = accounts.phone(&request.account);
    let salt = random();
    let password = unlock_password(&salt, &password);
    Ok(accounts.insert_account(phone, salt, password)?.uid)
}
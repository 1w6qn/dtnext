//! Managed local accounts. The operator's gateway sends SMS and verifies identity;
//! it never receives passwords, session tokens or player state.

mod gateway;
mod guest;
mod identity;
mod login;
mod profile;
mod session;

use anyhow::{ensure, Context, Result};
use dtnext_config::{clock::wall_seconds as now, UserAccountsConfig};
use dtnext_contract::{handler::Sdk, request};
use storage::AccountStore;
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
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

mod storage;
pub(crate) use guest::LocalGuests;

const SESSION_TTL: u64 = 86_400;
const GAME_NOT_ALLOWED: i64 = i64::MAX;
const CODE_TTL: u64 = 300;
const MAX_TRANSIENT: usize = 16_384;
const PASSWORD_ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

type Key = [u8; 32];

pub(crate) struct Accounts {
    db: AccountStore,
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

    fn unexpired_at(&self, at: u64) -> bool {
        at.saturating_sub(self.issued) < SESSION_TTL
    }

    fn active_at(&self, at: u64) -> bool {
        self.unexpired_at(at) && self.game_on.load(Ordering::Acquire) <= china_day(at)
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
    #[serde(flatten)]
    login: Login,
    adult_on: Option<i64>,
    agreement: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Login {
    Phone(PhoneLogin),
    Guest { device: Key },
}

#[derive(Serialize, Deserialize)]
struct PhoneLogin {
    phone: Key,
    salt: [u8; 16],
    password: Key,
}

impl Account {
    fn phone_login(&self) -> Result<&PhoneLogin> {
        match &self.login {
            Login::Phone(login) => Ok(login),
            Login::Guest { .. } => anyhow::bail!("account does not have a phone login"),
        }
    }

    fn phone_login_mut(&mut self) -> Result<&mut PhoneLogin> {
        match &mut self.login {
            Login::Phone(login) => Ok(login),
            Login::Guest { .. } => anyhow::bail!("account does not have a phone login"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Verdict {
    verified: bool,
    is_minor: Option<bool>,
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
        let marker_domain: &[u8] = if cfg.provisioned_only {
            b"dtnext/accounts/provisioned/pepper/v1"
        } else {
            b"dtnext/accounts/pepper/v1"
        };
        let marker = hmac::sign(&pepper, marker_domain);
        let db = AccountStore::open(Path::new(&cfg.store_path), marker.as_ref())?;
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

    pub(crate) async fn blocking<R: Send + 'static>(
        self: Arc<Self>,
        handler: Sdk,
        req: R,
        operation: fn(&Self, R) -> Result<Value>,
    ) -> Result<Value> {
        let permit = self.permit(handler)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation(&self, req)
        })
        .await?
    }
}

fn required(value: Option<String>, max: usize) -> Result<String> {
    value.filter(|v| !v.is_empty() && v.len() <= max).context("missing or invalid account field")
}

fn session_key(token: Option<String>) -> Result<Key> {
    token_key(&required(token, 64)?).context("invalid local session")
}

fn sms(code: Option<String>) -> Result<String> {
    let code = required(code, 6)?;
    ensure!(
        code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
        "invalid SMS proof"
    );
    Ok(code)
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

//! 微信支付 API v3：直连商户 Native 支付。
use super::{Charge, Keys, Paid, PayError, load_keys, nonce, now};
use base64::{Engine, engine::general_purpose::STANDARD};
use dtnext_core::config::WechatPayConfig;
use http::HeaderMap;
use reqwest::{Client, Method, StatusCode};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde::Deserialize;
use serde_json::json;

const HOST: &str = "https://api.mch.weixin.qq.com";
const NATIVE: &str = "/v3/pay/transactions/native";
const MAX_BODY: usize = 64 * 1024;
const MAX_SKEW: u64 = 300;

pub(super) struct Wechat {
    app_id: String,
    mch_id: String,
    merchant_serial: String,
    platform_key_id: String,
    keys: Keys,
    aead: LessSafeKey,
    http: Client,
}

#[derive(Deserialize)]
struct NativeReply {
    code_url: String,
}

#[derive(Deserialize)]
struct Failure {
    code: String,
}

#[derive(Deserialize)]
struct Transaction {
    appid: String,
    mchid: String,
    out_trade_no: String,
    trade_type: Option<String>,
    trade_state: String,
    transaction_id: Option<String>,
    amount: Option<Amount>,
}

#[derive(Deserialize)]
struct Amount {
    total: i64,
    currency: String,
}

#[derive(Deserialize)]
struct Notice {
    event_type: String,
    resource_type: String,
    resource: Resource,
}

#[derive(Deserialize)]
struct Resource {
    original_type: String,
    algorithm: String,
    nonce: String,
    #[serde(default)]
    associated_data: String,
    ciphertext: String,
}

fn valid_order(id: &str) -> bool {
    (6..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn header<'a>(headers: &'a HeaderMap, name: &'static str) -> Result<&'a str, PayError> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let value = values.next().ok_or(PayError::Invalid)?;
    if values.next().is_some() {
        return Err(PayError::Invalid);
    }
    value.to_str().map_err(|_| PayError::Invalid)
}

impl Wechat {
    pub(super) fn new(cfg: &WechatPayConfig, http: Client) -> Result<Self, PayError> {
        if !(1..=32).contains(&cfg.app_id.len())
            || !cfg.app_id.bytes().all(|b| b.is_ascii_alphanumeric())
            || !(1..=32).contains(&cfg.mch_id.len())
            || !cfg.mch_id.bytes().all(|b| b.is_ascii_digit())
            || !(1..=128).contains(&cfg.merchant_serial.len())
            || !cfg.merchant_serial.bytes().all(|b| b.is_ascii_hexdigit())
            || !(1..=128).contains(&cfg.platform_key_id.len())
            || !cfg
                .platform_key_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(PayError::Config);
        }
        let api_key = std::env::var(&cfg.api_v3_key_env).map_err(|_| PayError::Config)?;
        let aead = LessSafeKey::new(
            UnboundKey::new(&AES_256_GCM, api_key.as_bytes()).map_err(|_| PayError::Config)?,
        );
        let keys = load_keys(&cfg.private_key_file, &cfg.platform_public_key_file)?;
        Ok(Self {
            app_id: cfg.app_id.clone(),
            mch_id: cfg.mch_id.clone(),
            merchant_serial: cfg.merchant_serial.clone(),
            platform_key_id: cfg.platform_key_id.clone(),
            keys,
            aead,
            http,
        })
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: String,
    ) -> Result<(StatusCode, Vec<u8>), PayError> {
        let timestamp = now();
        let nonce = nonce();
        let message = format!("{method}\n{path}\n{timestamp}\n{nonce}\n{body}\n");
        let signature = self.keys.sign(message.as_bytes())?;
        let authorization = format!(
            "WECHATPAY2-SHA256-RSA2048 mchid=\"{}\",nonce_str=\"{nonce}\",timestamp=\"{timestamp}\",serial_no=\"{}\",signature=\"{signature}\"",
            self.mch_id, self.merchant_serial,
        );
        let mut request = self
            .http
            .request(method.clone(), format!("{HOST}{path}"))
            .header("Authorization", authorization)
            .header("Accept", "application/json")
            .header("Wechatpay-Serial", &self.platform_key_id);
        if method == Method::POST {
            request = request
                .header("Content-Type", "application/json")
                .body(body);
        }
        let mut response = request.send().await.map_err(|_| PayError::Upstream)?;
        let status = response.status();
        let headers = response.headers().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| PayError::Upstream)? {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(PayError::Upstream);
            }
            bytes.extend_from_slice(&chunk);
        }
        self.verify(&headers, &bytes)
            .map_err(|_| PayError::Upstream)?;
        Ok((status, bytes))
    }

    fn verify(&self, headers: &HeaderMap, body: &[u8]) -> Result<(), PayError> {
        if body.len() > MAX_BODY || header(headers, "wechatpay-serial")? != self.platform_key_id {
            return Err(PayError::Invalid);
        }
        let timestamp = header(headers, "wechatpay-timestamp")?;
        if !timestamp.bytes().all(|b| b.is_ascii_digit())
            || timestamp
                .parse::<i64>()
                .map_err(|_| PayError::Invalid)?
                .abs_diff(now())
                > MAX_SKEW
        {
            return Err(PayError::Invalid);
        }
        let nonce = header(headers, "wechatpay-nonce")?;
        if nonce.is_empty() || nonce.len() > 128 || !nonce.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(PayError::Invalid);
        }
        let signature = header(headers, "wechatpay-signature")?;
        let mut message = format!("{timestamp}\n{nonce}\n").into_bytes();
        message.extend_from_slice(body);
        message.push(b'\n');
        self.keys.verify(&message, signature)
    }

    pub(super) async fn create(&self, charge: &Charge) -> Result<String, PayError> {
        if !valid_order(&charge.id) || !(1..=i32::MAX as i64).contains(&charge.cents) {
            return Err(PayError::Invalid);
        }
        let subject: String = charge
            .subject
            .chars()
            .take_while(|c| !c.is_control())
            .scan(0, |size, c| {
                *size += c.len_utf8();
                (*size <= 127).then_some(c)
            })
            .collect();
        if subject.trim().is_empty() {
            return Err(PayError::Invalid);
        }
        // 微信会把不足一分钟的截止时间延长；不允许重试改变原有效期。
        if charge.expires_at.saturating_sub(now()) < 60 {
            return Err(PayError::Invalid);
        }
        let expiry = dtnext_rules::pay::utc_datetime14(charge.expires_at);
        if expiry.len() != 14 || !expiry.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PayError::Invalid);
        }
        let expiry = format!(
            "{}-{}-{}T{}:{}:{}+00:00",
            &expiry[0..4],
            &expiry[4..6],
            &expiry[6..8],
            &expiry[8..10],
            &expiry[10..12],
            &expiry[12..14],
        );
        let body = json!({
            "appid": self.app_id, "mchid": self.mch_id, "description": subject,
            "out_trade_no": charge.id, "notify_url": charge.notify_url, "time_expire": expiry,
            "amount": { "total": charge.cents, "currency": "CNY" },
        });
        let (status, body) = self.request(Method::POST, NATIVE, body.to_string()).await?;
        if status != StatusCode::OK {
            return Err(PayError::Upstream);
        }
        let payload: NativeReply = dtnext_json::from_slice(&body).map_err(|_| PayError::Upstream)?;
        if !(payload.code_url.starts_with("weixin://wxpay/bizpayurl/up?")
            || payload.code_url.starts_with("weixin://wxpay/bizpayurl?"))
            || payload.code_url.len() > 2048
            || !payload.code_url.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(PayError::Upstream);
        }
        Ok(payload.code_url)
    }

    pub(super) async fn query(&self, order_id: &str) -> Result<Option<Paid>, PayError> {
        if !valid_order(order_id) {
            return Err(PayError::Invalid);
        }
        let path = format!(
            "/v3/pay/transactions/out-trade-no/{order_id}?mchid={}",
            self.mch_id
        );
        let (status, body) = self.request(Method::GET, &path, String::new()).await?;
        if status == StatusCode::NOT_FOUND
            && dtnext_json::from_slice::<Failure>(&body)
                .is_ok_and(|reply| reply.code == "ORDER_NOT_EXIST")
        {
            return Ok(None);
        }
        if status != StatusCode::OK {
            return Err(PayError::Upstream);
        }
        let transaction: Transaction =
            dtnext_json::from_slice(&body).map_err(|_| PayError::Upstream)?;
        if transaction.out_trade_no != order_id {
            return Err(PayError::Upstream);
        }
        self.paid(transaction).map_err(|_| PayError::Upstream)
    }

    pub(super) fn notify(&self, headers: &HeaderMap, body: &[u8]) -> Result<Paid, PayError> {
        self.verify(headers, body)?;
        let payload: Notice = dtnext_json::from_slice(body).map_err(|_| PayError::Invalid)?;
        let resource = payload.resource;
        if payload.event_type != "TRANSACTION.SUCCESS"
            || payload.resource_type != "encrypt-resource"
            || resource.original_type != "transaction"
            || resource.algorithm != "AEAD_AES_256_GCM"
        {
            return Err(PayError::Invalid);
        }
        let mut data = STANDARD
            .decode(resource.ciphertext)
            .map_err(|_| PayError::Invalid)?;
        let nonce = Nonce::try_assume_unique_for_key(resource.nonce.as_bytes())
            .map_err(|_| PayError::Invalid)?;
        let plain = self
            .aead
            .open_in_place(
                nonce,
                Aad::from(resource.associated_data.as_bytes()),
                &mut data,
            )
            .map_err(|_| PayError::Invalid)?;
        let transaction = dtnext_json::from_slice(plain).map_err(|_| PayError::Invalid)?;
        self.paid(transaction)?.ok_or(PayError::Invalid)
    }

    fn paid(&self, transaction: Transaction) -> Result<Option<Paid>, PayError> {
        if transaction.appid != self.app_id
            || transaction.mchid != self.mch_id
            || !valid_order(&transaction.out_trade_no)
        {
            return Err(PayError::Invalid);
        }
        match transaction.trade_state.as_str() {
            "SUCCESS" => {}
            "REFUND" | "NOTPAY" | "CLOSED" | "REVOKED" | "USERPAYING" | "PAYERROR" | "ACCEPT" => {
                return Ok(None);
            }
            _ => return Err(PayError::Invalid),
        }
        if transaction.trade_type.as_deref() != Some("NATIVE") {
            return Err(PayError::Invalid);
        }
        let amount = transaction.amount.ok_or(PayError::Invalid)?;
        let id = transaction.transaction_id.ok_or(PayError::Invalid)?;
        if amount.currency != "CNY"
            || !(1..=i32::MAX as i64).contains(&amount.total)
            || !(1..=32).contains(&id.len())
            || !id.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(PayError::Invalid);
        }
        Ok(Some(Paid {
            order_id: transaction.out_trade_no,
            transaction_id: id,
            cents: amount.total,
        }))
    }
}

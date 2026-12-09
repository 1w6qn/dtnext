//! 支付宝直连电脑网站支付（公钥模式、RSA2）。
use std::collections::BTreeMap;
use std::fmt::Write as _;

use dtnext_core::config::AlipayConfig;
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use url::Url;

use super::{Charge, Keys, Paid, PayError, load_keys, now};

const LIVE: &str = "https://openapi.alipay.com/gateway.do";
const SANDBOX: &str = "https://openapi-sandbox.dl.alipaydev.com/gateway.do";
const BODY_LIMIT: usize = 128 * 1024;

pub(super) struct Alipay {
    app_id: String,
    seller_id: String,
    gateway: Url,
    keys: Keys,
    http: reqwest::Client,
}

impl Alipay {
    pub(super) fn new(cfg: &AlipayConfig, http: reqwest::Client) -> Result<Self, PayError> {
        if !digits(&cfg.app_id)
            || !digits(&cfg.seller_id)
            || cfg.app_id.len() > 32
            || cfg.seller_id.len() > 32
        {
            return Err(PayError::Config);
        }
        Ok(Self {
            app_id: cfg.app_id.clone(),
            seller_id: cfg.seller_id.clone(),
            gateway: Url::parse(if cfg.sandbox { SANDBOX } else { LIVE })
                .map_err(|_| PayError::Config)?,
            keys: load_keys(&cfg.private_key_file, &cfg.alipay_public_key_file)?,
            http,
        })
    }

    fn request(
        &self,
        method: &str,
        biz: Value,
        notify: Option<&str>,
    ) -> Result<BTreeMap<String, String>, PayError> {
        let mut params = BTreeMap::from([
            ("app_id".into(), self.app_id.clone()),
            ("biz_content".into(), biz.to_string()),
            ("charset".into(), "UTF-8".into()),
            ("format".into(), "JSON".into()),
            ("method".into(), method.into()),
            ("sign_type".into(), "RSA2".into()),
            ("timestamp".into(), china_datetime(now())),
            ("version".into(), "1.0".into()),
        ]);
        if let Some(notify) = notify {
            params.insert("notify_url".into(), notify.into());
        }
        let sign = self.keys.sign(signing_content(&params, false).as_bytes())?;
        params.insert("sign".into(), sign);
        Ok(params)
    }

    pub(super) fn create(&self, charge: &Charge) -> Result<String, PayError> {
        if !(60..=15 * 86400).contains(&charge.expires_at.saturating_sub(now()))
            || !order_id_ok(&charge.id)
            || charge.subject.trim().is_empty()
            || charge
                .subject
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '=' | '&'))
            || charge.subject.chars().count() > 256
        {
            return Err(PayError::Invalid);
        }
        let total = format_amount(charge.cents).ok_or(PayError::Invalid)?;
        let params = self.request(
            "alipay.trade.page.pay",
            json!({
                "out_trade_no": charge.id,
                "product_code": "FAST_INSTANT_TRADE_PAY",
                "subject": charge.subject,
                "total_amount": total,
                "time_expire": china_datetime(charge.expires_at)
            }),
            Some(&charge.notify_url),
        )?;
        let mut checkout = self.gateway.clone();
        checkout.query_pairs_mut().extend_pairs(params);
        Ok(checkout.into())
    }

    pub(super) async fn query(&self, order_id: &str) -> Result<Option<Paid>, PayError> {
        if !order_id_ok(order_id) {
            return Err(PayError::Invalid);
        }
        let mut params = self.request(
            "alipay.trade.query",
            json!({"out_trade_no": order_id}),
            None,
        )?;
        let biz = params.remove("biz_content").ok_or(PayError::Upstream)?;
        let mut gateway = self.gateway.clone();
        gateway.query_pairs_mut().extend_pairs(params);
        let mut response = self
            .http
            .post(gateway)
            .form(&[("biz_content", biz)])
            .send()
            .await
            .map_err(|_| PayError::Upstream)?
            .error_for_status()
            .map_err(|_| PayError::Upstream)?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| PayError::Upstream)? {
            if chunk.len() > BODY_LIMIT.saturating_sub(body.len()) {
                return Err(PayError::Upstream);
            }
            body.extend_from_slice(&chunk);
        }
        self.query_response(&body, order_id)
    }

    fn query_response(&self, body: &[u8], order_id: &str) -> Result<Option<Paid>, PayError> {
        #[derive(Deserialize)]
        struct Envelope<'a> {
            #[serde(borrow)]
            alipay_trade_query_response: &'a RawValue,
            sign: String,
        }
        #[derive(Deserialize)]
        struct Trade {
            code: String,
            sub_code: Option<String>,
            out_trade_no: Option<String>,
            trade_no: Option<String>,
            trade_status: Option<String>,
            total_amount: Option<String>,
            seller_id: Option<String>,
            app_id: Option<String>,
            trans_currency: Option<String>,
            additional_status: Option<String>,
        }
        // Borrow the exact upstream bytes for signature verification.
        let result: Envelope<'_> = serde_json::from_slice(body).map_err(|_| PayError::Upstream)?;
        // 签名覆盖支付宝返回的原始响应对象，不能对解析后的 JSON 重新序列化。
        let raw = result.alipay_trade_query_response.get();
        self.keys
            .verify(raw.as_bytes(), &result.sign)
            .map_err(|_| PayError::Upstream)?;
        let trade: Trade = dtnext_json::from_str(raw).map_err(|_| PayError::Upstream)?;
        if trade.code != "10000" {
            return if trade.sub_code.as_deref() == Some("ACQ.TRADE_NOT_EXIST") {
                Ok(None)
            } else {
                Err(PayError::Upstream)
            };
        }
        // 直连请求用本应用签名且没有 app_auth_token；查询默认仅返回本应用可访问的交易，
        // 标准响应不返回 seller_id/app_id。如返回，必须与配置相符。
        if trade.out_trade_no.as_deref() != Some(order_id)
            || trade.app_id.as_deref().is_some_and(|v| v != self.app_id)
            || trade
                .seller_id
                .as_deref()
                .is_some_and(|v| v != self.seller_id)
            || trade.trans_currency.as_deref().is_some_and(|v| v != "CNY")
        {
            return Err(PayError::Upstream);
        }
        if trade.additional_status.as_deref() == Some("SELLER_NOT_RECEIVED") {
            return Ok(None);
        }
        match trade.trade_status.as_deref() {
            Some("TRADE_SUCCESS" | "TRADE_FINISHED") => paid(
                order_id,
                trade.trade_no.as_deref().ok_or(PayError::Upstream)?,
                trade.total_amount.as_deref().ok_or(PayError::Upstream)?,
            )
            .map(Some)
            .map_err(|_| PayError::Upstream),
            Some("WAIT_BUYER_PAY" | "TRADE_CLOSED") => Ok(None),
            _ => Err(PayError::Upstream),
        }
    }

    pub(super) fn notify(&self, body: &[u8]) -> Result<Paid, PayError> {
        let params = parse_form(body)?;
        let get = |k| params.get(k).map(String::as_str).ok_or(PayError::Invalid);
        if get("sign_type")? != "RSA2" {
            return Err(PayError::Invalid);
        }
        self.keys
            .verify(signing_content(&params, true).as_bytes(), get("sign")?)?;
        if get("app_id")? != self.app_id
            || get("seller_id")? != self.seller_id
            || !matches!(get("trade_status")?, "TRADE_SUCCESS" | "TRADE_FINISHED")
            || params
                .get("charset")
                .is_some_and(|v| !v.eq_ignore_ascii_case("utf-8"))
            || params.get("trans_currency").is_some_and(|v| v != "CNY")
            || params
                .get("additional_status")
                .is_some_and(|v| v == "SELLER_NOT_RECEIVED")
        {
            return Err(PayError::Invalid);
        }
        paid(get("out_trade_no")?, get("trade_no")?, get("total_amount")?)
    }
}

fn digits(v: &str) -> bool {
    !v.is_empty() && v.bytes().all(|v| v.is_ascii_digit())
}

fn order_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn format_amount(cents: i64) -> Option<String> {
    (1..=10_000_000_000)
        .contains(&cents)
        .then(|| format!("{}.{:02}", cents / 100, cents % 100))
}

fn paid(id: &str, transaction: &str, amount: &str) -> Result<Paid, PayError> {
    if !order_id_ok(id) || transaction.len() > 64 || !digits(transaction) || amount.len() > 16 {
        return Err(PayError::Invalid);
    }
    let (units, frac) = amount.split_once('.').unwrap_or((amount, ""));
    if !digits(units) || (amount.contains('.') && (!digits(frac) || frac.len() > 2)) {
        return Err(PayError::Invalid);
    }
    let units: i64 = units.parse().map_err(|_| PayError::Invalid)?;
    let frac_value: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().map_err(|_| PayError::Invalid)?
    };
    let cents = units
        .checked_mul(100)
        .and_then(|n| {
            n.checked_add(if frac.len() == 1 {
                frac_value * 10
            } else {
                frac_value
            })
        })
        .filter(|n| (1..=10_000_000_000).contains(n))
        .ok_or(PayError::Invalid)?;
    Ok(Paid {
        order_id: id.to_string(),
        transaction_id: transaction.to_string(),
        cents,
    })
}

fn signing_content(params: &BTreeMap<String, String>, notification: bool) -> String {
    let mut out = String::new();
    for (key, value) in params {
        if value.is_empty() || key == "sign" || (notification && key == "sign_type") {
            continue;
        }
        if !out.is_empty() {
            out.push('&');
        }
        let _ = write!(out, "{key}={value}");
    }
    out
}

fn parse_form(body: &[u8]) -> Result<BTreeMap<String, String>, PayError> {
    if body.is_empty() || body.len() > BODY_LIMIT {
        return Err(PayError::Invalid);
    }
    let mut result = BTreeMap::new();
    for item in body.split(|&c| c == b'&') {
        let i = item
            .iter()
            .position(|&c| c == b'=')
            .ok_or(PayError::Invalid)?;
        let key = decode_form(&item[..i])?;
        let value = decode_form(&item[i + 1..])?;
        if key.is_empty()
            || key.len() > 128
            || result.len() >= 128
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || result.insert(key, value).is_some()
        {
            return Err(PayError::Invalid);
        }
    }
    Ok(result)
}

fn decode_form(data: &[u8]) -> Result<String, PayError> {
    let nibble = |c: u8| {
        (c as char)
            .to_digit(16)
            .map(|n| n as u8)
            .ok_or(PayError::Invalid)
    };
    let mut out = Vec::with_capacity(data.len());
    let mut bytes = data.iter().copied();
    while let Some(c) = bytes.next() {
        let v = match c {
            b'+' => b' ',
            b'%' => {
                let top = nibble(bytes.next().ok_or(PayError::Invalid)?)?;
                let low = nibble(bytes.next().ok_or(PayError::Invalid)?)?;
                (top << 4) | low
            }
            _ => c,
        };
        out.push(v);
    }
    let decoded = String::from_utf8(out).map_err(|_| PayError::Invalid)?;
    // 签名原文没有转义分隔符；拒绝可能伪装成另一字段的值。
    if decoded.chars().any(char::is_control)
        || decoded.split('&').skip(1).any(|suffix| {
            suffix.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        })
    {
        return Err(PayError::Invalid);
    }
    Ok(decoded)
}

/// 支付宝 v2 网关以东八区民用时间接收 timestamp。
fn china_datetime(epoch: i64) -> String {
    let seconds = epoch.saturating_add(8 * 3600);
    let t = seconds.rem_euclid(86400);
    let days = seconds.div_euclid(86400) + 719468;
    let era = days.div_euclid(146097);
    let day_of_era = days.rem_euclid(146097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        t / 3600,
        t % 3600 / 60,
        t % 60
    )
}

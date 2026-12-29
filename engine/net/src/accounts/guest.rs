use super::*;

const GUEST_TOKEN: &str = "guest:";

#[derive(Deserialize)]
struct Captcha {
    result: i64,
    data: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct CaptchaVerdict {
    verified: bool,
}

impl Accounts {
    async fn register_challenge(&self, nonce: &str, device: Option<Key>) -> Result<Value> {
        let gateway = self.gateway.as_ref().context("guest gateway disabled")?;
        let mut payload = json!({"purpose":"guest","random":nonce});
        if let Some(device) = device {
            payload["device"] = hex(&device).into();
        }
        let raw = gateway.post("captcha/register", &payload).await?;
        let captcha: Captcha = dtnext_json::from_slice(&raw)?;
        ensure!(captcha.result == 0 && !captcha.data.is_empty(), "invalid guest challenge");
        Ok(Value::Object(captcha.data))
    }

    pub(crate) async fn guest_captcha(&self, req: request::UserGuestCaptchaRequest) -> Result<Value> {
        let _permit = self.permit(Sdk::UserGuestLogin)?;
        let nonce = req.random.filter(|s| !s.is_empty()).context("missing guest nonce")?;
        {
            let mut inner = self.inner.lock().map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            ensure!(inner.allow([0; 32], 4, now(), 60, 120), "guest challenge limit");
        }
        let data = self.register_challenge(&nonce, None).await?;
        Ok(json!({"result":0,"data":data}))
    }

    pub(crate) async fn guest_login(self: Arc<Self>, req: request::UserGuestLoginRequest) -> Result<Value> {
        let permit = self.permit(Sdk::UserGuestLogin)?;
        let id = req.device_id.filter(|s| !s.is_empty()).context("missing guest device")?;
        let device = self.keyed("guest/device/v1", &id);
        let at = now();
        {
            let mut inner = self.inner.lock().map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            ensure!(inner.allow(device, 5, at, 300, 12) && inner.allow([0; 32], 5, at, 60, 120),
                "guest login limit");
        }
        let Some(captcha) = req.captcha.filter(|s| !s.is_empty()) else {
            let data = self.register_challenge(&hex(&random::<16>()), Some(device)).await?;
            return Ok(json!({
                "result":1,"captchaTips":"请完成人机验证后登录","captcha":data,
            }));
        };
        let gateway = self.gateway.as_ref().context("guest gateway disabled")?;
        let raw = gateway.post("captcha/verify", &json!({
            "purpose":"guest","device":hex(&device),"captcha":captcha,
        })).await?;
        let verdict: CaptchaVerdict = dtnext_json::from_slice(&raw)?;
        if !verdict.verified {
            return Ok(json!({"result":4,"message":"人机验证未通过"}));
        }
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut inner = self.inner.lock().map_err(|_| anyhow::anyhow!("account service unavailable"))?;
            let at = now();
            Self::session_available(&mut inner, at)?;
            let account = match self.db.by_device(device)? {
                Some(account) => account,
                None => self.create_account(Login::Guest { device })?,
            };
            let mut reply = self.issue(&mut inner, &account, at, false);
            reply["issueAt"] = at.into();
            reply["expiresIn"] = (at + SESSION_TTL).into();
            reply["message"] = "".into();
            reply["captchaTips"] = "".into();
            Ok(reply)
        }).await?
    }
}

#[derive(Default)]
pub(crate) struct LocalGuests(Mutex<HashMap<Key, (String, u64)>>);

impl LocalGuests {
    pub(crate) fn issue(&self, state: &crate::ServerState, req: request::UserGuestLoginRequest) -> Result<Value> {
        if req.captcha.is_some_and(|proof| !proof.is_empty()) {
            return Ok(json!({"result":4,"message":"本地开发模式未配置人机验证"}));
        }
        let uid = match state.auth_mode {
            crate::AuthMode::Single => state.uid.clone(),
            crate::AuthMode::Dev => {
                let id = req.device_id.filter(|s| !s.is_empty()).context("missing guest device")?;
                let key = hmac::Key::new(hmac::HMAC_SHA256, state.secret.as_bytes());
                let tag = hmac::sign(&key, format!("guest/device/v1\0{id}").as_bytes());
                let n = u64::from_be_bytes(tag.as_ref()[..8].try_into()?);
                (1_000_000_000_000_000 + n % 8_000_000_000_000_000).to_string()
            }
            crate::AuthMode::Managed => anyhow::bail!("local guests disabled"),
        };
        let at = now();
        let token = hex(&random::<32>());
        let mut sessions = self.0.lock().map_err(|_| anyhow::anyhow!("guest sessions unavailable"))?;
        sessions.retain(|_, (_, expires)| *expires > at);
        ensure!(sessions.len() < MAX_TRANSIENT, "too many guest sessions");
        sessions.insert(token_key(&token).expect("generated token"), (uid.clone(), at + SESSION_TTL));
        Ok(json!({
            "result":0,"message":"仅本地开发会话","uid":uid,"role":1,
            "token":format!("{GUEST_TOKEN}{token}"),"issueAt":at,"expiresIn":at+SESSION_TTL,
            "isLatestUserAgreement":false,"captchaTips":"","localOnly":true,
        }))
    }

    pub(crate) fn uid(&self, token: &str) -> Option<String> {
        let key = token_key(token.strip_prefix(GUEST_TOKEN)?)?;
        let sessions = self.0.lock().ok()?;
        let (uid, expires) = sessions.get(&key)?;
        (*expires > now()).then(|| uid.clone())
    }
}

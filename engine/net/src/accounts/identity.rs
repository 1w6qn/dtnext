use super::*;

impl Accounts {
    pub(crate) async fn send_sms(self: Arc<Self>, req: request::UserSendSmsCodeRequest) -> Result<Value> {
        let _permit = self.permit(Sdk::UserSendSmsCode)?;
        let number = required(req.account, 11)?;
        let purpose = req.sms_type.context("missing SMS purpose")?;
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
            let exists = self.db.by_phone(phone)?.is_some();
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

    pub(crate) async fn verify_identity(
        self: Arc<Self>,
        req: request::UserAuthenticateIdentityRequest,
    ) -> Result<Value> {
        let permit = self.permit(Sdk::UserAuthenticateIdentity)?;
        let name = required(req.name, 96)?;
        let id = required(req.id_card_num, 18)?.to_ascii_uppercase();
        let key = session_key(req.token)?;
        let at = now();
        ensure!(
            !name.trim().is_empty() && !name.chars().any(char::is_control),
            "invalid identity name"
        );
        let adult_on = id_adult_on(&id, at).context("invalid identity document")?;
        let minor = adult_on > china_day(at);
        let identity = self.keyed("identity/v1", &id);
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

        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            self.commit_identity(key, identity, adult_on)
        })
        .await?
    }

    fn commit_identity(&self, key: Key, identity: Key, adult_on: i64) -> Result<Value> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let at = now();
        let mut account = self.session_account(&inner, &key, at)?;
        let minor = adult_on > china_day(at);
        ensure!(account.adult_on.is_none(), "identity has already been bound");
        account.adult_on = Some(adult_on);
        self.db.bind_identity(&account, identity)?;
        self.refresh_sessions(&mut inner, &account, None);
        Ok(json!({"result":0,"message":"OK","isMinor":minor,"localOnly":true}))
    }
}

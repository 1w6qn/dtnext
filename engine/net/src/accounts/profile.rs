use super::*;

impl Accounts {
    fn authenticated_account(&self, token: Option<String>, at: u64) -> Result<(MutexGuard<'_, Inner>, Account, Key)> {
        let key = session_key(token)?;
        let inner = self.inner.lock().map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let account = self.session_account(&inner, &key, at)?;
        Ok((inner, account, key))
    }

    pub(crate) fn auth(&self, req: request::UserAuthRequest) -> Result<Value> {
        let at = now();
        let (_inner, account, _) = self.authenticated_account(req.token, at)?;
        Ok(self.fields(&account, at))
    }

    pub(crate) fn check_id_card(&self, req: request::UserCheckIdCardRequest) -> Result<Value> {
        let at = now();
        let (_inner, _, _) = self.authenticated_account(req.token, at)?;
        let id = required(req.id_card_num, 18)?;
        let adult_on = id_adult_on(&id, at).context("invalid identity document")?;
        let minor = adult_on > china_day(at);
        Ok(json!({"result":0,"message":"OK","isMinor":minor,"localOnly":true}))
    }

    pub(crate) fn update_agreement(&self, req: request::UserUpdateAgreementRequest) -> Result<Value> {
        let (mut inner, mut account, _) = self.authenticated_account(req.token, now())?;
        if account.agreement != self.agreement {
            account.agreement = self.agreement;
            self.db.save(&account)?;
            self.refresh_sessions(&mut inner, &account, None);
        }
        Ok(json!({"result":0,"localOnly":true}))
    }

    pub(crate) fn change_phone_check(&self, req: request::UserChangePhoneCheckRequest) -> Result<Value> {
        let (_inner, account, _) = self.authenticated_account(req.token, now())?;
        account.phone_login()?;
        Ok(json!({"result":0,"errMsg":""}))
    }

    pub(crate) fn change_password(&self, req: request::UserChangePasswordRequest) -> Result<Value> {
        let at = now();
        let (mut inner, account, key) = self.authenticated_account(req.token, at)?;
        let new = Zeroizing::new(required(req.new_password, 16)?);
        ensure!(pw_format(&new), "invalid password");
        let code = sms(req.phone_code)?;
        let login = account.phone_login()?;
        let proof = self.code_digest(login.phone, 102, &code);
        let code_key = (login.phone, 102);
        ensure!(inner.challenge(code_key, &proof, at), "invalid SMS proof");
        inner.codes.remove(&code_key);
        let old_salt = login.salt;
        let old_phone = login.phone;
        let salt = random();
        drop(inner);
        let password = unlock_password(&salt, &new);
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let mut account = self.session_account(&inner, &key, now())?;
        let login = account.phone_login_mut()?;
        ensure!(
            login.salt == old_salt && login.phone == old_phone,
            "credentials changed"
        );
        login.salt = salt;
        login.password = password;
        self.db.save(&account)?;
        inner.codes.retain(|(phone, _), _| *phone != old_phone);
        self.refresh_sessions(&mut inner, &account, Some(&key));
        Ok(json!({"result":0,"errMsg":""}))
    }

    pub(crate) fn change_phone(&self, req: request::UserChangePhoneRequest) -> Result<Value> {
        let at = now();
        let (mut inner, mut account, key) = self.authenticated_account(req.token, at)?;
        let new = required(req.new_phone, 11)?;
        ensure!(phone_format(&new), "invalid new phone");
        let phone = self.phone(&new);
        let old = account.phone_login()?.phone;
        ensure!(
            old != phone && self.db.by_phone(phone)?.is_none(),
            "phone already bound"
        );
        let old_code = sms(req.phone_code)?;
        let new_code = sms(req.new_phone_code)?;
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
        account.phone_login_mut()?.phone = phone;
        self.db.change_phone(&account, old)?;
        inner
            .codes
            .retain(|(number, _), _| *number != old && *number != phone);
        self.refresh_sessions(&mut inner, &account, Some(&key));
        Ok(json!({"result":0,"errMsg":""}))
    }
}

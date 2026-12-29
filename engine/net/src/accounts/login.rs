use super::*;

impl Accounts {
    pub(super) fn insert_account(&self, phone: Key, salt: [u8; 16], password: Key) -> Result<Account> {
        ensure!(self.db.by_phone(phone)?.is_none(), "phone already bound");
        self.create_account(Login::Phone(PhoneLogin { phone, salt, password }))
    }

    pub(super) fn create_account(&self, login: Login) -> Result<Account> {
        let uid = (0..8)
            .find_map(|_| {
                let id = OsRng
                    .gen_range(100_000_000_000u64..1_000_000_000_000)
                    .to_string();
                match self.db.by_uid(&id) {
                    Ok(None) => Some(Ok(id)),
                    Ok(Some(_)) => None,
                    Err(err) => Some(Err(err)),
                }
            })
            .context("could not allocate account UID")??;
        let account = Account {
            uid,
            login,
            adult_on: None,
            agreement: 0,
        };
        self.db.insert(&account)?;
        Ok(account)
    }

    pub(crate) fn password_login(&self, req: request::UserLoginRequest) -> Result<Value> {
        let at = now();
        let number = required(req.account, 11)?;
        let password = Zeroizing::new(required(req.password, 16)?);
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
            self.db.by_phone(phone)?
        };
        let salt = account.as_ref().map(Account::phone_login).transpose()?.map_or([0; 16], |a| a.salt);
        let attempt = unlock_password(&salt, &password);
        let account = account.context("invalid login")?;
        ensure!(
            bool::from(attempt.ct_eq(&account.phone_login()?.password)),
            "invalid login"
        );
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let current = self.db.by_phone(phone)?.context("invalid login")?;
        ensure!(
            current.uid == account.uid && current.phone_login()?.salt == salt,
            "credentials changed"
        );
        Self::session_available(&mut inner, at)?;
        Ok(self.issue(&mut inner, &current, at, false))
    }

    fn sms_proof(
        &self,
        number: Option<String>,
        code: Option<String>,
        purpose: i64,
        at: u64,
    ) -> Result<(MutexGuard<'_, Inner>, Key)> {
        let number = required(number, 11)?;
        ensure!(phone_format(&number), "invalid phone");
        let phone = self.phone(&number);
        let code = sms(code)?;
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
        Ok((inner, phone))
    }

    pub(crate) fn login_by_sms(&self, req: request::UserLoginBySmsRequest) -> Result<Value> {
        let at = now();
        let (mut inner, phone) = self.sms_proof(req.account, req.sms_code, 1, at)?;
        let account = self.db.by_phone(phone)?.context("invalid login")?;
        inner.codes.remove(&(phone, 1));
        Ok(self.issue(&mut inner, &account, at, true))
    }

    pub(crate) fn register(&self, req: request::UserRegisterRequest) -> Result<Value> {
        let (mut inner, phone) = self.sms_proof(req.account, req.sms_code, 0, now())?;
        let password = Zeroizing::new(required(req.password, 16)?);
        ensure!(pw_format(&password), "invalid password");
        let salt = random();
        // Derive outside the account lock. The proof has a single owner from here on.
        inner.codes.remove(&(phone, 0));
        drop(inner);
        let password = unlock_password(&salt, &password);
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("account service unavailable"))?;
        let at = now();
        Self::session_available(&mut inner, at)?;
        let account = self.insert_account(phone, salt, password)?;
        Ok(self.issue(&mut inner, &account, at, true))
    }
}

use super::*;

impl Accounts {
    pub(super) fn game_on(&self, account: &Account) -> Option<i64> {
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
        crate::state::valid_dev_uid(uid) && self.db.by_uid(uid).ok().flatten().is_some()
    }

    pub(super) fn session_account(&self, inner: &Inner, key: &Key, at: u64) -> Result<Account> {
        let session = inner
            .sessions
            .get(key)
            .filter(|s| s.game.unexpired_at(at))
            .ok_or_else(|| anyhow::anyhow!("invalid local session"))?;
        self.db.by_uid(&session.uid)?.context("local account missing")
    }

    pub(super) fn fields(&self, account: &Account, at: u64) -> Value {
        json!({
            "uid": account.uid, "isAuthenticate": account.adult_on.is_some(),
            "isGuest": matches!(account.login, Login::Guest { .. }),
            "isMinor": account.adult_on.is_some_and(|day| day > china_day(at)),
            "needAuthenticate": self.require_identity && account.adult_on.is_none(),
            "isLatestUserAgreement": account.agreement == self.agreement,
            "localOnly": true
        })
    }

    pub(super) fn session_available(inner: &mut Inner, at: u64) -> Result<()> {
        inner.sessions.retain(|_, s| s.game.unexpired_at(at));
        ensure!(
            inner.sessions.len() < MAX_TRANSIENT,
            "too many active sessions"
        );
        Ok(())
    }

    pub(super) fn issue(&self, inner: &mut Inner, account: &Account, at: u64, timestamp: bool) -> Value {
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
        let mut fields = self.fields(account, at);
        fields["result"] = 0.into();
        fields["role"] = 1.into();
        fields["token"] = token.into();
        if timestamp {
            fields["issuedAt"] = at.into();
            fields["expiresIn"] = (at + SESSION_TTL).into();
        }
        fields
    }

    pub(super) fn refresh_sessions(&self, inner: &mut Inner, account: &Account, keep: Option<&Key>) {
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

    pub(super) fn permit(&self, handler: Sdk) -> Result<tokio::sync::OwnedSemaphorePermit> {
        if self.gateway.is_none() {
            ensure!(
                matches!(handler, Sdk::UserLogin | Sdk::UserAuth | Sdk::UserUpdateAgreement),
                "unavailable in provisioned-only account mode"
            );
        }
        Arc::clone(&self.work).try_acquire_owned().context("account service busy")
    }
}

use super::*;

impl Gateway {
    pub(super) fn open(cfg: &UserAccountsConfig) -> Result<Self> {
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

    pub(super) async fn post(&self, path: &str, value: &Value) -> Result<Vec<u8>> {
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
    pub(super) fn allow(&mut self, key: Key, kind: u8, at: u64, window: u64, max: u8) -> bool {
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

    pub(super) fn challenge(&mut self, key: (Key, i64), candidate: &Key, at: u64) -> bool {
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

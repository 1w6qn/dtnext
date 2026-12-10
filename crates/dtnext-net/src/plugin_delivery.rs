//! Read-only delivery of signed notices and separately managed Lua repository artifacts.
use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_config::PluginDeliveryConfig;
use dtnext_plugins::{catalog as plugin_catalog, repository as repo};
use http::{header, Method, Request, Response, StatusCode};
use std::{fs::File, path::PathBuf};

pub struct PluginDelivery {
    catalog: Option<PathBuf>,
    repository: Option<PathBuf>,
    public_key: [u8; 32],
}

impl PluginDelivery {
    pub fn load(cfg: &PluginDeliveryConfig) -> Result<Self> {
        let public_key = plugin_catalog::raw_public_key(cfg.public_key.as_ref())
            .map_err(anyhow::Error::msg)
            .context("load plugin distribution public key")?;
        let this = Self {
            catalog: (!cfg.catalog.is_empty()).then(|| PathBuf::from(&cfg.catalog)),
            repository: cfg.repository.as_ref().map(PathBuf::from),
            public_key,
        };
        if this.catalog.is_some() {
            if let Err(err) = this.read_catalog() {
                tracing::warn!(error=%err, "plugin catalog unavailable; gameplay startup is unaffected");
            }
        }
        Ok(this)
    }

    fn read_catalog(&self) -> Result<Vec<u8>> {
        let path = self
            .catalog
            .as_ref()
            .context("notice catalog not configured")?;
        let file =
            File::open(path).with_context(|| format!("read signed catalog {}", path.display()))?;
        let bytes = plugin_catalog::read_limited(file, plugin_catalog::ENVELOPE_LIMIT)
            .map_err(anyhow::Error::msg)?;
        let now = plugin_catalog::now().map_err(anyhow::Error::msg)?;
        plugin_catalog::verify(&bytes, &self.public_key, now).map_err(anyhow::Error::msg)?;
        Ok(bytes)
    }

    fn read_repository(&self, hash: Option<&str>) -> Result<Option<Vec<u8>>> {
        let root = self
            .repository
            .as_ref()
            .context("plugin repository not configured")?;
        let index = plugin_catalog::read_limited(
            File::open(root.join("index.json"))?,
            plugin_catalog::ENVELOPE_LIMIT,
        )
        .map_err(anyhow::Error::msg)?;
        let verified = repo::verify(
            &index,
            &self.public_key,
            plugin_catalog::now().map_err(anyhow::Error::msg)?,
        )
        .map_err(anyhow::Error::msg)?;
        let Some(hash) = hash else {
            return Ok(Some(index));
        };
        let Some(release) = verified.index.releases.iter().find(|r| r.sha256 == hash) else {
            return Ok(None);
        };
        let bytes = plugin_catalog::read_limited(
            File::open(root.join("objects").join(format!("{hash}.json")))?,
            release.bytes,
        )
        .map_err(anyhow::Error::msg)?;
        release.verify_bytes(&bytes).map_err(anyhow::Error::msg)?;
        Ok(Some(bytes))
    }

    pub(crate) async fn route<B>(
        this: std::sync::Arc<Self>,
        req: &Request<B>,
    ) -> Option<Response<crate::assets::AssetBody>> {
        let path = req.uri().path();
        let notices = this.catalog.is_some() && path == plugin_catalog::ENDPOINT;
        let index = this.repository.is_some() && path == repo::INDEX;
        let object = this
            .repository
            .as_ref()
            .and_then(|_| path.strip_prefix(repo::OBJECTS));
        if !notices && !index && object.is_none() {
            return None;
        }
        let object = object.map(str::to_owned);
        let head = req.method() == Method::HEAD;
        let mut response = Response::builder().header(header::CACHE_CONTROL, "no-store");
        if !head && req.method() != Method::GET {
            return Some(
                response
                    .status(StatusCode::METHOD_NOT_ALLOWED)
                    .header(header::ALLOW, "GET, HEAD")
                    .body(crate::assets::full(Bytes::new()))
                    .expect("static plugin headers"),
            );
        }
        let bytes = match tokio::task::spawn_blocking(move || {
            if notices {
                return this.read_catalog().map(Some);
            }
            if object
                .as_deref()
                .is_some_and(|hash| !repo::valid_hash(hash))
            {
                return Ok(None);
            }
            this.read_repository(object.as_deref())
        })
        .await
        {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) => {
                response = response.status(StatusCode::NOT_FOUND);
                Vec::new()
            }
            err => {
                tracing::warn!(error=?err, "plugin delivery failed validation or is temporarily unavailable");
                response = response.status(StatusCode::SERVICE_UNAVAILABLE);
                Vec::new()
            }
        };
        Some(
            response
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::CONTENT_LENGTH, bytes.len())
                .body(crate::assets::full(if head {
                    Bytes::new()
                } else {
                    Bytes::from(bytes)
                }))
                .expect("static plugin headers"),
        )
    }
}

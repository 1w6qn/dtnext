//! Opt-in delivery of signed declarative notices; does not accept uploads or code.
use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_core::{config::PluginDeliveryConfig, plugin_catalog};
use http::{header, Method, Request, Response, StatusCode};
use std::{fs::File, path::PathBuf};

pub struct PluginDelivery {
    catalog: PathBuf,
    public_key: [u8; 32],
}

impl PluginDelivery {
    pub fn load(cfg: &PluginDeliveryConfig) -> Result<Self> {
        let public_key = plugin_catalog::raw_public_key(cfg.public_key.as_ref())
            .map_err(anyhow::Error::msg)
            .context("load plugin distribution public key")?;
        let this = Self {
            catalog: PathBuf::from(&cfg.catalog),
            public_key,
        };
        if let Err(err) = this.read() {
            tracing::warn!(error=%err, "plugin catalog unavailable; gameplay startup is unaffected");
        }
        Ok(this)
    }

    fn read(&self) -> Result<Vec<u8>> {
        let file = File::open(&self.catalog)
            .with_context(|| format!("read signed catalog {}", self.catalog.display()))?;
        let bytes = plugin_catalog::read_limited(file, plugin_catalog::ENVELOPE_LIMIT)
            .map_err(anyhow::Error::msg)?;
        let now = plugin_catalog::now().map_err(anyhow::Error::msg)?;
        plugin_catalog::verify(&bytes, &self.public_key, now).map_err(anyhow::Error::msg)?;
        Ok(bytes)
    }

    pub(crate) async fn route<B>(
        this: std::sync::Arc<Self>,
        req: &Request<B>,
    ) -> Option<Response<crate::assets::AssetBody>> {
        if req.uri().path() != plugin_catalog::ENDPOINT {
            return None;
        }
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
        let bytes = match tokio::task::spawn_blocking(move || this.read()).await {
            Ok(Ok(bytes)) => bytes,
            err => {
                tracing::warn!(error=?err, "plugin catalog failed validation or is temporarily unavailable");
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

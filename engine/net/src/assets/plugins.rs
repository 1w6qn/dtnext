use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_config::PluginDeliveryConfig;
use dtnext_plugins::{catalog as plugin_catalog, repository as repo};
use http::{header, Method, Request, Response, StatusCode};
use std::{fs::File, path::Path, sync::Arc};

enum Resource {
    Catalog(Arc<Path>),
    Index(Arc<Path>),
    Object { root: Arc<Path>, hash: String },
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("read plugin file {}", path.display()))?;
    plugin_catalog::read_limited(file, limit).map_err(anyhow::Error::msg)
}

impl Resource {
    fn load(self, key: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        let (root, hash) = match self {
            Self::Catalog(path) => {
                let bytes = read(&path, plugin_catalog::ENVELOPE_LIMIT)?;
                let now = plugin_catalog::now().map_err(anyhow::Error::msg)?;
                plugin_catalog::verify(&bytes, key, now).map_err(anyhow::Error::msg)?;
                return Ok(Some(bytes));
            }
            Self::Index(root) => (root, None),
            Self::Object { root, hash } => {
                if !repo::valid_hash(&hash) {
                    return Ok(None);
                }
                (root, Some(hash))
            }
        };
        let bytes = read(&root.join("index.json"), plugin_catalog::ENVELOPE_LIMIT)?;
        let now = plugin_catalog::now().map_err(anyhow::Error::msg)?;
        let verified = repo::verify(&bytes, key, now).map_err(anyhow::Error::msg)?;
        let Some(hash) = hash else {
            return Ok(Some(bytes));
        };
        let Some(release) = verified.index.releases.iter().find(|r| r.sha256 == hash) else {
            return Ok(None);
        };
        let path = root.join("objects").join(format!("{hash}.json"));
        let bytes = read(&path, release.bytes)?;
        release.verify_bytes(&bytes).map_err(anyhow::Error::msg)?;
        Ok(Some(bytes))
    }
}

pub struct PluginDelivery {
    catalog: Option<Arc<Path>>,
    repository: Option<Arc<Path>>,
    public_key: [u8; 32],
}

impl PluginDelivery {
    pub fn load(cfg: &PluginDeliveryConfig) -> Result<Self> {
        let public_key = plugin_catalog::raw_public_key(cfg.public_key.as_ref())
            .map_err(anyhow::Error::msg)
            .context("load plugin distribution public key")?;
        let this = Self {
            catalog: (!cfg.catalog.is_empty()).then(|| Arc::from(Path::new(&cfg.catalog))),
            repository: cfg.repository.as_ref().map(|p| Arc::from(Path::new(p))),
            public_key,
        };
        if let Some(path) = &this.catalog {
            if let Err(err) = Resource::Catalog(path.clone()).load(&this.public_key) {
                tracing::warn!(error=%err, "plugin catalog unavailable; gameplay startup is unaffected");
            }
        }
        Ok(this)
    }

    fn resolve(&self, path: &str) -> Option<Resource> {
        match path {
            plugin_catalog::ENDPOINT => Some(Resource::Catalog(self.catalog.clone()?)),
            repo::INDEX => Some(Resource::Index(self.repository.clone()?)),
            _ => {
                let hash = path.strip_prefix(repo::OBJECTS)?;
                Some(Resource::Object {
                    root: self.repository.clone()?,
                    hash: hash.to_owned(),
                })
            }
        }
    }

    pub(crate) async fn route<B>(
        self: Arc<Self>,
        req: &Request<B>,
    ) -> Option<Response<crate::assets::AssetBody>> {
        let resource = self.resolve(req.uri().path())?;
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
        let bytes = match tokio::task::spawn_blocking(move || resource.load(&self.public_key)).await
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

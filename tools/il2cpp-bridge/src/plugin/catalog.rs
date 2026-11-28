use anyhow::{bail, ensure, Context, Result};
use dtnext_core::plugin_catalog as catalog;
use std::io::Write;
use std::path::Path;

pub fn keygen(secret: &Path, public: &Path) -> Result<()> {
    ensure!(secret != public, "key paths must be distinct");
    // Never overwrite a previously generated key. On Unix, give the seed owner-only access.
    let (private, pin) = catalog::generate_key().map_err(anyhow::Error::msg)?;
    let mut private_options = std::fs::OpenOptions::new();
    private_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        private_options.mode(0o600);
    }
    ensure!(!public.exists(), "public key file already exists");
    private_options.open(secret)?.write_all(&private)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(public)?
        .write_all(&pin)?;
    Ok(())
}

pub fn sign(input: &Path, secret: &Path, output: &Path) -> Result<()> {
    let payload = catalog::read_limited(std::fs::File::open(input)?, 32 * 1024)
        .map_err(anyhow::Error::msg)?;
    let key =
        catalog::read_limited(std::fs::File::open(secret)?, 256).map_err(anyhow::Error::msg)?;
    let sealed = catalog::sign(&payload, &key, catalog::now().map_err(anyhow::Error::msg)?)
        .map_err(anyhow::Error::msg)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?
        .write_all(&sealed)?;
    Ok(())
}

pub fn fetch(server: &str, public: &Path) -> Result<(String, [u8; 32])> {
    let pin = catalog::raw_public_key(public).map_err(anyhow::Error::msg)?;
    let mut base = reqwest::Url::parse(server).context("invalid plugin server address")?;
    let loopback = base
        .host_str()
        .and_then(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .is_some_and(|ip| ip.is_loopback());
    ensure!(base.has_host(), "plugin server has no host");
    ensure!(
        base.scheme() == "https" || (base.scheme() == "http" && loopback),
        "plugin sync requires HTTPS or numeric loopback HTTP"
    );
    ensure!(
        base.path() == "/"
            && base.query().is_none()
            && base.fragment().is_none()
            && base.username().is_empty()
            && base.password().is_none(),
        "expected bare plugin server origin"
    );
    base.set_path(catalog::ENDPOINT);
    let result = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(std::time::Duration::from_secs(12))
        .build()?
        .get(base)
        .send()?;
    ensure!(
        result.status() == reqwest::StatusCode::OK,
        "plugin server returned {}",
        result.status()
    );
    let body =
        catalog::read_limited(result, catalog::ENVELOPE_LIMIT).map_err(anyhow::Error::msg)?;
    catalog::verify(&body, &pin, catalog::now().map_err(anyhow::Error::msg)?)
        .map_err(anyhow::Error::msg)?;
    Ok((String::from_utf8(body)?, pin))
}

pub fn catalog_call(body: &[u8], pin: [u8; 32]) -> Result<String> {
    let verified = catalog::verify(body, &pin, catalog::now().map_err(anyhow::Error::msg)?)
        .map_err(anyhow::Error::msg)?;
    let mut rows = String::from("{");
    for plugin in &verified.catalog.plugins {
        let catalog::Plugin::Notice { id, title, lines } = plugin;
        rows.push_str(&format!(
            "{{id={},title={},lines={{{}}}}},",
            quote(id),
            quote(title),
            lines.iter().map(|s| quote(s)).collect::<Vec<_>>().join(",")
        ));
    }
    rows.push('}');
    Ok(format!("local m=assert(DTNEXT_MANAGER); local ok,err=m:InstallServerCatalog({},{},{},{},{}); assert(ok,err); return 'catalog installed'",
        quote(&verified.publisher), verified.catalog.generation, verified.catalog.expires_at, quote(&verified.digest), rows))
}

pub fn local_call(id: &str, source: Option<&str>, remove: bool) -> Result<String> {
    ensure!(catalog::valid_id(id), "invalid plugin id");
    if remove || source.is_some() {
        ensure!(
            id.starts_with("local-"),
            "local source plugins must use the local- prefix"
        );
    }
    let id = quote(id);
    let call = match (source, remove) {
        (None, true) => format!("m:UnloadLocal({id})"),
        (None, false) => format!("m:ReloadBuiltin({id})"),
        (Some(source), false) => {
            ensure!(
                source.len() <= 64 * 1024,
                "local plugin file exceeds 64 KiB"
            );
            format!("m:ReloadLocal({id},{})", quote(source))
        }
        (Some(_), true) => bail!("unload never takes source"),
    };
    Ok(format!("local m=assert(DTNEXT_MANAGER); local ok,err={call}; assert(ok,err); return 'plugin action completed'"))
}

/// Each byte has a fixed width decimal Lua escape. Even a crafted quote,
/// backslash or UTF-8 sequence cannot escape the literal. No remote eval.
fn quote(input: &str) -> String {
    use std::fmt::Write;
    let mut out = String::from("\"");
    for byte in input.bytes() {
        let _ = write!(&mut out, "\\{byte:03}");
    }
    out.push('"');
    out
}

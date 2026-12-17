//! Resume downloads in the locked cache only. Never append a response for a
//! different object or rename an unverified partial over a known-good bundle.
use super::{
    fs, resources, validate_bundle_bytes, write_atomic, Client, Duration, File, OpenOptions, Path,
    Read, Value,
};
use anyhow::{bail, ensure, Context, Result};
use reqwest::{
    header::{ACCEPT_ENCODING, CONTENT_RANGE, ETAG, IF_RANGE, RANGE},
    StatusCode, Url,
};

fn discard(part: &Path, etag: &Path) -> Result<()> {
    for file in [part, etag] {
        if file.try_exists()? {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}

fn fetch(
    client: &Client,
    url: &Url,
    part: &Path,
    tag: &Path,
    size: u64,
    hashed: bool,
) -> Result<()> {
    let mut offset = match part.symlink_metadata() {
        Ok(info) => {
            ensure!(info.is_file(), "断点不是普通文件");
            info.len()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    let validator = super::installed::read_file(tag, 1024)
        .ok()
        .and_then(|v| String::from_utf8(v).ok())
        .filter(|s| s.starts_with('"') && s.ends_with('"') && !s.contains(['\r', '\n']));
    if offset > size || (offset > 0 && validator.is_none() && !hashed) {
        discard(part, tag)?;
        offset = 0;
    }
    if offset == size {
        return Ok(());
    }
    let mut get = client.get(url.clone()).header(ACCEPT_ENCODING, "identity");
    if offset > 0 {
        get = get.header(RANGE, format!("bytes={offset}-"));
        if let Some(v) = &validator {
            get = get.header(IF_RANGE, v);
        }
    }
    let response = get.send().map_err(|e| e.without_url())?;
    let etag = response
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .filter(|s| s.starts_with('"') && s.ends_with('"') && s.len() <= 1024);
    match response.status() {
        StatusCode::PARTIAL_CONTENT if offset > 0 => {
            let expected = format!("bytes {offset}-{}/{size}", size - 1);
            let range = response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok());
            if range != Some(&expected) || validator.as_deref().is_some_and(|v| Some(v) != etag) {
                discard(part, tag)?;
                bail!("断点与服务器当前资源不再匹配，下一次将重新下载");
            }
        }
        StatusCode::OK => {
            // The server ignored Range, or If-Range selected a new object.
            // Replace the partial, never append a full HTTP 200 response.
            discard(part, tag)?;
            offset = 0;
            if let Some(v) = etag {
                write_atomic(tag, v.as_bytes())?;
            }
        }
        StatusCode::RANGE_NOT_SATISFIABLE => {
            discard(part, tag)?;
            bail!("服务器不再接受此断点");
        }
        status => bail!("资源下载返回 {status}"),
    }
    ensure!(
        response.content_length().is_none_or(|n| n == size - offset),
        "资源响应长度不匹配"
    );
    let mut output = if offset == 0 {
        OpenOptions::new().create_new(true).write(true).open(part)?
    } else {
        OpenOptions::new().append(true).open(part)?
    };
    ensure!(output.metadata()?.len() == offset, "续传断点发生变化");
    let copied = std::io::copy(&mut response.take(size - offset + 1), &mut output)?;
    output.sync_all()?;
    ensure!(copied == size - offset, "本次下载未完成，断点已保留");
    Ok(())
}

pub(super) fn download(
    client: &Client,
    url: &str,
    dest: &Path,
    row: &Value,
    size: u64,
    stamp: &str,
    retries: u32,
) -> Result<(String, Option<String>)> {
    let url = Url::parse(url).context("资源下载地址无效")?;
    ensure!(
        matches!(url.scheme(), "https" | "http")
            && url.username().is_empty()
            && url.password().is_none(),
        "不支持此资源下载地址"
    );
    let key = resources::sha256(format!("{url}\n{stamp}").as_bytes());
    let parent = dest.parent().context("缺少下载缓存目录")?.canonicalize()?;
    let part = parent.join(format!(".download-{key}.part"));
    let tag = parent.join(format!(".download-{key}.etag"));
    let hashed = row["meta"].as_u64().unwrap_or(0) & 1 == 0;
    for attempt in 0..=retries {
        let result = (|| -> Result<_> {
            fetch(client, &url, &part, &tag, size, hashed)?;
            let mut bytes = Vec::with_capacity(size as usize);
            let file = File::open(&part)?;
            (&file).take(size + 1).read_to_end(&mut bytes)?;
            if let Err(error) = validate_bundle_bytes(&bytes, row) {
                discard(&part, &tag)?;
                return Err(error);
            }
            fs::rename(&part, dest).context("提交已校验的下载缓存")?;
            let _ = fs::remove_file(&tag);
            Ok((resources::sha256(&bytes), super::installed_index::stamp(&file)))
        })();
        match result {
            Ok(result) => return Ok(result),
            Err(e) if attempt == retries => return Err(e.context("下载未完成，旧发布仍可使用")),
            Err(_) => std::thread::sleep(Duration::from_secs(1 << attempt)),
        }
    }
    unreachable!()
}

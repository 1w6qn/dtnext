use anyhow::{ensure, Context, Result};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

const MEDIA_PREFIX: &str = "/dtnext/communication-channel/media/";
const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_IMAGE: u64 = 32 * 1024 * 1024;
const MAX_IMAGES_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct Catalog {
    pub(super) posts: Vec<Value>,
    pub(super) categories: Vec<Value>,
    pub(super) emojis: Value,
    images: BTreeMap<String, (&'static str, Bytes)>,
}

#[derive(Deserialize)]
struct Manifest {
    posts: Vec<Post>,
    categories: Vec<Category>,
    emojis: BTreeMap<String, Option<String>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Post {
    id: String,
    #[serde(rename = "type")]
    kind: PostKind,
    title: String,
    content: String,
    author: Author,
    cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_aspect_ratio: Option<f64>,
    #[serde(default)]
    cover_params: CoverParams,
    #[serde(default)]
    display_params: DisplayParams,
    assets: Vec<Asset>,
    categories: Vec<String>,
    #[serde(default, skip_serializing)]
    is_private: bool,
    #[serde(default, skip_serializing)]
    is_personal: bool,
    #[serde(default, skip_serializing)]
    only_self: bool,
    #[serde(default, skip_serializing)]
    visibility: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum PostKind {
    Pic,
    Text,
    Music,
}

#[derive(Deserialize, Serialize)]
struct Author {
    name: String,
    avatar: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CoverParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    coordinate_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gradient_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask_range: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mask_opacity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background_blur: Option<f64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DisplayParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    author_name_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail_author_name_color: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Asset {
    #[serde(rename = "type")]
    kind: AssetKind,
    url: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum AssetKind {
    Image,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Category {
    id: u64,
    name: String,
    sort_order: i64,
}

struct Images {
    dir: PathBuf,
    collected: BTreeMap<String, (&'static str, Bytes)>,
    bytes: usize,
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= limit,
        "invalid channel file"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "channel file exceeds size limit"
    );
    Ok(bytes)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_color(color: &Option<String>) -> bool {
    color.as_ref().map_or(true, |value| {
        value.strip_prefix('#').is_some_and(|hex| {
            matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
        })
    })
}

fn valid_dimension(value: Option<u32>) -> bool {
    value.map_or(true, |n| (1..=32768).contains(&n))
}

fn image_mime(extension: &str, bytes: &[u8]) -> Option<&'static str> {
    match extension {
        "png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some("image/png"),
        "jpg" | "jpeg" if bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9") => {
            Some("image/jpeg")
        }
        "gif" if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => Some("image/gif"),
        "webp" if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" => {
            Some("image/webp")
        }
        _ => None,
    }
}

impl Images {
    fn rewrite(&mut self, url: &mut Option<String>) -> Result<()> {
        let Some(relative) = url.take() else {
            return Ok(());
        };
        let leaf = relative
            .strip_prefix("media/")
            .context("channel image must be a local media path")?;
        let (stem, extension) = leaf
            .rsplit_once('.')
            .context("missing channel image extension")?;
        ensure!(
            valid_id(stem) && matches!(extension, "png" | "jpg" | "jpeg" | "gif" | "webp"),
            "invalid channel image filename"
        );
        if !self.collected.contains_key(leaf) {
            let path = match fs::canonicalize(self.dir.join(leaf)) {
                Ok(path) => path,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            ensure!(
                path.parent() == Some(self.dir.as_path()),
                "channel image path escapes media directory"
            );
            let bytes = read_bounded(&path, MAX_IMAGE)?;
            let mime = image_mime(extension, &bytes).context("channel image signature mismatch")?;
            ensure!(
                self.bytes.saturating_add(bytes.len()) <= MAX_IMAGES_BYTES,
                "channel media exceeds memory limit"
            );
            self.bytes += bytes.len();
            self.collected
                .insert(leaf.into(), (mime, Bytes::from(bytes)));
        }
        *url = Some(format!("{MEDIA_PREFIX}{leaf}"));
        Ok(())
    }
}

impl Catalog {
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let root = fs::canonicalize(dir).context("resolve channel catalog directory")?;
        ensure!(root.is_dir(), "invalid channel catalog directory");
        let manifest =
            fs::canonicalize(root.join("manifest.json")).context("resolve channel manifest")?;
        ensure!(
            manifest == root.join("manifest.json") && manifest.is_file(),
            "channel manifest escapes catalog"
        );
        let raw = read_bounded(&manifest, MAX_MANIFEST)?;
        let mut data: Manifest = serde_json::from_slice(&raw).context("parse channel catalog")?;
        let media_dir = root.join("media");
        let media_dir = match fs::canonicalize(&media_dir) {
            Ok(path) => {
                ensure!(
                    path == media_dir && path.is_dir(),
                    "invalid channel media directory"
                );
                path
            }
            Err(error) if error.kind() == ErrorKind::NotFound => media_dir,
            Err(error) => return Err(error.into()),
        };
        let mut images = Images {
            dir: media_dir,
            collected: BTreeMap::new(),
            bytes: 0,
        };
        let mut post_ids = BTreeSet::new();
        let mut category_ids = BTreeSet::new();
        for category in &data.categories {
            ensure!(
                category.id != 0 && category_ids.insert(category.id),
                "invalid or duplicate channel category"
            );
        }
        data.categories
            .sort_by_key(|category| (category.sort_order, category.id));
        // Earlier local imports may contain player-only narrative, never share it across saves.
        data.posts.retain(|p| {
            !p.is_private
                && !p.is_personal
                && !p.only_self
                && p.visibility.as_deref().map_or(true, |v| {
                    v.eq_ignore_ascii_case("public") || v.eq_ignore_ascii_case("all")
                })
                && ![
                    "仅自身可见",
                    "仅自己可见",
                    "仅本人可见",
                    "仅对自身可见",
                    "仅对自己可见",
                    "仅对本人可见",
                ]
                .iter()
                .any(|marker| p.title.contains(marker) || p.content.contains(marker))
        });
        for post in &mut data.posts {
            ensure!(
                valid_id(&post.id) && post_ids.insert(post.id.clone()),
                "invalid or duplicate channel post"
            );
            ensure!(
                post.categories
                    .iter()
                    .all(|id| id.parse::<u64>().is_ok_and(|n| n > 0)),
                "invalid post category ID"
            );
            ensure!(
                post.cover_aspect_ratio
                    .map_or(true, |n| n.is_finite() && n > 0.0),
                "invalid channel cover ratio"
            );
            ensure!(
                valid_color(&post.cover_params.gradient_color)
                    && valid_color(&post.cover_params.text_color)
                    && valid_color(&post.display_params.author_name_color)
                    && valid_color(&post.display_params.detail_author_name_color),
                "invalid channel color"
            );
            images.rewrite(&mut post.cover_url)?;
            images.rewrite(&mut post.author.avatar)?;
            images.rewrite(&mut post.cover_params.background_url)?;
            for asset in &mut post.assets {
                ensure!(
                    valid_dimension(asset.width) && valid_dimension(asset.height),
                    "invalid channel image dimensions"
                );
                images.rewrite(&mut asset.url)?;
            }
        }
        for (code, url) in &mut data.emojis {
            ensure!(valid_id(code), "invalid channel emoji code");
            images.rewrite(url)?;
        }
        Ok(Self {
            posts: data
                .posts
                .into_iter()
                .map(serde_json::to_value)
                .collect::<serde_json::Result<_>>()?,
            categories: data
                .categories
                .into_iter()
                .map(serde_json::to_value)
                .collect::<serde_json::Result<_>>()?,
            emojis: serde_json::to_value(data.emojis)?,
            images: images.collected,
        })
    }

    pub(super) fn media(&self, leaf: &str) -> Option<(&'static str, Bytes)> {
        self.images.get(leaf).cloned()
    }
}

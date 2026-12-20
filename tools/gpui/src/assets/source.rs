//! Read native PC artwork without loading game code or writing to the installation.
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use image::RgbaImage;
use super::decode::{texture, Texture};

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Events,
    Operators,
    Items,
}

impl Kind {
    pub(super) fn accepts(self, bundle: &str) -> bool {
        match self {
            Self::Events => {
                bundle.starts_with("story_review_chapter_bg_h1_")
                    || bundle.starts_with("story_review_mini_activity_bg_h1_storyentrypic_")
            }
            Self::Operators => bundle.starts_with("ui_char_avatar_"),
            Self::Items => bundle.strip_prefix("ui_item_icons_").is_some_and(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
            }),
        }
    }

    fn key(self, name: &str) -> Option<&str> {
        let key = match self {
            Self::Events => name.strip_prefix("storyEntryPic_")?,
            Self::Items => name,
            Self::Operators => {
                let mut parts = name.split('_');
                if parts.next()? != "char"
                    || !parts.next()?.bytes().all(|c| c.is_ascii_digit())
                    || parts.next()?.is_empty()
                    || !matches!(parts.next(), None | Some("1" | "2"))
                    || parts.next().is_some()
                {
                    return None;
                }
                name
            }
        };
        (!key.is_empty()
            && key.len() < 96
            && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        .then_some(key)
    }

    fn thumbnail(self, texture: Texture<'_>) -> Option<RgbaImage> {
        // 直接按 BC7 块取均值，省去全尺寸中间图。
        if matches!(self, Self::Items)
            && texture.format == 25
            && texture.width == 184
            && texture.height == 184
        {
            return texture.inventory_bc7();
        }
        texture.thumbnail(self.edge())
    }

    fn edge(self) -> u32 {
        match self {
            Self::Events => 320,
            Self::Operators => 72,
            Self::Items => 64,
        }
    }
}

pub(super) const BUNDLE_BYTE_LIMIT: u64 = 32 * 1024 * 1024;
pub(super) const THUMBNAIL_BYTE_LIMIT: usize = 32 * 1024 * 1024;
pub(super) const GROUP_LIMIT: usize = 64;

/// Prefer hot-update files over the matching logical bundle in the factory directory.
/// An ambiguous or unreadable hot-update file must not suppress the factory fallback.
fn bundles(root: &Path, kind: Kind) -> BTreeMap<String, [Vec<PathBuf>; 2]> {
    let mut out = BTreeMap::<String, [Vec<PathBuf>; 2]>::new();
    let collection = match kind {
        Kind::Items => "arts",
        _ => "spritepack",
    };
    for (tier, relative) in [
        "Arknights_Data/PersistentData/Bundles",
        "Arknights_Data/StreamingAssets/AB/Windows",
    ]
    .into_iter()
    .enumerate()
    {
        let Ok(dir) = root.join(relative).join(collection).canonicalize() else {
            continue;
        };
        if !dir.starts_with(root) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.take(8192).flatten() {
            let filename = entry.file_name();
            let Some(stem) = filename.to_str().and_then(|s| s.strip_suffix(".ab")) else {
                continue;
            };
            let key = stem.split('.').next().unwrap_or_default();
            if !kind.accepts(key) {
                continue;
            }
            let Ok(file) = entry.path().canonicalize() else {
                continue;
            };
            if file.starts_with(&dir) {
                out.entry(key.to_owned()).or_default()[tier].push(file);
            }
        }
    }
    out
}

pub(crate) fn read(root: &Path, kind: Kind) -> HashMap<String, RgbaImage> {
    let Ok(root) = root.canonicalize() else {
        return HashMap::new();
    };
    let mut images = HashMap::new();
    let mut thumbnail_bytes_left = THUMBNAIL_BYTE_LIMIT;
    for candidates in bundles(&root, kind).into_values().take(GROUP_LIMIT) {
        for tier in candidates {
            let [path] = tier.as_slice() else { continue };
            let mut bytes = Vec::new();
            if File::open(path)
                .and_then(|file| file.take(BUNDLE_BYTE_LIMIT + 1).read_to_end(&mut bytes))
                .ok()
                .is_none_or(|len| len as u64 > BUNDLE_BYTE_LIMIT)
            {
                continue;
            }
            match decode(kind, &bytes, &mut images, &mut thumbnail_bytes_left) {
                Decoded::Full => return images,
                Decoded::Used => break,
                Decoded::Invalid | Decoded::Unused => {}
            }
        }
    }
    images
}

pub(super) enum Decoded {
    Invalid,
    Used,
    Unused,
    Full,
}

pub(super) fn decode(
    kind: Kind,
    bytes: &[u8],
    images: &mut HashMap<String, RgbaImage>,
    thumbnail_bytes_left: &mut usize,
) -> Decoded {
    let Ok(bundle) = dtnext_unityfs::open(bytes) else { return Decoded::Invalid };
    let Some((name, meta)) = bundle.files().find(|(n, _)| n.starts_with("CAB-") && !n.contains('.'))
    else { return Decoded::Unused };
    // The texture layout below applies to the installed Unity 2021.3 PC player.
    if meta.get(8..12) != Some(&22u32.to_be_bytes())
        || meta.get(48..).is_none_or(|bytes| !bytes.starts_with(b"2021.3."))
    {
        return Decoded::Unused;
    }
    let Ok(objects) = dtnext_unityfs::objects(meta, 28) else { return Decoded::Unused };
    let mut used = false;
    for obj in objects {
        let Some((name, texture)) = texture(&bundle, name, obj) else { continue };
        let Some(key) = kind.key(name) else { continue };
        if images.contains_key(key) {
            continue;
        }
        let Some(image) = kind.thumbnail(texture) else { continue };
        let size = image.as_raw().len();
        if size > *thumbnail_bytes_left {
            return Decoded::Full;
        }
        *thumbnail_bytes_left -= size;
        images.insert(key.to_owned(), image);
        used = true;
    }
    if used { Decoded::Used } else { Decoded::Unused }
}

//! Read native PC artwork without loading game code or writing to the installation.
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use image::{RgbaImage, imageops::FilterType};

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Events,
    Operators,
    Items,
}

impl Kind {
    fn accepts(self, bundle: &str) -> bool {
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
        // Inventory art is 184 px BC7. Average each block directly for the small
        // tiles instead of allocating a full-size image and invoking the scaler.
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

const LIMIT: u64 = 32 * 1024 * 1024;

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
    let mut remaining = 32 * 1024 * 1024;
    for candidates in bundles(&root, kind).into_values().take(64) {
        for tier in candidates {
            let [path] = tier.as_slice() else { continue };
            let mut bytes = Vec::new();
            if File::open(path)
                .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
                .ok()
                .is_none_or(|len| len as u64 > LIMIT)
            {
                continue;
            }
            let Ok(bundle) = dtnext_unityfs::open(&bytes) else {
                continue;
            };
            let Some((name, meta)) = bundle
                .files()
                .find(|(n, _)| n.starts_with("CAB-") && !n.contains('.'))
            else {
                continue;
            };
            // The texture layout below applies to the installed Unity 2021.3 PC player.
            if meta.get(8..12) != Some(&22u32.to_be_bytes())
                || meta
                    .get(48..)
                    .is_none_or(|bytes| !bytes.starts_with(b"2021.3."))
            {
                continue;
            }
            let Ok(objects) = dtnext_unityfs::objects(meta, 28) else {
                continue;
            };
            let mut used = false;
            for obj in objects {
                let Some((name, texture)) = texture(&bundle, name, obj) else {
                    continue;
                };
                let Some(key) = kind.key(name) else { continue };
                if images.contains_key(key) {
                    continue;
                }
                let Some(image) = kind.thumbnail(texture) else {
                    continue;
                };
                let size = image.as_raw().len();
                if size > remaining {
                    return images;
                }
                remaining -= size;
                images.insert(key.to_owned(), image);
                used = true;
            }
            if used {
                break;
            }
        }
    }
    images
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn texture<'a>(
    bundle: &'a dtnext_unityfs::Bundle,
    cab: &str,
    object: &'a [u8],
) -> Option<(&'a str, Texture<'a>)> {
    let len = u32_at(object, 0)? as usize;
    if len == 0 || len >= 128 {
        return None;
    }
    let name = std::str::from_utf8(object.get(4..4 + len)?).ok()?;
    let header = object.get((len + 7) & !3..)?;
    let width = u32_at(header, 8)?;
    let height = u32_at(header, 12)?;
    let format = u32_at(header, 24)?;
    if width == 0 || height == 0 || width > 2048 || height > 2048 {
        return None;
    }
    let platform_len = u32_at(header, 80)? as usize;
    if platform_len > 4096 {
        return None;
    }
    let image_len_pos = 84 + ((platform_len + 3) & !3);
    let inline_len = u32_at(header, image_len_pos)? as usize;
    let stream = header.get(image_len_pos + 4..)?;
    let data = if inline_len != 0 {
        stream.get(..inline_len)?
    } else {
        let offset = usize::try_from(u64::from_le_bytes(stream.get(..8)?.try_into().ok()?)).ok()?;
        let size = u32_at(stream, 8)? as usize;
        let path_len = u32_at(stream, 12)? as usize;
        if path_len > 256 {
            return None;
        }
        let path = std::str::from_utf8(stream.get(16..16 + path_len)?).ok()?;
        let expected = format!("{cab}.resS");
        if path.rsplit('/').next()? != expected {
            return None;
        }
        let res = bundle.files().find(|(name, _)| *name == expected)?.1;
        res.get(offset..offset.checked_add(size)?)?
    };
    Some((
        name,
        Texture {
            width,
            height,
            format,
            data,
        },
    ))
}

struct Texture<'a> {
    width: u32,
    height: u32,
    format: u32,
    data: &'a [u8],
}

impl Texture<'_> {
    fn inventory_bc7(self) -> Option<RgbaImage> {
        const EDGE: usize = 46;
        let blocks = self.data.get(..EDGE * EDGE * 16)?;
        let mut pixels = vec![0u8; EDGE * EDGE * 4];
        let mut decoded = [0u8; 64];
        for (row, compressed) in blocks
            .chunks_exact(EDGE * 16)
            .zip(pixels.chunks_exact_mut(EDGE * 4).rev())
        {
            for (bytes, pixel) in row.chunks_exact(16).zip(compressed.chunks_exact_mut(4)) {
                bcdec_rs::bc7(bytes, &mut decoded, 16);
                // Four central samples retain the antialiased silhouette at tile size.
                for c in 0..4 {
                    pixel[c] = ((u16::from(decoded[20 + c])
                        + u16::from(decoded[24 + c])
                        + u16::from(decoded[36 + c])
                        + u16::from(decoded[40 + c])
                        + 2)
                        / 4) as u8;
                }
            }
        }
        RgbaImage::from_raw(EDGE as u32, EDGE as u32, pixels)
    }

    fn thumbnail(self, edge: u32) -> Option<RgbaImage> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut rgba = vec![0; w * h * 4];
        if self.format == 4 {
            for y in 0..h {
                let src = y * w * 4;
                let dst = (h - 1 - y) * w * 4;
                rgba[dst..dst + w * 4].copy_from_slice(self.data.get(src..src + w * 4)?);
            }
        } else {
            let (block_size, decode): (_, fn(&[u8], &mut [u8], usize)) = match self.format {
                10 => (8, bcdec_rs::bc1),
                12 => (16, bcdec_rs::bc3),
                25 => (16, bcdec_rs::bc7),
                _ => return None,
            };
            let (cols, rows) = (w.div_ceil(4), h.div_ceil(4));
            let data = self.data.get(..cols * rows * block_size)?;
            let mut block = [0u8; 64];
            for (n, compressed) in data.chunks_exact(block_size).enumerate() {
                let (x, y) = ((n % cols) * 4, (n / cols) * 4);
                decode(compressed, &mut block, 16);
                let take = (w - x).min(4) * 4;
                for row in 0..(h - y).min(4) {
                    let dst = ((h - y - row - 1) * w + x) * 4;
                    rgba[dst..dst + take].copy_from_slice(&block[row * 16..row * 16 + take]);
                }
            }
        }
        let image = RgbaImage::from_raw(self.width, self.height, rgba)?;
        let max = self.width.max(self.height);
        if max <= edge {
            return Some(image);
        }
        Some(image::imageops::resize(
            &image,
            (self.width * edge / max).max(1),
            (self.height * edge / max).max(1),
            FilterType::Triangle,
        ))
    }
}

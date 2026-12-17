//! Decode supported native texture formats; no catalogue or UI state.
use image::{RgbaImage, imageops::FilterType};
fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

pub(super) fn texture<'a>(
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

pub(super) struct Texture<'a> {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: u32,
    data: &'a [u8],
}

impl Texture<'_> {
    pub(super) fn inventory_bc7(self) -> Option<RgbaImage> {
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

    pub(super) fn thumbnail(self, edge: u32) -> Option<RgbaImage> {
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

use std::io::{Seek, SeekFrom, Write};

const LIMIT: u64 = 1024 * 1024 * 1024;
const MAX_JPEG: usize = 512 * 1024;
pub const FPS: u32 = 15;
pub const MAX_SLOTS: u32 = FPS * 30 * 60;
const AVIH_FRAMES: u64 = 48;
const STRH_FRAMES: u64 = 140;
const MOVI_SIZE: u64 = 216;
const MOVI_TAG: u64 = 220;
const HEADER_SIZE: u64 = 224;

pub fn validate_frame(data: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        (4..=MAX_JPEG).contains(&data.len())
            && data.starts_with(&[0xff, 0xd8])
            && data.ends_with(&[0xff, 0xd9]),
        "视频帧不是有效的有界 JPEG"
    );
    Ok(())
}

fn u(w: &mut impl Write, n: u32) -> std::io::Result<()> {
    w.write_all(&n.to_le_bytes())
}
fn seq(w: &mut impl Write, values: &[u32]) -> std::io::Result<()> {
    for &n in values {
        u(w, n)?;
    }
    Ok(())
}

/// One indexed Motion JPEG stream in AVI 1.0. No codec or subprocess required.
pub struct Avi<W> {
    out: W,
    offset: u64,
    entries: Vec<(u32, u32)>,
}
impl<W: Write + Seek> Avi<W> {
    pub fn new(mut out: W, width: u16, height: u16) -> std::io::Result<Self> {
        let (x, y) = (u32::from(width), u32::from(height));
        out.write_all(b"RIFF")?;
        u(&mut out, 0)?;
        out.write_all(b"AVI LIST")?;
        u(&mut out, 192)?;
        out.write_all(b"hdrlavih")?;
        u(&mut out, 56)?;
        seq(
            &mut out,
            &[
                1_000_000 / FPS,
                MAX_JPEG as u32 * FPS,
                0,
                0x10,
                0,
                0,
                1,
                MAX_JPEG as u32,
                x,
                y,
                0,
                0,
                0,
                0,
            ],
        )?;
        out.write_all(b"LIST")?;
        u(&mut out, 116)?;
        out.write_all(b"strlstrh")?;
        u(&mut out, 56)?;
        out.write_all(b"vidsMJPG")?;
        seq(
            &mut out,
            &[0, 0, 0, 1, FPS, 0, 0, MAX_JPEG as u32, u32::MAX, 0, 0],
        )?;
        out.write_all(&width.to_le_bytes())?;
        out.write_all(&height.to_le_bytes())?;
        out.write_all(b"strf")?;
        seq(&mut out, &[40, 40, x, y, 0x0018_0001])?;
        out.write_all(b"MJPG")?;
        seq(&mut out, &[x * y * 3, 0, 0, 0, 0])?;
        out.write_all(b"LIST")?;
        u(&mut out, 0)?;
        out.write_all(b"movi")?;
        debug_assert_eq!(out.stream_position()?, HEADER_SIZE);
        Ok(Self {
            out,
            offset: HEADER_SIZE,
            entries: Vec::new(),
        })
    }
    pub fn push(&mut self, jpeg: &[u8]) -> std::io::Result<bool> {
        let n = jpeg.len() as u32;
        let bytes = 8 + u64::from(n + n % 2);
        if self.offset + bytes + 8 + (self.entries.len() as u64 + 1) * 16 > LIMIT
            || self.entries.len() >= MAX_SLOTS as usize
        {
            return Ok(false);
        }
        self.out.write_all(b"00dc")?;
        u(&mut self.out, n)?;
        self.out.write_all(jpeg)?;
        if n % 2 != 0 {
            self.out.write_all(&[0])?;
        }
        self.entries.push(((self.offset - MOVI_TAG) as u32, n));
        self.offset += bytes;
        Ok(true)
    }
    pub fn frames(&self) -> u32 {
        self.entries.len() as u32
    }
    pub fn finish(mut self) -> std::io::Result<W> {
        self.out.write_all(b"idx1")?;
        let frames = self.frames();
        u(&mut self.out, frames * 16)?;
        for &(offset, n) in &self.entries {
            self.out.write_all(b"00dc")?;
            seq(&mut self.out, &[0x10, offset, n])?;
        }
        let end = self.offset + 8 + u64::from(self.frames()) * 16;
        for (at, value) in [
            (4, (end - 8) as u32),
            (AVIH_FRAMES, self.frames()),
            (STRH_FRAMES, self.frames()),
            (MOVI_SIZE, (self.offset - MOVI_TAG) as u32),
        ] {
            self.out.seek(SeekFrom::Start(at))?;
            u(&mut self.out, value)?;
        }
        self.out.flush()?;
        Ok(self.out)
    }
}

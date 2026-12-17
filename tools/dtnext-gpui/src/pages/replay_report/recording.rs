//! Validate the project's one-stream MJPEG layout. Index reads are bounded;
//! seeking decodes one JPEG, and clip export never recompresses a frame.
#[path = "../../../../il2cpp-bridge/src/plugin/battle_video/avi.rs"]
mod avi;
use anyhow::{Context, Result, ensure};
use gpui::RenderImage;
use image::{Frame, ImageFormat, ImageReader};
use smallvec::smallvec;
use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Mutex},
};

const HEADER: u64 = 224;
const MAX_SIZE: u64 = 1024 * 1024 * 1024;
fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("fixed size AVI record"))
}

pub(super) struct Recording {
    file: Mutex<File>,
    index: Vec<(u64, u32)>,
    pub width: u16,
    pub height: u16,
}

impl Recording {
    pub fn open(path: &Path) -> Result<Self> {
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(1);
        }
        let mut file = opts.open(path).context("录屏不可读或仍在录制")?;
        let stat = file.metadata()?;
        let len = stat.len();
        ensure!(
            stat.is_file() && (HEADER + 8..=MAX_SIZE).contains(&len),
            "请选已结束的 DTNext AVI，最大 1 GiB"
        );
        let mut h = [0u8; HEADER as usize];
        file.read_exact(&mut h)?;
        let count = number(&h, 48);
        ensure!(
            &h[0..4] == b"RIFF"
                && u64::from(number(&h, 4)) + 8 == len
                && &h[8..16] == b"AVI LIST"
                && &h[20..28] == b"hdrlavih"
                && &h[100..104] == b"strh"
                && &h[108..116] == b"vidsMJPG"
                && &h[220..224] == b"movi"
                && number(&h, 56) == 1
                && number(&h, 128) == 1
                && number(&h, 132) == avi::FPS
                && number(&h, 140) == count
                && (1..=avi::MAX_SLOTS).contains(&count),
            "仅支持内置录制器生成的 15 FPS 单路 MJPEG AVI（无声）"
        );
        let (width, height) = (
            u16::try_from(number(&h, 64))?,
            u16::try_from(number(&h, 68))?,
        );
        ensure!(
            (16..=960).contains(&width) && (16..=540).contains(&height),
            "录屏尺寸超出限制"
        );
        let offset = 220 + u64::from(number(&h, 216));
        ensure!(offset + 8 + 16 * u64::from(count) == len, "录屏索引不完整");
        file.seek(SeekFrom::Start(offset))?;
        let mut idx = vec![0; 8 + 16 * count as usize];
        file.read_exact(&mut idx)?;
        ensure!(
            &idx[..4] == b"idx1" && number(&idx, 4) == count * 16,
            "缺少帧索引"
        );
        let mut index = Vec::with_capacity(count as usize);
        let mut next = HEADER;
        for chunk in idx[8..].chunks_exact(16) {
            let start = 220 + u64::from(number(chunk, 8));
            let size = number(chunk, 12);
            ensure!(
                &chunk[..4] == b"00dc" && start == next && (4..=512 * 1024).contains(&size),
                "录屏索引损坏"
            );
            next += 8 + u64::from(size + size % 2);
            ensure!(next <= offset, "帧越界");
            index.push((start, size));
        }
        ensure!(next == offset, "录屏含未声明的数据流");
        Ok(Self {
            file: Mutex::new(file),
            index,
            width,
            height,
        })
    }

    pub fn count(&self) -> usize {
        self.index.len()
    }
    pub fn time(frame: usize) -> u64 {
        (frame as u64 * 1000).div_ceil(u64::from(avi::FPS))
    }
    pub fn frame(&self, ms: u64) -> usize {
        ((ms * u64::from(avi::FPS) / 1000) as usize).min(self.count() - 1)
    }
    pub fn size(&self, a: usize, b: usize) -> u64 {
        let (end, size) = self.index[b];
        HEADER + end + 8 + u64::from(size + size % 2) - self.index[a].0
            + 8
            + 16 * (b - a + 1) as u64
    }
    fn bytes(&self, n: usize) -> Result<Vec<u8>> {
        let &(offset, size) = self.index.get(n).context("录屏帧不存在")?;
        let mut data = vec![0; size as usize];
        let mut chunk = [0; 8];
        let mut src = self
            .file
            .lock()
            .map_err(|_| anyhow::anyhow!("原录屏已不可读"))?;
        src.seek(SeekFrom::Start(offset))?;
        src.read_exact(&mut chunk)?;
        ensure!(
            &chunk[..4] == b"00dc" && number(&chunk, 4) == size,
            "帧与索引不符"
        );
        src.read_exact(&mut data)?;
        drop(src);
        avi::validate_frame(&data)?;
        let dims =
            ImageReader::with_format(Cursor::new(&data), ImageFormat::Jpeg).into_dimensions()?;
        ensure!(
            dims == (u32::from(self.width), u32::from(self.height)),
            "JPEG 帧尺寸与录屏不一致"
        );
        Ok(data)
    }
    pub fn image(&self, n: usize) -> Result<Arc<RenderImage>> {
        let jpeg = self.bytes(n)?;
        let mut rgba = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg)?.to_rgba8();
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Ok(Arc::new(RenderImage::new(smallvec![Frame::new(rgba)])))
    }
    pub fn export(&self, file: File, first: usize, last: usize) -> Result<()> {
        ensure!(first <= last && last < self.count(), "片段范围无效");
        let mut dst = avi::Avi::new(BufWriter::new(file), self.width, self.height)?;
        for i in first..=last {
            ensure!(dst.push(&self.bytes(i)?)?, "录屏长度超过支持范围");
        }
        let out = dst.finish()?;
        out.get_ref().sync_all()?;
        ensure!(
            out.get_ref().metadata()?.len() == self.size(first, last),
            "导出体积与索引不符"
        );
        Ok(())
    }
}

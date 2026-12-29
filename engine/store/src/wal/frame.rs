use std::io::Read;

use anyhow::{ensure, Context, Result};

pub(super) const LOG_MAGIC: &[u8; 8] = b"DTL3HDR1";
const HEADER_LEN: usize = 44;
const HEADER_CRC: usize = 40;

/// 编码正文时为 DTL3 的固定字段和变长 uid 留出空间。
pub fn frame_prefix_len(uid: &str) -> Result<usize> {
    ensure!(
        u16::try_from(uid.len()).is_ok(),
        "WAL uid exceeds frame length"
    );
    Ok(HEADER_LEN + uid.len())
}

#[derive(Clone, Copy)]
pub(super) struct Payload {
    pub(super) len: u32,
    crc: u32,
}

impl Payload {
    pub(super) fn read<'a>(
        &self,
        input: &mut impl Read,
        buffer: &'a mut Vec<u8>,
        seq: u64,
    ) -> Result<&'a [u8]> {
        let len = self.len as usize;
        if len > buffer.len() {
            buffer.try_reserve(len - buffer.len())?;
            buffer.resize(len, 0);
        }
        let bytes = &mut buffer[..len];
        input.read_exact(bytes)?;
        self.verify(crc32fast::hash(bytes), seq)?;
        Ok(bytes)
    }

    // 建索引只需核对每一帧的完整性，不为正文分配等长的缓冲。
    pub(super) fn scan(&self, input: &mut impl Read, scratch: &mut [u8], seq: u64) -> Result<()> {
        let mut hash = crc32fast::Hasher::new();
        let mut remaining = self.len as usize;
        while remaining != 0 {
            let size = remaining.min(scratch.len());
            input.read_exact(&mut scratch[..size])?;
            hash.update(&scratch[..size]);
            remaining -= size;
        }
        self.verify(hash.finalize(), seq)
    }

    fn verify(&self, crc: u32, seq: u64) -> Result<()> {
        ensure!(crc == self.crc, "invalid WAL CRC at sequence {seq}");
        Ok(())
    }
}

pub(super) struct Header {
    pub(super) op: u16,
    uid_len: u16,
    uid_crc: u32,
    pub(super) payload: Payload,
}

impl Header {
    pub(super) fn encode(frame: &mut [u8], uid: &str, seq: u64, ts: i64, op: u16) -> Result<Self> {
        let (prefix, body) = frame
            .split_at_mut_checked(frame_prefix_len(uid)?)
            .context("missing WAL frame prefix")?;
        let payload = Payload {
            len: u32::try_from(body.len()).context("WAL payload exceeds frame length")?,
            crc: crc32fast::hash(body),
        };
        let meta = Self {
            op,
            uid_len: uid.len() as u16,
            uid_crc: crc32fast::hash(uid.as_bytes()),
            payload,
        };
        let (header, uid_bytes) = prefix.split_at_mut(HEADER_LEN);
        header[..8].copy_from_slice(LOG_MAGIC);
        header[8..16].copy_from_slice(&seq.to_le_bytes());
        header[16..24].copy_from_slice(&ts.to_le_bytes());
        header[24..26].copy_from_slice(&op.to_le_bytes());
        header[26..28].copy_from_slice(&meta.uid_len.to_le_bytes());
        header[28..32].copy_from_slice(&payload.len.to_le_bytes());
        header[32..36].copy_from_slice(&meta.uid_crc.to_le_bytes());
        header[36..40].copy_from_slice(&payload.crc.to_le_bytes());
        let crc = crc32fast::hash(&header[..HEADER_CRC]);
        header[HEADER_CRC..].copy_from_slice(&crc.to_le_bytes());
        uid_bytes.copy_from_slice(uid.as_bytes());
        Ok(meta)
    }

    /// 半帧只能出现在尾段，已经写出的魔数和序号仍须逐字节匹配。
    pub(super) fn read(
        input: &mut impl Read,
        offset: u64,
        available: u64,
        seq: u64,
    ) -> Result<Option<Self>> {
        let mut header = [0; HEADER_LEN];
        let len = available.min(HEADER_LEN as u64) as usize;
        input.read_exact(&mut header[..len])?;
        let magic = len.min(LOG_MAGIC.len());
        ensure!(
            header[..magic] == LOG_MAGIC[..magic],
            "invalid WAL magic at byte {offset}"
        );
        if len > LOG_MAGIC.len() {
            let prefix = &header[8..len.min(16)];
            ensure!(
                prefix == &seq.to_le_bytes()[..prefix.len()],
                "expected WAL sequence {seq} at byte {offset}"
            );
        }
        if len < HEADER_LEN {
            return Ok(None);
        }
        let crc = u32::from_le_bytes(header[HEADER_CRC..].try_into()?);
        ensure!(
            crc32fast::hash(&header[..HEADER_CRC]) == crc,
            "invalid WAL header CRC at sequence {seq}"
        );
        Ok(Some(Self {
            op: u16::from_le_bytes(header[24..26].try_into()?),
            uid_len: u16::from_le_bytes(header[26..28].try_into()?),
            uid_crc: u32::from_le_bytes(header[32..36].try_into()?),
            payload: Payload {
                len: u32::from_le_bytes(header[28..32].try_into()?),
                crc: u32::from_le_bytes(header[36..40].try_into()?),
            },
        }))
    }

    pub(super) fn prefix_len(&self) -> u64 {
        HEADER_LEN as u64 + u64::from(self.uid_len)
    }

    pub(super) fn read_uid<'a>(
        &self,
        input: &mut impl Read,
        buffer: &'a mut Vec<u8>,
        seq: u64,
    ) -> Result<&'a str> {
        buffer.resize(usize::from(self.uid_len), 0);
        input.read_exact(buffer)?;
        ensure!(
            crc32fast::hash(buffer) == self.uid_crc,
            "invalid WAL uid CRC at sequence {seq}"
        );
        std::str::from_utf8(buffer).context("invalid WAL uid")
    }
}

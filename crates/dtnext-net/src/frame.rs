use std::io::{self, IoSlice};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::OwnedReadHalf;
use tokio::time::{self, Instant};

pub const HEADER_LEN: usize = 8;

/// 只有在帧与帧之间才允许正常 EOF。
pub(crate) async fn read_length<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
) -> io::Result<Option<usize>> {
    let mut bytes = [0; 4];
    let count = reader.read(&mut bytes).await?;
    if count == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut bytes[count..]).await?;
    Ok(Some(u32::from_be_bytes(bytes) as usize))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub message_id: u32,
    pub body: Vec<u8>,
}

/// 长度不含八字节帧头。取消读取可能已经消耗部分帧，调用方必须关闭连接。
pub async fn read_frame<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    max_payload_len: usize,
) -> io::Result<Option<Frame>> {
    let Some(length) = read_length(reader).await? else {
        return Ok(None);
    };
    if length > max_payload_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "AutoChess frame payload exceeds limit",
        ));
    }

    let message_id = reader.read_u32().await?;
    let mut body = Vec::new();
    body.try_reserve_exact(length)
        .map_err(|error| io::Error::other(error.to_string()))?;
    body.resize(length, 0);
    reader.read_exact(&mut body).await?;
    Ok(Some(Frame { message_id, body }))
}

impl Frame {
    pub(crate) fn empty(message_id: u32) -> Self {
        Self {
            message_id,
            body: Vec::new(),
        }
    }

    /// 由调用方决定何时刷出。取消写入后不能继续复用连接。
    pub async fn write_to<W: AsyncWrite + Unpin + ?Sized>(&self, writer: &mut W) -> io::Result<()> {
        let length = u32::try_from(self.body.len()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "AutoChess frame payload exceeds u32",
            )
        })?;
        let mut header = [0; HEADER_LEN];
        header[..4].copy_from_slice(&length.to_be_bytes());
        header[4..].copy_from_slice(&self.message_id.to_be_bytes());
        if self.body.is_empty() || !writer.is_write_vectored() {
            writer.write_all(&header).await?;
            return writer.write_all(&self.body).await;
        }
        let slices = [IoSlice::new(&header), IoSlice::new(&self.body)];
        let written = writer.write_vectored(&slices).await?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        if written < HEADER_LEN {
            writer.write_all(&header[written..]).await?;
        }
        let body_written = written.saturating_sub(HEADER_LEN);
        writer.write_all(&self.body[body_written..]).await
    }
}

pub(super) struct RoomReader {
    reader: OwnedReadHalf,
    connected_at: Instant,
    max_payload: usize,
}

impl RoomReader {
    pub(super) fn new(reader: OwnedReadHalf, max_payload: usize) -> Self {
        Self {
            reader,
            connected_at: Instant::now(),
            max_payload,
        }
    }

    /// 入场前的心跳不能续期；成功入场后才按帧重置空闲期限。
    fn deadline(&self, joined: bool) -> io::Result<Instant> {
        let now = Instant::now();
        if joined {
            return Ok(now + Duration::from_secs(30));
        }
        let deadline = self.connected_at + Duration::from_secs(10);
        if now >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(deadline)
    }

    pub(super) async fn next<T>(
        &mut self,
        joined: bool,
        decode: impl FnOnce(Frame) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let deadline = self.deadline(joined)?;
        let read = read_frame(&mut self.reader, self.max_payload);
        time::timeout_at(deadline, read)
            .await??
            .map(decode)
            .transpose()
    }
}

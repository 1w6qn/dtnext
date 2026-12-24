use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::Instant;

/// 入场前的心跳不能续期；成功入场后才按帧重置空闲期限。
pub(crate) fn room_read_deadline(connected_at: Instant, joined: bool) -> io::Result<Instant> {
    let now = Instant::now();
    if joined {
        return Ok(now + Duration::from_secs(30));
    }
    let deadline = connected_at + Duration::from_secs(10);
    if now >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(deadline)
}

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

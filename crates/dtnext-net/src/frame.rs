use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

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

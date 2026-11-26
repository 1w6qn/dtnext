//! ArkHub 标准 TCP 帧与 protobuf 基础类型。
//!
//! `LongServiceNetMsgSerializer` 和 DoctorateTs 的 `session/codec.ts` 使用
//! `[总长度 u32 BE][MainID u32 BE][SubID u64 BE][载荷]`。总长度包含帧头。
//! 载荷由调用方按消息解释。心跳时间戳和部分玩法消息的序号前缀属于载荷。

use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::task::Poll;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub const HEADER_LEN: usize = 16;
/// 含帧头的双向帧长上限，沿用 DoctorateTs `session/server.ts` 的接收上限。
pub const MAX_FRAME_LEN: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub main_id: u32,
    pub sub_id: u64,
    pub body: Vec<u8>,
}

/// 读取一帧。帧间正常 EOF 返回 `Ok(None)`，截断返回 `UnexpectedEof`。
/// 长度越界返回 `InvalidData`，在分配载荷缓冲前完成校验。
/// 取消后流可能已消耗部分帧，调用方需要结束该连接。
pub async fn read_frame<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
) -> io::Result<Option<Frame>> {
    let mut length = [0; 4];
    if !read_exact(reader, &mut length, true).await? {
        return Ok(None);
    }
    let length = u32::from_be_bytes(length) as usize;
    if !(HEADER_LEN..=MAX_FRAME_LEN).contains(&length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid ArkHub frame length: {length}"),
        ));
    }

    let mut ids = [0; HEADER_LEN - 4];
    read_exact(reader, &mut ids, false).await?;
    let (main_id, sub_id) = ids.split_at(4);
    let mut body = vec![0; length - HEADER_LEN];
    read_exact(reader, &mut body, false).await?;
    Ok(Some(Frame {
        main_id: u32::from_be_bytes(main_id.try_into().unwrap()),
        sub_id: u64::from_be_bytes(sub_id.try_into().unwrap()),
        body,
    }))
}

/// 写入一帧。载荷越界时在写入前返回 `InvalidInput`。
/// 调用方负责按需 flush。取消后流可能已有部分帧，调用方需要结束该连接。
pub async fn write_frame<W: AsyncWrite + Unpin + ?Sized>(
    writer: &mut W,
    main_id: u32,
    sub_id: u64,
    body: &[u8],
) -> io::Result<()> {
    if body.len() > MAX_FRAME_LEN - HEADER_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("ArkHub frame payload too large: {} bytes", body.len()),
        ));
    }

    let length = (HEADER_LEN + body.len()) as u32;
    let mut header = [0; HEADER_LEN];
    header[..4].copy_from_slice(&length.to_be_bytes());
    header[4..8].copy_from_slice(&main_id.to_be_bytes());
    header[8..].copy_from_slice(&sub_id.to_be_bytes());
    write_all(writer, &header).await?;
    write_all(writer, body).await
}

// 直接使用 Tokio 的 I/O trait，沿用工作区现有 feature。
async fn read_exact<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    mut remaining: &mut [u8],
    mut allow_eof: bool,
) -> io::Result<bool> {
    while !remaining.is_empty() {
        let read = poll_fn(|cx| {
            let mut buf = ReadBuf::new(remaining);
            std::task::ready!(Pin::new(&mut *reader).poll_read(cx, &mut buf))?;
            Poll::Ready(Ok::<_, io::Error>(buf.filled().len()))
        })
        .await?;
        if read == 0 {
            return if allow_eof {
                Ok(false)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated ArkHub frame",
                ))
            };
        }
        remaining = &mut remaining[read..];
        allow_eof = false;
    }
    Ok(true)
}

async fn write_all<W: AsyncWrite + Unpin + ?Sized>(
    writer: &mut W,
    mut remaining: &[u8],
) -> io::Result<()> {
    while !remaining.is_empty() {
        let written = poll_fn(|cx| Pin::new(&mut *writer).poll_write(cx, remaining)).await?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write ArkHub frame",
            ));
        }
        remaining = &remaining[written..];
    }
    Ok(())
}

const MAX_FIELD_NUMBER: u32 = (1 << 29) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtoField<'a> {
    pub number: u32,
    pub value: ProtoValue<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
    Fixed64(u64),
}

/// 按线序读取 protobuf 字段，保留重复字段，字节字段直接借用输入切片。
/// 字符串、嵌套消息和 packed 字段由调用方按字段定义解释。
pub struct ProtoReader<'a> {
    remaining: &'a [u8],
}

impl<'a> ProtoReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { remaining: bytes }
    }

    pub fn next_varint(&mut self) -> io::Result<Option<u64>> {
        if self.remaining.is_empty() {
            return Ok(None);
        }
        take_varint(&mut self.remaining).map(Some)
    }

    /// 读完返回 `Ok(None)`。畸形字段返回错误并保留游标。
    /// 截断返回 `UnexpectedEof`，非法字段号、varint 溢出及不支持的 wire type 返回 `InvalidData`。
    pub fn next_field(&mut self) -> io::Result<Option<ProtoField<'a>>> {
        if self.remaining.is_empty() {
            return Ok(None);
        }

        let mut remaining = self.remaining;
        let tag = take_varint(&mut remaining)?;
        let number = tag >> 3;
        if !(1..=u64::from(MAX_FIELD_NUMBER)).contains(&number) {
            return Err(invalid_proto("invalid protobuf field number"));
        }
        let value = match tag & 7 {
            0 => ProtoValue::Varint(take_varint(&mut remaining)?),
            1 => ProtoValue::Fixed64(u64::from_le_bytes(take_array(&mut remaining)?)),
            2 => {
                let length = usize::try_from(take_varint(&mut remaining)?)
                    .map_err(|_| invalid_proto("protobuf field length exceeds usize"))?;
                let (bytes, rest) = remaining
                    .split_at_checked(length)
                    .ok_or_else(truncated_proto)?;
                remaining = rest;
                ProtoValue::Bytes(bytes)
            }
            5 => ProtoValue::Fixed32(u32::from_le_bytes(take_array(&mut remaining)?)),
            _ => return Err(invalid_proto("unsupported protobuf wire type")),
        };
        self.remaining = remaining;
        Ok(Some(ProtoField {
            number: number as u32,
            value,
        }))
    }
}

fn take_array<const N: usize>(remaining: &mut &[u8]) -> io::Result<[u8; N]> {
    let (bytes, rest) = remaining.split_first_chunk().ok_or_else(truncated_proto)?;
    *remaining = rest;
    Ok(*bytes)
}

fn take_varint(remaining: &mut &[u8]) -> io::Result<u64> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, rest) = remaining.split_first().ok_or_else(truncated_proto)?;
        *remaining = rest;
        if shift == 63 && byte > 1 {
            return Err(invalid_proto("protobuf varint exceeds 64 bits"));
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    unreachable!("a valid tenth varint byte ends the value")
}

fn invalid_proto(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn truncated_proto() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "truncated protobuf field")
}

/// 按调用顺序追加 protobuf 字段。字段号由调用方按消息定义指定，
/// 取值超出 `1..=0x1fff_ffff` 时字段方法会 panic。
#[derive(Clone, Default)]
pub struct ProtoBuilder {
    bytes: Vec<u8>,
}

impl ProtoBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// protobuf `int32`/`int64` 的负值可先符号扩展到 `i64` 再转换为 `u64`。
    pub fn varint(&mut self, field: u32, value: u64) -> &mut Self {
        self.push_tag(field, 0);
        self.push_varint(value);
        self
    }

    pub fn bytes(&mut self, field: u32, value: &[u8]) -> &mut Self {
        self.push_tag(field, 2);
        self.push_varint(value.len() as u64);
        self.bytes.extend_from_slice(value);
        self
    }

    pub fn packed_varints(
        &mut self,
        field: u32,
        values: impl IntoIterator<Item = u64>,
    ) -> &mut Self {
        let mut packed = Self::new();
        for value in values {
            packed.push_varint(value);
        }
        if !packed.as_slice().is_empty() {
            self.bytes(field, packed.as_slice());
        }
        self
    }

    pub fn string(&mut self, field: u32, value: &str) -> &mut Self {
        self.bytes(field, value.as_bytes())
    }

    pub fn fixed32(&mut self, field: u32, value: u32) -> &mut Self {
        self.push_tag(field, 5);
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    fn push_tag(&mut self, field: u32, wire_type: u8) {
        assert!(
            (1..=MAX_FIELD_NUMBER).contains(&field),
            "invalid protobuf field number: {field}"
        );
        self.push_varint((u64::from(field) << 3) | u64::from(wire_type));
    }

    fn push_varint(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.bytes.push((value as u8 & 0x7f) | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }
}

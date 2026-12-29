use super::messages::{GAMEPLAY_MAIN_ID, NOTIFY_ERROR_MESSAGE_NOTIFY};
use super::wire::{self, ProtoBuilder, ProtoReader, ProtoValue};
use super::Packet;
use std::io;

pub(super) fn packet(sub_id: u64, body: ProtoBuilder) -> Packet {
    Packet {
        main_id: GAMEPLAY_MAIN_ID,
        sub_id,
        body: body.into_bytes(),
    }
}

pub(super) fn sequenced(sub_id: u64, sequence: &[u8], body: ProtoBuilder) -> Packet {
    let mut reply = packet(sub_id, body);
    reply.body.splice(..0, sequence.iter().copied());
    reply
}

pub(super) fn code_body(code: u64) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, code);
    body
}

pub(super) fn error_packet(code: u64) -> Packet {
    packet(NOTIFY_ERROR_MESSAGE_NOTIFY, code_body(code))
}

pub(super) struct Fields<'a>(Vec<wire::ProtoField<'a>>);

impl<'a> Fields<'a> {
    pub(super) fn num(&self, number: u32) -> Option<u64> {
        self.0.iter().rev().find_map(|field| match field.value {
            ProtoValue::Varint(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    pub(super) fn bytes(&self, number: u32) -> Option<&'a [u8]> {
        self.messages(number).last()
    }

    pub(super) fn string(&self, number: u32) -> Option<&'a str> {
        std::str::from_utf8(self.bytes(number)?).ok()
    }

    pub(super) fn fixed32(&self, number: u32) -> Option<u32> {
        self.0.iter().rev().find_map(|field| match field.value {
            ProtoValue::Fixed32(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    pub(super) fn messages(&self, number: u32) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |field| match field.value {
            ProtoValue::Bytes(value) if field.number == number => Some(value),
            _ => None,
        })
    }

    pub(super) fn numbers(&self, number: u32) -> io::Result<Vec<u64>> {
        let mut values = Vec::new();
        for field in self.0.iter().filter(|field| field.number == number) {
            match field.value {
                ProtoValue::Varint(value) => values.push(value),
                ProtoValue::Bytes(bytes) => {
                    let mut reader = ProtoReader::new(bytes);
                    while let Some(value) = reader.next_varint()? {
                        values.push(value);
                    }
                }
                _ => return Err(invalid()),
            }
        }
        Ok(values)
    }
}

pub(super) fn fields(bytes: &[u8]) -> io::Result<Fields<'_>> {
    let mut reader = ProtoReader::new(bytes);
    let mut fields = Vec::new();
    while let Some(field) = reader.next_field()? {
        fields.push(field);
    }
    Ok(Fields(fields))
}

pub(super) fn with_sequence(body: &[u8]) -> io::Result<(&[u8], Fields<'_>)> {
    let (sequence, payload) = body.split_at_checked(4).ok_or_else(invalid)?;
    Ok((sequence, fields(payload)?))
}

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid ArkHub frame")
}

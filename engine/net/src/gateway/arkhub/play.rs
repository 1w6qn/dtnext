mod capture;
mod creatures;
mod duel;
mod shop;

pub(super) use capture::{encounter_packet, walk_for_encounter};
pub(super) use creatures::{creature_brief, creature_change, creature_data, discovered, write_squads};
pub(super) use duel::{joined_packet, poll_duel, resume_duel, table_duel};

use serde_json::{json, Value};
use std::io;
use std::time::Instant;

use super::messages::*;
use super::scene::int_pair;
use super::wire::{Frame, ProtoBuilder};
use super::{
    code_body, command, error_packet, fields, packet, sequenced, with_sequence, Context, Fields,
    Packet, Session, OK,
};

const CREATURE_GONE: u64 = 201;

#[derive(Clone, Default)]
pub(super) struct PlayState {
    capture_id: Option<String>,
    walk_distance: f32,
    next_encounter: Option<Instant>,
    offered_creature: Option<u64>,
    duel: Option<duel::Duel>,
    pub(super) multiplayer_mode: Option<u64>,
    pub(super) multiplayer_id: Option<u64>,
    pub(super) multiplayer_revision: Option<(u64, u64)>,
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Option<Vec<Packet>>> {
    if frame.main_id != GAMEPLAY_MAIN_ID {
        return Ok(None);
    }
    let packets = match frame.sub_id {
        GET_CAPTURE_INFO_REQ | START_CAPTURE_REQ | END_CAPTURE_REQ => {
            capture::dispatch(session, context, frame).await?
        }
        GET_SHOP_INFO_REQ | BUY_ITEM_REQ | USE_ITEM_REQ => {
            shop::dispatch(session, context, frame).await?
        }
        DELETE_CREATURE_REQ
        | SET_CREATURE_LIKE_REQ
        | SET_FOLLOWING_CREATURE_REQ
        | SET_CREATURE_SQUAD_REQ => creatures::dispatch(session, context, frame).await?,
        JOIN_DUEL_REQ
        | START_DUEL_REQ
        | CANCEL_DUEL_REQ
        | LOADING_FINISH_REQ
        | ROUND_PREPARE_REQ
        | DUEL_ROUND_RESULT_REPORT_REQ
        | LEAVE_DUEL_REQ
        | UPLOAD_BATTLE_DATA_REQ => duel::dispatch(session, context, frame).await?,
        GET_ALL_CREATURE_EXCHANGE_INFO_REQ
        | PRESET_CREATURE_EXCHANGE_REQ
        | CREATE_CREATURE_EXCHANGE_REQ
        | ANSWER_CREATURE_EXCHANGE_REQ => {
            super::exchange::dispatch(session, context, frame).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(packets))
}

pub(super) fn result_code(result: Option<&Value>, fallback: u64) -> u64 {
    result
        .and_then(|value| value["code"].as_u64())
        .unwrap_or(fallback)
}

pub(super) fn number(row: &Value, key: &str) -> u64 {
    row[key].as_u64().unwrap_or_default()
}

pub(super) fn rows<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

pub(super) fn reward_items(body: &mut ProtoBuilder, field: u32, info: &Value) {
    for reward in rows(info, "rewards") {
        let item = int_pair(number(reward, "id"), number(reward, "count"));
        body.bytes(field, item.as_slice());
    }
}

impl Session {
    pub(super) fn mask_packet(&self) -> Packet {
        packet(SYNC_ALTER_DATA_NOTIFY, code_body(self.state_mask))
    }

    pub(super) fn settlement_alter(&self, result: &Value) -> Packet {
        player_alter(
            Some(self.state_mask),
            result["coin"].as_u64(),
            item_counts(result, "itemChanges"),
        )
    }
}

fn player_alter(
    mask: Option<u64>,
    coin: Option<u64>,
    items: impl IntoIterator<Item = (u64, u64)>,
) -> Packet {
    let mut body = ProtoBuilder::new();
    if let Some(mask) = mask {
        body.varint(1, mask);
    }
    let mut changes = ProtoBuilder::new();
    if let Some(coin) = coin {
        changes.varint(1, coin);
    }
    for (id, count) in items {
        if count == 0 {
            changes.varint(3, id);
        } else {
            changes.bytes(2, int_pair(id, count).as_slice());
        }
    }
    if !changes.as_slice().is_empty() {
        body.bytes(2, changes.as_slice());
    }
    packet(SYNC_ALTER_DATA_NOTIFY, body)
}

pub(super) fn item_counts<'a>(result: &'a Value, key: &str) -> impl Iterator<Item = (u64, u64)> + 'a {
    rows(result, key)
        .filter_map(|item| Some((item["itemId"].as_u64()?, item["count"].as_u64()?)))
}

fn lure_alter(result: &Value) -> Option<Packet> {
    let mut buffs = ProtoBuilder::new();
    if let Some(old) = result["removedLureId"].as_u64() {
        buffs.packed_varints(2, std::iter::once(old));
    }
    if result["activeLure"].is_object() {
        buffs.bytes(1, super::scene::lure_buff(&result["activeLure"]).as_slice());
    }
    if buffs.as_slice().is_empty() {
        return None;
    }
    let mut body = ProtoBuilder::new();
    body.bytes(3, buffs.as_slice());
    Some(packet(SYNC_ALTER_DATA_NOTIFY, body))
}

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;

mod dex;
mod hall;
mod invitation;
mod npc_pixel;
mod pixel;
mod progress;

pub use dex::{apply_exchange, prepare_exchange, DuelLineup};
pub use npc_pixel::grant_npc_duel_pixel;
pub use pixel::{
    pixel_public, pixel_publish_period, pixel_status, review_pixel_art, PIXEL_BYTES,
    PIXEL_PUBLISH_LIMIT,
};

pub const ACTIVITY_ID: &str = "act1arkhub";
pub const HUB: &[&str] = &["activity", "ARK_HUB", ACTIVITY_ID];
const PHASE_TWO: i64 = 1_787_040_000;
const COIN: &[&str] = &["activity", "ARK_HUB", ACTIVITY_ID, "coin"];
const SHOP_COIN: &[&str] = &["tshop", "shop_act1arkhub", "coin"];
const PRIVATE: &[&str] = &["dnExt", "arkhub"];

pub fn unit_id(uid: &str) -> u64 {
    let id = uid.parse::<u64>().unwrap_or_else(|_| dtnext_rules_core::random::fnv1a(&[uid.as_bytes()]));
    id | (1 << 40)
}

pub fn configuration(package: &Package) -> Option<dtnext_data::Record<'_>> {
    package.activity_data()?.dict_record("TypeActArkHubData", ACTIVITY_ID)
}

fn initialize(state: &mut PlayerState) -> RuleResult {
    let coin = state
        .get_i64(COIN)
        .or_else(|| state.get_i64(SHOP_COIN))
        .unwrap_or_default();
    if state.get(HUB).is_none() {
        let secretary = state.get(&["status", "secretary"]).unwrap_or(json!(""));
        let skin = state
            .get(&["status", "secretarySkinId"])
            .unwrap_or(json!(""));
        let special = state
            .get(&["status", "secretarySkinSp"])
            .unwrap_or(json!(false));
        write(
            state,
            HUB,
            json!({
                "coin": coin, "secretary": secretary, "secretarySkinId": skin,
                "secretarySkinSp": special, "protectTs": -1, "squads": [],
                "globalBan": false, "reviewedPixelArts": {}
            }),
        )?;
    }
    if state.get_i64(COIN).is_none() {
        state.set_i64(COIN, coin)?;
    }
    if state.get(&["tshop", "shop_act1arkhub"]).is_none() {
        state.set_value(
            &["tshop", "shop_act1arkhub"],
            json!({"coin": coin, "info": [], "progressInfo": {}}),
        )?;
    } else if state.get_i64(SHOP_COIN).is_none() {
        state.set_i64(SHOP_COIN, coin)?;
    }
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    if matches!(
        action,
        "enterHall" | "profile" | "syncInfo" | "reservePrivateRoom"
    ) {
        hall::check_entry(state, package, now, action == "syncInfo")?;
    }
    initialize(state)?;
    let art = || pixel::Artwork::from_request(args, now);
    let response = match action {
        "syncInfo" | "enterHall" | "getFriendUidList" | "getPixelArt" => json!({}),
        "reservePrivateRoom" => return hall::reserve(state, now),
        "profile" => hall::profile(state, package, now, args)?,
        "setSecretary" => hall::set_secretary(state, package, args)?,
        "setSquad" => hall::set_squad(state, package, args)?,
        "report" => hall::report(state, now, args)?,
        "refreshHallInvites" | "receiveHallInvite" | "processHallInvite" | "joinInvitedHall" => {
            invitation::execute(state, package, now, action, args)?
        }
        "recordExchangeRequest" => {
            let path = private("creatureExchanged");
            let count = state.get_i64_or_zero(&path);
            state.set_i64(&path, count.saturating_add(1))?;
            json!({})
        }
        "advanceGuide" => hall::advance_guide(state, args)?,
        "updateSettings" => hall::update_settings(state, args)?,
        "pixelCreator" => pixel::creator(state),
        "pixelSettings" => pixel::settings(state, now),
        "savePixelArt" => art()?.save(state)?,
        "publishPixelArt" => art()?.publish(state)?,
        "deletePixelArt" => art()?.delete(state)?,
        "collectPixelArt" => art()?.collect(state)?,
        "recordPixelCollector" => art()?.record_collector(state)?,
        "deletePixelArtCollection" => art()?.remove_collection(state)?,
        "setPixelArtAlbumDisplay"
        | "setPixelArtDisplay"
        | "setPixelArtNicknameVisible"
        | "setPixelArtShowDisplay" => art()?.select(state, action)?,
        _ => dex::execute(state, package, now, action, args)?,
    };
    progress::refresh(state, package, now)?;
    Ok(response)
}

fn hub(key: &str) -> [&str; 4] {
    [HUB[0], HUB[1], HUB[2], key]
}

fn private(key: &str) -> [&str; 3] {
    [PRIVATE[0], PRIVATE[1], key]
}

fn text<'a>(args: &'a Value, key: &str) -> RuleResult<&'a str> {
    args[key].as_str().ok_or_else(invalid)
}

fn write(state: &mut PlayerState, path: &[&str], value: Value) -> RuleResult {
    state.set_value(path, value).map(|_| ()).map_err(internal)
}

fn invalid() -> RuleError {
    RuleError::bad_request("奇象巡展请求参数无效")
}

fn internal(error: impl std::fmt::Display) -> RuleError {
    RuleError::internal(error.to_string())
}

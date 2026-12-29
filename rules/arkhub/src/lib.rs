use dtnext_rules_core::activity::wallet::{ActivityMirror, ActivityWallet, WalletInit};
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
const WALLET: ActivityWallet<'static> = ActivityWallet {
    shop: "shop_act1arkhub",
    token: "act1arkhub_token_seal",
    activity_coin: ["activity", "ARK_HUB", ACTIVITY_ID, "coin"],
    mirror: ActivityMirror::Always,
    init: WalletInit::RepairNulls,
    invalid_balance: "巡展纪念章余额无效",
};
const PRIVATE: &[&str] = &["dnExt", "arkhub"];

pub fn unit_id(uid: &str) -> u64 {
    let id = uid.parse::<u64>().unwrap_or_else(|_| dtnext_rules_core::random::fnv1a(&[uid.as_bytes()]));
    id | (1 << 40)
}

pub fn configuration(package: &Package) -> Option<dtnext_data::Record<'_>> {
    package.activity_data()?.dict_record("TypeActArkHubData", ACTIVITY_ID)
}

pub fn grant_currency(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    if reward.id != WALLET.token {
        return Ok(false);
    }
    initialize(state, reward.count)?;
    Ok(true)
}

fn initialize(state: &mut PlayerState, added: i64) -> RuleResult {
    if state.object_row(HUB).is_none_or(|hub| hub.is_null()) {
        state.set_if_missing_or_null(&HUB[..2], || json!({}))?;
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
                "secretary": secretary, "secretarySkinId": skin,
                "secretarySkinSp": special, "protectTs": -1, "squads": [],
                "globalBan": false, "reviewedPixelArts": {}
            }),
        )?;
    }
    let coin = state.get_i64(&WALLET.activity_coin);
    let shop = state.get_i64(&["tshop", WALLET.shop, "coin"]);
    // 巡展任务过去同时写背包和活动余额，已兑换的纪念章不能从背包再次入账。
    if (coin.is_some() || shop.is_some()) && state.inventory_count(WALLET.token) > 0 {
        state.inventory_remove_with_delta(WALLET.token)?;
    }
    if added != 0 || coin.is_none() || coin != shop {
        WALLET.credit(state, added)?;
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
            | "setSecretary" | "setSquad" | "advanceGuide"
            | "prepareCapture" | "prepareGuideCapture" | "startCapture" | "joinDuel"
            | "claimDailySupply" | "claimGuideReward" | "buyItem" | "useItem"
            | "recordExchangeRequest" | "presetCreatureExchange"
            | "publishPixelArt" | "collectPixelArt" | "savePixelArt"
    ) {
        hall::check_entry(state, package, now, action == "syncInfo")?;
    }
    initialize(state, 0)?;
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

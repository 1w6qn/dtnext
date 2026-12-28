use super::actor::{feature_flags, task};
use super::*;

impl SceneState {
    pub(super) fn set_outlook(&mut self, uid: &str, profile: &Value) {
        self.brief = player_brief(uid, profile).into_bytes();
        self.avatar = avatar(&profile["hub"]).into_bytes();
    }
}

fn write_outlook(body: &mut ProtoBuilder, first: u32, hub: &Value) {
    put_text(body, first, &hub["secretary"]);
    put_text(body, first + 1, &hub["secretarySkinId"]);
    body.varint(first + 2, flag(&hub["secretarySkinSp"]));
}

fn avatar(hub: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.string(1, "ICON").string(2, "avatar_dyn_04");
    write_outlook(&mut body, 3, hub);
    body
}

fn player_brief(uid: &str, profile: &Value) -> ProtoBuilder {
    let hub = &profile["hub"];
    let mut brief = ProtoBuilder::new();
    brief.string(1, uid);
    put_text(&mut brief, 2, &profile["nickname"]);
    put_text(&mut brief, 3, &profile["nickNumber"]);
    brief
        .varint(4, profile["level"].as_u64().unwrap_or(1))
        .varint(5, 1);
    write_outlook(&mut brief, 6, hub);
    brief
}

pub(super) fn card(uid: &str, profile: &Value) -> ProtoBuilder {
    let mut name = ProtoBuilder::new();
    name.string(1, uid);
    put_text(&mut name, 3, &profile["nickname"]);
    put_text(&mut name, 4, &profile["nickNumber"]);
    name.bytes(11, avatar(&profile["hub"]).as_slice());
    let mut card = ProtoBuilder::new();
    card.bytes(1, name.as_slice());
    let dex = &profile["dex"];
    let mut creatures = ProtoBuilder::new();
    put_number(&mut creatures, 1, &dex["creatureCollected"]);
    for row in play::rows(dex, "creatures") {
        if row["uniqueId"] == dex["followingCreatureUniqueId"] {
            creatures.bytes(2, play::creature_brief(row).as_slice());
        }
        if row["uniqueId"] == dex["trade"]["giving"] {
            let mut trade = ProtoBuilder::new();
            put_number(&mut trade, 1, &dex["trade"]["wanting"]);
            trade.bytes(2, play::creature_brief(row).as_slice());
            creatures.bytes(3, trade.as_slice());
        }
    }
    card.bytes(2, creatures.as_slice());
    for (id, value) in player_settings(&profile["local"]["settings"]) {
        card.bytes(3, int_pair(id, value).as_slice());
    }
    card
}

pub(super) fn scene_hello(
    uid: &str,
    map: i32,
    scene: &SceneState,
    profile: &Value,
    now: i64,
) -> ProtoBuilder {
    let room = &scene.room;
    let mut hall = ProtoBuilder::new();
    hall.varint(1, u64::from(room.id))
        .varint(2, signed(map))
        .varint(3, 200)
        .varint(4, u64::from(room.line))
        .varint(5, 1)
        .varint(6, 200);
    if !room.owner.is_empty() {
        let mut options = ProtoBuilder::new();
        options
            .string(1, &room.code)
            .varint(2, u64::from(room.owner == uid))
            .string(3, &room.owner)
            .string(4, &room.owner_name);
        hall.bytes(7, options.as_slice());
    }

    let mut player = ProtoBuilder::new();
    player.bytes(1, &scene.brief).bytes(2, &scene.avatar);
    player_documents(&mut player, Layout::Enter, profile, &scene.guide_flags, &scene.pixel, now);
    let mut location = code_body(unit_id(uid));
    location.bytes(2, vector(scene.position).as_slice());
    let mut result = ProtoBuilder::new();
    result
        .bytes(1, hall.as_slice())
        .bytes(2, player.as_slice())
        .bytes(3, location.as_slice());
    result
}

pub(super) enum Layout {
    Enter,
    Reconnect,
}

pub(super) fn player_documents(
    body: &mut ProtoBuilder,
    layout: Layout,
    profile: &Value,
    guide: &BTreeMap<String, u64>,
    display: &pixel::Display,
    now: i64,
) {
    let [task_id, attr_id, creature_id, item_id, pixel_id, buff_id, feature_id] = match layout {
        Layout::Enter => [3, 4, 5, 6, 7, 8, 9],
        Layout::Reconnect => [2, 3, 4, 5, 6, 7, 8],
    };
    let hub = &profile["hub"];
    let local = &profile["local"];
    let dex = &profile["dex"];
    let mut tasks = ProtoBuilder::new();
    for (key, &value) in guide {
        tasks.bytes(1, task(key, value).as_slice());
    }
    put_number(&mut tasks, 2, &dex["dailyTaskTs"]);
    put_number(&mut tasks, 3, &hub["pixelArtBanUntil"]);

    let attrs = attributes(hub, &local["settings"]);
    let items = item_doc(dex);
    let features = unlocked_features(guide);

    let mut buffs = ProtoBuilder::new();
    if dex["activeLure"]["uses"]
        .as_u64()
        .is_some_and(|uses| uses > 0)
    {
        buffs.bytes(1, lure_buff(&dex["activeLure"]).as_slice());
    }

    body.bytes(task_id, tasks.as_slice())
        .bytes(attr_id, attrs.as_slice())
        .bytes(creature_id, creature_doc(dex).as_slice())
        .bytes(item_id, items.as_slice())
        .bytes(pixel_id, pixel::document(profile, display, now).as_slice())
        .bytes(buff_id, buffs.as_slice())
        .bytes(feature_id, features.as_slice());
}

fn player_settings(settings: &Value) -> impl Iterator<Item = (u64, u64)> + '_ {
    settings.as_object().into_iter().flatten().filter_map(|(key, value)| {
        Some((u64::from(key.parse::<u32>().ok()?), value.as_i64()? as u64))
    })
}

fn attributes(hub: &Value, settings: &Value) -> ProtoBuilder {
    let mut attrs = ProtoBuilder::new();
    for (id, default) in [(4, 1), (5, 1), (9, flag(&hub["globalBan"]))] {
        let key = id.to_string();
        let value = settings[key.as_str()]
            .as_i64()
            .map_or(default, |value| value as u64);
        attrs.bytes(1, int_pair(id, value).as_slice());
    }
    for (id, value) in player_settings(settings) {
        if !matches!(id, 4 | 5 | 9) {
            attrs.bytes(1, int_pair(id, value).as_slice());
        }
    }
    attrs
}

fn item_doc(dex: &Value) -> ProtoBuilder {
    let mut items = code_body(dex["coin"].as_u64().unwrap_or_default());
    for (id, count) in play::item_counts(dex, "items") {
        items.bytes(2, int_pair(id, count).as_slice());
    }
    items
}

fn unlocked_features(guide: &BTreeMap<String, u64>) -> ProtoBuilder {
    let dex_open = guide
        .get("capture_catch_guide_02")
        .copied()
        .unwrap_or_default()
        >= 2;
    let mut features = feature_flags([4, 5, 6, 8], dex_open);
    let pixel_open = guide
        .get("pixel_unlock_system")
        .copied()
        .unwrap_or_default()
        > 0;
    features.bytes(1, int_pair(7, u64::from(pixel_open)).as_slice());
    features
}

fn creature_doc(dex: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for row in play::rows(dex, "creatures") {
        let Some(id) = row["uniqueId"].as_u64() else {
            continue;
        };
        let mut creature = code_body(id);
        put_number(&mut creature, 2, &row["templateId"]);
        put_number(&mut creature, 3, &row["persona"]);
        creature.varint(4, flag(&row["liked"]));
        put_number(&mut creature, 5, &row["gainTime"]);
        put_text(
            &mut creature,
            6,
            row.get("source").unwrap_or(&row["sourceUid"]),
        );
        body.bytes(1, creature.as_slice());
    }
    for species in play::rows(dex, "collection") {
        let Some(template) = species["templateId"].as_u64() else {
            continue;
        };
        for persona in play::rows(species, "personas").filter_map(Value::as_u64) {
            body.bytes(2, play::discovered(template, persona).as_slice());
        }
    }
    play::write_squads(&mut body, dex, true);
    put_number(&mut body, 4, &dex["followingCreatureUniqueId"]);
    put_number(&mut body, 5, &dex["trade"]["wanting"]);
    put_number(&mut body, 6, &dex["trade"]["giving"]);
    body
}

fn put_number(body: &mut ProtoBuilder, field: u32, value: &Value) {
    if let Some(value) = value.as_u64().or_else(|| value.as_i64().map(|n| n as u64)) {
        body.varint(field, value);
    }
}

fn put_text(body: &mut ProtoBuilder, field: u32, value: &Value) {
    if let Some(value) = value.as_str() {
        body.string(field, value);
    }
}

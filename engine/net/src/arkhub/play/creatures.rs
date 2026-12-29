use super::*;

pub(in super::super) fn creature_brief(row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, number(row, "uniqueId"))
        .varint(2, number(row, "templateId"))
        .varint(3, number(row, "persona"));
    body
}

pub(in super::super) fn creature_data(row: &Value) -> ProtoBuilder {
    let mut body = creature_brief(row);
    body.varint(4, u64::from(row["liked"] == true));
    if let Some(gain_time) = row["gainTime"].as_u64() {
        body.varint(5, gain_time);
    }
    if let Some(source) = row["source"].as_str().filter(|name| !name.is_empty()) {
        body.string(6, source);
    }
    body
}

pub(in super::super) fn discovered(row: &Value) -> ProtoBuilder {
    let mut collection = int_pair(number(row, "templateId"), number(row, "persona"));
    collection.varint(3, number(row, "caughtCount"));
    collection
}

pub(in super::super) fn write_squads(body: &mut ProtoBuilder, data: &Value, snapshot: bool) {
    for squad in rows(data, "squads") {
        let mut entry = code_body(number(squad, "squadIdx"));
        for slot in rows(squad, "slot") {
            let index = slot["slotIdx"].as_u64();
            let creature = slot["creatureUniqueId"].as_u64();
            // 快照略过缺字段的槽位，增量用零值清空。
            if snapshot && (index.is_none() || creature.is_none()) {
                continue;
            }
            entry.bytes(
                2,
                int_pair(index.unwrap_or_default(), creature.unwrap_or_default()).as_slice(),
            );
        }
        body.bytes(if snapshot { 3 } else { 4 }, entry.as_slice());
    }
}

fn read_squads(request: &Fields<'_>) -> io::Result<Vec<Value>> {
    let mut squads = Vec::new();
    for squad in request.messages(1) {
        let squad = fields(squad)?;
        let mut slots = Vec::new();
        for slot in squad.messages(2) {
            let slot = fields(slot)?;
            slots.push(json!({
                "slotIdx": slot.num(1).unwrap_or_default() as i32,
                "creatureUniqueId": slot.num(2).unwrap_or_default(),
            }));
        }
        squads.push(json!({"squadIdx": squad.num(1).unwrap_or_default() as i32, "slot": slots}));
    }
    Ok(squads)
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let request = fields(&frame.body)?;
    let unique_id = request.num(1).unwrap_or_default();
    let (action, args) = match frame.sub_id {
        DELETE_CREATURE_REQ => ("deleteCreature", json!({"uniqueIds": request.numbers(1)?})),
        SET_CREATURE_LIKE_REQ => (
            "setCreatureLike",
            json!({
                "uniqueId": unique_id, "liked": request.num(2).unwrap_or_default() != 0,
            }),
        ),
        SET_FOLLOWING_CREATURE_REQ => ("setFollowingCreature", json!({"uniqueId": unique_id})),
        SET_CREATURE_SQUAD_REQ => (
            "setCreatureSquad",
            json!({"squads": read_squads(&request)?}),
        ),
        _ => unreachable!(),
    };
    let result = command(context, &session.uid, action, args).await;
    let code = result_code(result.as_ref(), CREATURE_GONE);
    let Some(result) = result.as_ref().filter(|_| code == OK) else {
        return Ok(vec![error_packet(code)]);
    };
    if let Some(template) = result["followingCreatureTemplateId"].as_u64() {
        session.scene.following_template = template;
    }
    let body = creature_change(result);
    Ok(if body.as_slice().is_empty() {
        Vec::new()
    } else {
        vec![packet(CREATURE_ALTER_NOTIFY, body)]
    })
}

pub(in super::super) fn creature_change(result: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for creature in rows(result, "alteredCreatures") {
        body.bytes(1, creature_data(creature).as_slice());
    }
    for id in rows(result, "deletedCreatureIds").filter_map(Value::as_u64) {
        body.varint(2, id);
    }
    for species in rows(result, "alteredCollections") {
        body.bytes(3, discovered(species).as_slice());
    }
    write_squads(&mut body, result, false);
    if let Some(id) = result["followingCreatureUniqueId"].as_u64() {
        body.varint(5, id);
    }
    if let Some(trade) = result.get("trade") {
        body.varint(6, number(trade, "wanting"))
            .varint(7, number(trade, "giving"));
    }
    body
}

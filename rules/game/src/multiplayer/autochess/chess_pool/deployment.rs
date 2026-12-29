use super::assist::assist_row;
use super::squad::{context, diy_slot, refresh};
use super::*;

pub(super) fn deploy(
    package: &Package,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    slot: &mut Value,
    request: &Value,
) -> RuleResult {
    let index = request.field_i64("skillIndex").or_bad_request("invalid skillIndex")?;
    let equip = match request.get("currentEquip") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid currentEquip")),
    };
    if slot.field_i64("type") == Some(BACK_UP) || !text(slot, "diyBackupChessId").is_empty() {
        if slot.field_i64("skillIndex") != Some(index) || text(slot, "currentEquip") != equip {
            return Err(RuleError::bad_request("backup deployment is fixed"));
        }
        // These values came from the validated original backup, not the
        // DIY destination's generic growth or the borrower's inventory.
        return Ok(());
    }
    RuleError::reject_if(
        !skill_allowed(package, season, chess_id, slot, index)
            || !equip_allowed(package, slot, equip, owned),
        "unavailable AutoChess skill or equipment",
    )?;
    slot["skillIndex"] = json!(index);
    slot["currentEquip"] = json!(equip);
    Ok(())
}

pub(super) fn remove_slot(state: &mut PlayerState, activity: &str, chess_id: &str) -> RuleResult {
    // modified is deep-merged by the client: absent map entries are not deletions.
    state.remove_value_with_delta(&super::super::season::state_path(activity, &["chessSquad", chess_id]))?;
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    RuleError::reject_if(
        super::super::simulation::has_current_solo(state, data, act_id, version)?,
        "请先结束个人模拟再调整卫戍棋池",
    )?;
    let (season, mut squad) = context(state, data, act_id, version)?;
    let owned = roster(state)?;
    refresh(package, data, season, &mut squad, &owned, None)?;
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    match action {
        "setChessPoolDeploy" => {
            let requests = args.field_object("chessPool").or_bad_request("invalid chessPool")?;
            for (chess_id, request) in requests {
                let row = rows
                    .get(chess_id)
                    .filter(|row| row.field_bool("isHidden") != Some(true))
                    .or_bad_request("unknown chess slot")?;
                if chess_type(package, row)? == "DIY" && !squad.contains_key(chess_id) {
                    return Err(RuleError::bad_request("unassigned DIY slot"));
                }
                let slot = squad.get_mut(chess_id).or_bad_request("missing chess slot")?;
                deploy(package, season, &owned, chess_id, slot, request)?;
            }
        }
        "setChessPoolDiyChar" => {
            let requests = args.field_object("diyChessPool").or_bad_request("invalid diyChessPool")?;
            let allowed = season
                .field_object("diyChessDict").or_internal("missing DIY rarity catalogue")?;
            for (chess_id, request) in requests {
                let slot = diy_slot(package, data, season, &owned, chess_id, request, squad.get(chess_id), false)?;
                squad.insert(chess_id.clone(), slot);
            }
            let mut seen = BTreeSet::new();
            for (chess_id, slot) in &squad {
                if allowed.contains_key(chess_id)
                    && !text(slot, "charId").is_empty()
                    && !seen.insert((
                        rows.get(chess_id)
                            .and_then(|row| row.field_i64("chessLevel")),
                        text(slot, "charId"),
                    ))
                {
                    return Err(RuleError::bad_request("duplicate DIY character in tier"));
                }
            }
        }
        "removeChessPoolChar" => {
            let chess_id = text(args, "chessId");
            let row = rows.get(chess_id).or_bad_request("unknown chess slot")?;
            if chess_type(package, row)? == "DIY" {
                remove_slot(state, act_id, chess_id)?;
                squad.remove(chess_id);
            } else if matches!(squad.get(chess_id).and_then(|slot| slot.field_i64("type")), Some(ASSIST | BACK_UP)) {
                squad.insert(
                    chess_id.to_string(),
                    fixed_slot(package, data, season, &owned, chess_id, row, None)?,
                );
            } else {
                return Err(RuleError::bad_request("fixed chess slot cannot be removed"));
            }
        }
        "setChessPoolAssist" => {
            let chess_id = text(args, "assistChessId");
            let uid = text(args, "assistUid");
            let row = assist_row(package, rows, chess_id)?;
            let candidate = &args["candidate"];
            let slot = &candidate["slot"];
            if uid.is_empty()
                || text(&slot["assistInfo"], "uid") != uid
                || text(candidate, "version") != version
                || text(candidate, "contentHash") != data.content_hash
                || slot.field_i64("type") != Some(ASSIST)
                || text(slot, "chessId") != chess_id
                || text(slot, "charId") != text(row, "charId")
                || text(slot, "tmplId") != text(row, "tmplId")
                || !skill_allowed(package, season, chess_id, slot, slot.field_i64("skillIndex").unwrap_or(-1))
                || !equip_allowed(package, slot, text(slot, "currentEquip"), &owned)
            {
                return Err(RuleError::bad_request("助战干员不可用"));
            }
            let occupied = squad.get(chess_id).and_then(|slot| slot.field_i64("type"));
            RuleError::reject_if(!matches!(occupied, Some(BACK_UP | ASSIST)), "已有干员的棋位不可借用助战")?;
            let borrow_count = season["constData"].field_i64("borrowCount")
                .and_then(|count| usize::try_from(count).ok()).or_internal("卫戍协议助战上限配置无效")?;
            check_borrow_limit(&squad, occupied, borrow_count)?;
            let mut updated = slot_value(None, chess_id, ASSIST, "", "");
            let fields = updated.as_object_mut().expect("valid squad slot");
            fields.extend(squad[chess_id].as_object().expect("occupied squad slot").clone());
            fields.extend(slot.as_object().expect("validated assist snapshot").clone());
            squad.insert(chess_id.to_owned(), updated);
        }
        _ => {
            return Err(RuleError::bad_request(
                "unknown AutoChess chess-pool action",
            ))
        }
    }
    state.set_value(
        &super::super::season::state_path(act_id, &["chessSquad"]),
        Value::Object(squad),
    )?;
    Ok(json!({}))
}

use super::deployment::{deploy, remove_slot};
use super::*;

pub(super) fn context<'a>(
    state: &mut PlayerState,
    data: &'a AutoChessData,
    act_id: &str,
    version: &str,
) -> RuleResult<(&'a Value, Squad)> {
    let season = data.season(act_id, version).or_bad_request("unknown AutoChess season")?;
    let current = state
        .get(&super::super::season::state_path(act_id, &["chessSquad"]))
        .unwrap_or_else(|| json!({}));
    let Value::Object(squad) = current else {
        return Err(RuleError::internal("invalid AutoChess chess squad"));
    };
    Ok((season, squad))
}

pub(super) fn diy_slot(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    request: &Value,
    previous: Option<&Value>,
    reconcile: bool,
) -> RuleResult<Value> {
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    let allowed = season.field_object("diyChessDict").or_internal("missing DIY rarity catalogue")?;
    let rarity = allowed.get(chess_id).and_then(diy_rarity).or_bad_request("unknown DIY slot")?;
    let row = rows
        .get(chess_id)
        .filter(|row| row.field_bool("isHidden") != Some(true))
        .or_bad_request("unknown DIY chess")?;
    RuleError::reject_if(chess_type(package, row)? != "DIY", "slot is not DIY")?;
    let char_id = text(request, "diyChar");
    let fixed = rows.values().any(|row| {
        row.field_bool("isHidden") != Some(true) && text(row, "charId") == char_id
    });
    RuleError::reject_if(char_id.is_empty() || fixed, "invalid DIY character")?;
    let original = match request.get("origChessId") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid origChessId")),
    };
    let system = season["constData"]["systemCustomChar"].array_items().any(|value| value == char_id);
    let mut slot = slot_value(previous, chess_id, DIY, char_id, "");
    slot["diyBackupChessId"] = json!(original);
    if system {
        let backup = rows
            .get(original)
            .filter(|backup| {
                text(backup, "backupCharId") == char_id
                    && backup.field_i64("chessLevel") == row.field_i64("chessLevel")
            }).or_bad_request("invalid DIY backup origin")?;
        slot["tmplId"] = json!(text(backup, "backupTmplId"));
        slot["skillIndex"] = json!(backup.field_i64("backupCharSkillIndex")
            .or_internal("missing backup skill")?);
        slot["currentEquip"] = json!(text(backup, "backupCharUniEquipId"));
        slot["potentialRank"] = json!(backup.field_i64("backupCharPotRank").unwrap_or(0));
        if !reconcile {
            deploy(package, season, owned, chess_id, &mut slot, request)?;
        }
    } else {
        let character = owned.get(char_id).or_bad_request("DIY character is not owned")?;
        let definition = definition(package, char_id, "").or_bad_request("unknown DIY character")?;
        if definition.i64("Rarity") != Some(rarity) || !original.is_empty() {
            return Err(RuleError::bad_request("invalid DIY rarity or origin"));
        }
        let current = profile(character, "").or_internal("invalid character profile")?;
        populate_profile(&mut slot, &data.shared["cultivateEffectList"], character, current,
            character["potentialRank"].i64_or_zero())?;
        let mut request = request.clone();
        if reconcile {
            let index = request.field_i64("skillIndex").unwrap_or(-1);
            if !skill_allowed(package, season, chess_id, &slot, index) {
                request["skillIndex"] = json!(row.field_i64("defaultSkillIndex")
                    .or_internal("missing DIY default skill")?);
            }
            if !equip_allowed(package, &slot, text(&request, "currentEquip"), owned) {
                request["currentEquip"] = json!("");
            }
        }
        deploy(package, season, owned, chess_id, &mut slot, &request)?;
    }
    Ok(slot)
}

struct DefaultSquad {
    data: Weak<AutoChessData>,
    version: String,
    slots: Squad,
}

#[derive(Default)]
struct DefaultSquads(RwLock<BTreeMap<String, Arc<DefaultSquad>>>);

fn default_squad(
    package: &Package,
    data: &Arc<AutoChessData>,
    activity: &str,
    version: &str,
) -> Option<Arc<DefaultSquad>> {
    let cache = package.cached_projection(DefaultSquads::default);
    if let Some(last) = cache.0.read().ok()?.get(activity) {
        if last.data.as_ptr() == Arc::as_ptr(data) && last.version == version {
            return Some(Arc::clone(last));
        }
    }
    // 仅用目录和空名册生成，不把玩家的编队、助战或装备选择带入共享数据。
    let season = data.season(activity, version)?;
    let mut slots = Squad::new();
    refresh(package, data, season, &mut slots, &Roster::new(), None).ok()?;
    let defaults = Arc::new(DefaultSquad {
        data: Arc::downgrade(data),
        version: version.to_owned(),
        slots,
    });
    cache.0.write().ok()?.insert(activity.to_owned(), Arc::clone(&defaults));
    Some(defaults)
}

pub(super) fn refresh(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    squad: &mut Squad,
    owned: &Roster,
    defaults: Option<&Squad>,
) -> RuleResult<(Vec<String>, Vec<String>)> {
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    let mut changed = Vec::new();
    let mut diy_changed = Vec::new();
    let mut keys: Vec<_> = rows.keys().collect();
    keys.sort();
    for chess_id in keys {
        let row = &rows[chess_id];
        if row.field_bool("isHidden") == Some(true) {
            continue;
        }
        let previous = squad.get(chess_id);
        let (slot, updates) = if chess_type(package, row)? == "DIY" {
            let Some(previous) = previous else { continue };
            RuleError::internal_if(!previous.is_object(), "invalid DIY squad slot")?;
            if text(previous, "charId").is_empty() {
                continue;
            }
            let request = json!({
                "diyChar": text(previous, "charId"),
                "origChessId": text(previous, "diyBackupChessId"),
                "skillIndex": previous.field_i64("skillIndex"),
                "currentEquip": text(previous, "currentEquip"),
            });
            let updated = match diy_slot(package, data, season, owned, chess_id, &request, Some(previous), true) {
                Ok(slot) => slot,
                Err(RuleError::BadRequest(_)) => clear_diy(previous, chess_id),
                Err(error) => return Err(error),
            };
            (updated, &mut diy_changed)
        } else {
            let cached = defaults.and_then(|slots| slots.get(chess_id))
                .filter(|_| !owned.contains_key(text(row, "charId")));
            let fixed = match (cached, previous) {
                (Some(default), None) => default.clone(),
                (Some(default), Some(old)) if old == default => continue,
                _ => fixed_slot(package, data, season, owned, chess_id, row, previous)?,
            };
            (fixed, &mut changed)
        };
        if previous != Some(&slot) {
            squad.insert(chess_id.clone(), slot);
            updates.push(chess_id.clone());
        }
    }
    Ok((changed, diy_changed))
}

pub fn sync(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
) -> RuleResult<(Vec<String>, Vec<String>)> {
    sync_inner(state, package, data, act_id, version, None)
}

pub(in super::super) fn sync_account(
    state: &mut PlayerState,
    package: &Package,
    data: &Arc<AutoChessData>,
    act_id: &str,
    version: &str,
) -> RuleResult<(Vec<String>, Vec<String>)> {
    let defaults = default_squad(package, data, act_id, version);
    sync_inner(state, package, data, act_id, version, defaults.as_ref().map(|d| &d.slots))
}

fn sync_inner(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
    defaults: Option<&Squad>,
) -> RuleResult<(Vec<String>, Vec<String>)> {
    let (season, mut squad) = context(state, data, act_id, version)?;
    let rows = season.field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    // 版本切换可能下架棋位或将其改为策略专属。旧位不能占用助战名额或进入新对局。
    let retired: Vec<_> = squad.keys()
        .filter(|id| rows.get(*id).is_none_or(|row| row["isHidden"] == true))
        .cloned()
        .collect();
    for id in retired {
        remove_slot(state, act_id, &id)?;
        squad.remove(&id);
    }
    let candidates: HashSet<_> = rows.values()
        .chain(squad.values())
        .filter_map(|row| row.get("charId")?.as_str())
        .collect();
    let owned = select_roster(state, |id| candidates.contains(id))?;
    let changes = refresh(package, data, season, &mut squad, &owned, defaults)?;
    // refresh 只在这两组槽位变化时改写阵容。空阵容仍需在首次同步时建档。
    if squad.is_empty() || !changes.0.is_empty() || !changes.1.is_empty() {
        state.set_value(
            &super::super::season::state_path(act_id, &["chessSquad"]),
            Value::Object(squad),
        )?;
    }
    Ok(changes)
}

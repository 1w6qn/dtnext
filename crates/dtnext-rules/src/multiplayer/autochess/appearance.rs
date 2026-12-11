use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::data::AutoChessData;
use crate::RuleError;

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    if !matches!(action, "chooseSkin" | "chooseSkinVoice") {
        return Err(RuleError::bad_request(
            "unknown AutoChess appearance action",
        ));
    }
    let skin_id = args
        .get("skinId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request("invalid skinId"))?;
    let skins = data
        .shared
        .get("skinDataDict")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess skin catalogue"))?;
    let skin = skins
        .get(skin_id)
        .filter(|skin| skin.is_object())
        .ok_or_else(|| RuleError::bad_request("unknown AutoChess skin"))?;
    let starts = skin
        .get("skinStartTime")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("missing AutoChess skin start time"))?;
    if now < starts {
        return Err(RuleError::bad_request(
            "AutoChess skin is not available yet",
        ));
    }
    let default_skin = data
        .shared
        .pointer("/skinConsts/defaultAutoChessSkinId")
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::internal("missing default AutoChess skin"))?;
    let mut owned = match state.get(&["autochessPerm", "skins", skin_id]) {
        Some(value) if value.is_object() => value,
        None if skin_id == default_skin => json!({"unlockTs": 0, "voiceLan": 0}),
        _ => return Err(RuleError::bad_request("AutoChess skin is not owned")),
    };
    let unlock_ts = owned
        .get("unlockTs")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("invalid AutoChess skin ownership"))?;
    if unlock_ts < 0 || unlock_ts > now {
        return Err(RuleError::bad_request("AutoChess skin is not unlocked"));
    }
    if action == "chooseSkin" {
        state.set_value(&["autochessPerm", "skinSelect"], json!(skin_id))?;
        return Ok(json!({}));
    }
    let language = args
        .get("voiceLan")
        .and_then(|wire| {
            wire.as_i64().or_else(|| {
                let name = wire.as_str()?;
                // Numeric strings were accepted by the previous request decoder.
                name.parse().ok().or_else(|| theme_voice_id(package, skin_id, name))
            })
        })
        .ok_or_else(|| RuleError::bad_request("invalid voiceLan"))?;
    let language_name = package
        .enum_name("enum__Torappu_VoiceLangType", language)
        .ok_or_else(|| RuleError::bad_request("unknown AutoChess voice language"))?;
    let pack = skin
        .get("voicePackType")
        .ok_or_else(|| RuleError::internal("missing AutoChess voice pack type"))?;
    let pack_name = pack
        .as_str()
        .or_else(|| package.enum_name("enum__Torappu_AutoChessSkinVoicePackType", pack.as_i64()?))
        .ok_or_else(|| RuleError::internal("invalid AutoChess voice pack type"))?;
    if !matches!(pack_name, "NONE" | "SINGLE" | "MULTI") {
        return Err(RuleError::internal("unknown AutoChess voice pack type"));
    }
    // Theme voice languages are indexed by skinId, independently of its operator or trap.
    if language_name != "NONE"
        && (pack_name == "NONE"
            || !crate::home::npc_voice_available(package, skin_id, language_name))
    {
        return Err(RuleError::bad_request(
            "AutoChess skin does not provide this voice language",
        ));
    }
    owned["voiceLan"] = json!(language);
    state.set_value(&["autochessPerm", "skins", skin_id], owned)?;
    Ok(json!({}))
}

/// Resolve names only from the selected theme's actual configured voice set.
fn theme_voice_id(package: &Package, skin_id: &str, name: &str) -> Option<i64> {
    const ENUM: &str = "enum__Torappu_VoiceLangType";
    if package.enum_name(ENUM, 0) == Some(name) {
        return Some(0);
    }
    let languages = package
        .record("charword_table", "VoiceLangDict", skin_id)?
        .list("VoiceLangInfoDataDict")?;
    (0..languages.len()).find_map(|i| {
        let entry = languages.table(i)?;
        let code = entry.i64("Key")?;
        (entry.table("Value").is_some() && package.enum_name(ENUM, code) == Some(name))
            .then_some(code)
    })
}

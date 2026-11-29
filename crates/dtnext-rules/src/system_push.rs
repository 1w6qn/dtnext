//! 只提示从权威玩家状态观察到的新解锁；旧档首次同步建立基准。
use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RuleError, crisis::CrisisTables, ext, shop::ShopTables};

const SEEN: &[&str] = &["systemPush", "seen"];
const PENDING: &[&str] = &["systemPush", "pending"];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marquee {
    content: String,
    #[serde(rename = "loop")]
    loops: i32,
    major_version: String,
    start: Option<i64>,
    end: Option<i64>,
}

impl Marquee {
    fn wire(&self, now: i64) -> Option<String> {
        (self.start.is_none_or(|start| start <= now)
            && self.end.is_none_or(|end| now < end)
            && self.loops > 0
            && !self.content.trim().is_empty()
            && self.content.len() <= 4096
            && !self.major_version.trim().is_empty()
            && self.major_version.len() <= 64)
            .then(|| {
                json!({"content":self.content,"loop":self.loops,"majorVersion":self.major_version})
                    .to_string()
            })
    }
}

pub(crate) fn enqueue(
    state: &mut PlayerState,
    path: &str,
    payload: Value,
) -> Result<(), RuleError> {
    let mut queue = ext::ext_get(state, PENDING)
        .and_then(|mut value| value.as_array_mut().map(std::mem::take))
        .unwrap_or_default();
    queue.push(message(path, payload));
    ext::ext_set(state, PENDING, Value::Array(queue))?;
    Ok(())
}

/// Take only the activity notifications carried by the current response.
pub fn take_activity(
    state: &mut PlayerState,
    matches: impl Fn(&str) -> bool,
) -> Result<Vec<Value>, RuleError> {
    let Some(queue) = ext::ext_get(state, PENDING).and_then(|mut v| v.as_array_mut().map(std::mem::take)) else {
        return Ok(Vec::new());
    };
    let (push, remaining): (Vec<_>, Vec<_>) = queue.into_iter().partition(|entry| {
        entry["path"].as_str().is_some_and(&matches)
    });
    if !push.is_empty() {
        if remaining.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, json!(remaining))?;
        }
    }
    Ok(push)
}

fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
}

#[derive(Default)]
struct Seen {
    previous: Option<BTreeMap<String, BTreeSet<String>>>,
    current: BTreeMap<String, BTreeSet<String>>,
}

impl Seen {
    fn new(previous: Option<BTreeMap<String, BTreeSet<String>>>) -> Self {
        let current = previous.clone().unwrap_or_default();
        Self { previous, current }
    }

    fn take(&mut self, kind: &str, present: impl IntoIterator<Item = String>) -> Vec<String> {
        let existing = self.current.entry(kind.to_owned()).or_default();
        let mut newly = BTreeSet::new();
        for id in present {
            if !id.is_empty() && existing.insert(id.clone()) && self.previous.is_some() {
                newly.insert(id);
            }
        }
        newly.into_iter().collect()
    }
}

fn owned(state: &mut PlayerState, path: &[&str], valid: impl Fn(&Value) -> bool) -> Vec<String> {
    state
        .get(path)
        .and_then(|mut v| v.as_object_mut().map(std::mem::take))
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| valid(&value).then_some(id))
        .collect()
}
fn positive(value: &Value) -> bool {
    value.as_i64().is_some_and(|n| n > 0)
}

pub fn refresh(
    state: &mut PlayerState,
    package: Option<&Package>,
    crisis: Option<&CrisisTables>,
    shop: Option<&ShopTables>,
    marquee: Option<&Marquee>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let before = ext::ext_get(state, SEEN);
    let mut seen = Seen::new(before.clone().and_then(|v| serde_json::from_value(v).ok()));
    let mut out = Vec::new();

    let backgrounds = seen.take(
        "backgrounds",
        owned(state, &["background", "bgs"], |v| positive(&v["unlock"])),
    );
    if !backgrounds.is_empty() {
        out.push(message("newBackground", json!({"bgIdList":backgrounds})));
    }
    let themes = seen.take(
        "themes",
        owned(state, &["homeTheme", "themes"], |v| positive(&v["unlock"])),
    );
    if !themes.is_empty() {
        out.push(message("newHomeTheme", json!({"themeIdList":themes})));
    }
    let emoji = state.get(&["emoticon", "unlockTheme"]).unwrap_or_default();
    for id in seen.take(
        "emoticons",
        emoji
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned),
    ) {
        out.push(message("emoticonThemeGain", json!({"themeId":id})));
    }
    for id in seen.take("charms", owned(state, &["charm", "charms"], positive)) {
        out.push(message("newCharmGet", json!({"charmId":id})));
    }
    let leaves = seen.take(
        "leaves",
        owned(state, &["gallery", "leafMap"], Value::is_object),
    );
    let stickers = seen.take(
        "stickers",
        owned(state, &["gallery", "stickerMap"], positive),
    );
    if !(leaves.is_empty() && stickers.is_empty()) {
        out.push(message(
            "galleryGainItem",
            json!({"leafList":leaves,"stickerList":stickers}),
        ));
    }

    if let Some(data) = marquee.and_then(|notice| notice.wire(now)) {
        let key = ["systemPush", "marquee"];
        if ext::ext_get(state, &key)
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            != Some(data.as_str())
        {
            ext::ext_set(state, &key, json!(data))?;
            out.push(message("flushAlerts", json!({"data":data})));
        }
    }

    if let Some(package) = package {
        if crate::item::auto_use_expired_ap(state, package, now)? {
            out.push(message("apSupplyAutoUse", json!({})));
        }
        let special = crate::mainss::accessible_special_stories(state, package, now);
        let special = seen.take("special", special);
        if !special.is_empty() {
            out.push(message("specialStageUnlock", json!({"unlockList":special})));
        }

        for (inst, char_id, template, changed) in
            crate::char_ops::eligible_template_notices(state, package)
        {
            let key = format!("{inst}:{template}");
            if !seen.take("templates", [key]).is_empty() {
                out.push(message(
                    "unlockCharTemplate",
                    json!({"instId":inst,"charId":char_id,"templateId":template,"changed":changed}),
                ));
            }
        }
    }
    if let Some(crisis) = crisis {
        for (season, permanent, temporary, slots) in
            crate::crisis::v2_extra_rune_unlocks(state, crisis)
        {
            let kind = format!("crisis:{season}:{permanent}:{temporary}");
            let slots = seen.take(&kind, slots);
            if !slots.is_empty() {
                out.push(message("crisisV2UnlockExRune",json!({"seasonId":season,"pMapId":permanent,"tMapId":temporary,"slotIds":slots})));
            }
        }
    }
    if let Some(shop) = shop {
        let groups = seen.take(
            "lowShop",
            crate::shop::active_unlocked_low_groups(state, shop, now),
        );
        if !groups.is_empty() && state.get_i64(&["shop", "LS", "lggCostTotal"]).unwrap_or(0) > 0 {
            out.push(message("unlockNewLowShopGroup", json!({"groups":groups})));
        }
    }

    let next = json!(seen.current);
    if before.as_ref() != Some(&next) {
        ext::ext_set(state, SEEN, next)?;
    }
    if let Some(mut queue) = ext::ext_get(state, PENDING) {
        if let Some(events) = queue.as_array_mut() {
            out.append(events);
        }
        ext::ext_remove(state, PENDING)?;
    }
    Ok(out)
}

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
    enqueue_messages(state, vec![message(path, payload)])
}

pub(crate) fn enqueue_messages(state: &mut PlayerState, messages: Vec<Value>) -> Result<(), RuleError> {
    if messages.is_empty() {
        return Ok(());
    }
    let mut queue = ext::ext_read::<Vec<Value>>(state, PENDING)?.unwrap_or_default();
    queue.extend(messages);
    ext::ext_set(state, PENDING, Value::Array(queue))?;
    Ok(())
}

pub(crate) fn enqueue_medals(state: &mut PlayerState, medals: Vec<String>) -> Result<(), RuleError> {
    if medals.is_empty() {
        return Ok(());
    }
    enqueue(state, "medalFinish", json!({"idList":medals}))
}

pub fn settle_counter_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    template: &str,
) -> Result<(), RuleError> {
    let medals = crate::medal_progress::settle_event_counter_medals(state, package, now, template)?;
    enqueue_medals(state, medals)
}

pub(crate) fn settle_activity_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    let medals = crate::medal_progress::settle_ungrouped_activity_medals(
        state, package, now, activity_id,
    )?;
    enqueue_medals(state, medals)
}

/// 适用于只追加事件的操作。按追加位置取回本次消息，保留更早的异步通知。
pub struct RequestNotices(usize);

impl RequestNotices {
    pub fn capture(state: &mut PlayerState) -> Self {
        Self(state.array_len(&[ext::EXT, PENDING[0], PENDING[1]]).unwrap_or(0))
    }

    pub fn take(self, state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
        let Some(mut queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
            return Ok(Vec::new());
        };
        if queue.len() <= self.0 {
            return Ok(Vec::new());
        }
        let messages = queue.split_off(self.0);
        if queue.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, Value::Array(queue))?;
        }
        Ok(wire_messages(messages))
    }

    /// 后台结算只标记本场新增消息。回执和账号轮询从同一队列取走，先到者投递。
    pub(crate) fn finish_scene(
        self, state: &mut PlayerState, activity: &str, scene: &str,
        background: bool, response: &mut Value,
    ) -> Result<(), RuleError> {
        if background {
            let Some(mut queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
                return Ok(());
            };
            if queue.len() > self.0 {
                mark_scene(&mut queue[self.0..], activity, scene);
                ext::ext_set(state, PENDING, Value::Array(queue))?;
            }
        } else {
            let messages = self.take(state)?;
            if !messages.is_empty() {
                response["pushMessage"] = Value::Array(messages);
            }
        }
        Ok(())
    }
}

const SCENE: &str = "_scene";

fn mark_scene(messages: &mut [Value], activity: &str, scene: &str) {
    for event in messages {
        event[SCENE] = json!([activity, scene]);
    }
}

pub fn enqueue_scene_rewards(
    state: &mut PlayerState, activity: &str, scene: &str, mut messages: Vec<Value>,
) -> Result<(), RuleError> {
    mark_scene(&mut messages, activity, scene);
    enqueue_messages(state, messages)
}

fn wire_messages(mut messages: Vec<Value>) -> Vec<Value> {
    for message in &mut messages {
        if let Some(fields) = message.as_object_mut() {
            fields.remove(SCENE);
        }
    }
    messages
}

pub(crate) fn attach_scene(
    state: &mut PlayerState, activity: &str, scene: &str, response: &mut Value,
) -> Result<(), RuleError> {
    let Some(queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
        return Ok(());
    };
    let key = json!([activity, scene]);
    let (messages, remaining): (Vec<_>, Vec<_>) =
        queue.into_iter().partition(|event| event[SCENE] == key);
    if !messages.is_empty() {
        if remaining.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, Value::Array(remaining))?;
        }
        response["pushMessage"] = Value::Array(wire_messages(messages));
    }
    Ok(())
}

fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
}

#[derive(Default)]
struct Seen {
    initialized: bool,
    excluded: BTreeMap<String, BTreeSet<String>>,
    current: BTreeMap<String, BTreeSet<String>>,
}

impl Seen {
    fn new(previous: Option<BTreeMap<String, BTreeSet<String>>>) -> Self {
        Self {
            initialized: previous.is_some(),
            current: previous.unwrap_or_default(),
            ..Self::default()
        }
    }

    fn take(&mut self, kind: &str, present: impl IntoIterator<Item = String>) -> Vec<String> {
        let excluded = self.excluded.get(kind);
        let existing = self.current.entry(kind.to_owned()).or_default();
        let mut newly = BTreeSet::new();
        for id in present {
            if id.is_empty() || excluded.is_some_and(|ids| ids.contains(&id)) {
                continue;
            }
            if existing.insert(id.clone()) && self.initialized {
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

const REWARD_PARTS: [&str; 9] = [
    "background", "homeTheme", "emoticon", "charm", "gallery", "shop", "dungeon", "inventory", "troop",
];

/// 领奖响应只观察本次写过的分区；账号同步仍处理没有直接回包的解锁。
pub fn reward_notices(
    previous: &PlayerState,
    state: &mut PlayerState,
    package: Option<&Package>,
    shop: Option<&ShopTables>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let changed = REWARD_PARTS.map(|key| !previous.shares_partition(state, key));
    if !changed.contains(&true) {
        return Ok(Vec::new());
    }
    let Some(baseline) = ext::ext_get(state, SEEN) else {
        return Ok(Vec::new());
    };
    let changed_part = |key: &str| REWARD_PARTS.iter().zip(changed)
        .any(|(part, dirty)| *part == key && dirty);
    // 同分区早先的异步奖励仍由轮询投递，不能在本次写入中提前消费。
    let mut old = Seen::default();
    collect_unlocks(&mut previous.fork(), &mut old, package, shop, now, &mut Vec::new(), changed_part);
    let mut seen = Seen::new(serde_json::from_value(baseline.clone()).ok());
    seen.excluded = old.current;
    let mut out = Vec::new();
    collect_unlocks(state, &mut seen, package, shop, now, &mut out, changed_part);
    let next = json!(seen.current);
    if next != baseline {
        ext::ext_set(state, SEEN, next)?;
    }
    Ok(out)
}

fn collect_unlocks(
    state: &mut PlayerState,
    seen: &mut Seen,
    package: Option<&Package>,
    shop: Option<&ShopTables>,
    now: i64,
    out: &mut Vec<Value>,
    changed: impl Fn(&str) -> bool,
) {
    if changed("background") {
        let backgrounds = seen.take(
            "backgrounds",
            owned(state, &["background", "bgs"], |v| positive(&v["unlock"])),
        );
        if !backgrounds.is_empty() {
            out.push(message("newBackground", json!({"bgIdList":backgrounds})));
        }
    }
    if changed("homeTheme") {
        let themes = seen.take(
            "themes",
            owned(state, &["homeTheme", "themes"], |v| positive(&v["unlock"])),
        );
        if !themes.is_empty() {
            out.push(message("newHomeTheme", json!({"themeIdList":themes})));
        }
    }
    if changed("emoticon") {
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
    }
    if changed("charm") {
        for id in seen.take("charms", owned(state, &["charm", "charms"], positive)) {
            out.push(message("newCharmGet", json!({"charmId":id})));
        }
    }
    if changed("gallery") {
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
    }
    if let Some(package) = package.filter(|_| changed("dungeon") || changed("inventory")) {
        let special = crate::mainss::accessible_special_stories(state, package, now);
        let special = seen.take("special", special);
        if !special.is_empty() {
            out.push(message("specialStageUnlock", json!({"unlockList":special})));
        }
    }
    if let Some(package) = package.filter(|_| changed("dungeon") || changed("troop")) {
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
    if let Some(shop) = shop.filter(|_| changed("shop")) {
        let groups = seen.take(
            "lowShop",
            crate::shop::active_unlocked_low_groups(state, shop, now),
        );
        if !groups.is_empty() && state.get_i64(&["shop", "LS", "lggCostTotal"]).unwrap_or(0) > 0 {
            out.push(message("unlockNewLowShopGroup", json!({"groups":groups})));
        }
    }
}

fn collect_crisis_unlocks(
    state: &mut PlayerState,
    crisis: &CrisisTables,
    seen: &mut Seen,
    out: &mut Vec<Value>,
) {
    for (season, permanent, temporary, slots) in crate::crisis::v2_extra_rune_unlocks(state, crisis) {
        let kind = format!("crisis:{season}:{permanent}:{temporary}");
        let slots = seen.take(&kind, slots);
        if !slots.is_empty() {
            out.push(message("crisisV2UnlockExRune", json!({
                "seasonId":season, "pMapId":permanent, "tMapId":temporary, "slotIds":slots,
            })));
        }
    }
}

/// 只投递本次操作开放的槽，早先由后台刷新的槽留给账号同步。
pub fn crisis_notices(
    previous: &PlayerState,
    state: &mut PlayerState,
    crisis: &CrisisTables,
) -> Result<Vec<Value>, RuleError> {
    if previous.shares_partition(state, "crisisV2") {
        return Ok(Vec::new());
    }
    let Some(baseline) = ext::ext_get(state, SEEN) else {
        return Ok(Vec::new());
    };
    let mut old = Seen::default();
    collect_crisis_unlocks(&mut previous.fork(), crisis, &mut old, &mut Vec::new());
    let mut seen = Seen::new(serde_json::from_value(baseline).ok());
    seen.excluded = old.current;
    let mut out = Vec::new();
    collect_crisis_unlocks(state, crisis, &mut seen, &mut out);
    if !out.is_empty() {
        ext::ext_set(state, SEEN, json!(seen.current))?;
    }
    Ok(out)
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

    collect_unlocks(state, &mut seen, package, shop, now, &mut out, |_| true);

    if let Some(data) = marquee.and_then(|notice| notice.wire(now)) {
        let key = ["systemPush", "marquee"];
        if ext::ext_get_str(state, &key)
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
    }
    if let Some(crisis) = crisis {
        collect_crisis_unlocks(state, crisis, &mut seen, &mut out);
    }
    let next = json!(seen.current);
    if before.as_ref() != Some(&next) {
        ext::ext_set(state, SEEN, next)?;
    }
    out.extend(RequestNotices(0).take(state)?);
    Ok(out)
}

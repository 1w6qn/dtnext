//! 只提示从权威玩家状态观察到的新解锁；旧档首次同步建立基准。
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::medal::push::message;
use dtnext_state::ObjectRow;
use serde::Deserialize;
use crate::system_push::RequestNotices;
use crate::{crisis::CrisisTables, ext, shop::ShopTables};

const SEEN: &[&str] = &["systemPush", "seen"];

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

#[derive(Default)]
struct Seen {
    initialized: bool,
    excluded: BTreeMap<String, BTreeSet<String>>,
    current: BTreeMap<String, BTreeSet<String>>,
}

impl Seen {
    fn load(previous: Option<&Value>) -> RuleResult<Self> {
        Ok(Self {
            initialized: previous.is_some(),
            current: previous.map(Deserialize::deserialize).transpose()?.unwrap_or_default(),
            ..Self::default()
        })
    }

    fn take(&mut self, kind: &str, present: impl IntoIterator<Item = String>) -> Vec<String> {
        let excluded = self.excluded.get(kind);
        let existing = self.current.entry(kind.to_owned()).or_default();
        let mut newly = BTreeSet::new();
        for id in present {
            if id.is_empty() || excluded.is_some_and(|ids| ids.contains(&id)) {
                continue;
            }
            if !self.initialized {
                existing.insert(id);
            } else if !existing.contains(&id) {
                existing.insert(id.clone());
                newly.insert(id);
            }
        }
        newly.into_iter().collect()
    }
}

fn owned<'a>(
    state: &'a mut PlayerState,
    path: &[&str],
    valid: impl Fn(ObjectRow<'a>) -> bool + 'a,
) -> impl Iterator<Item = String> + 'a {
    state
        .object_rows(path)
        .into_iter()
        .flatten()
        .filter_map(move |(id, value)| valid(value).then(|| id.to_string()))
}

fn positive(value: ObjectRow<'_>) -> bool {
    value.as_i64().is_some_and(|n| n > 0)
}

fn unlocked(value: ObjectRow<'_>) -> bool {
    value.get_i64("unlock").is_some_and(|n| n > 0)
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
) -> RuleResult<Vec<Value>> {
    let changed = REWARD_PARTS.map(|key| !previous.shares_partition(state, key));
    if !changed.contains(&true) {
        return Ok(Vec::new());
    }
    let baseline = some_or!(ext::ext_get(state, SEEN), return Ok(Vec::new()));
    let changed_part = |key: &str| REWARD_PARTS.iter().zip(changed)
        .any(|(part, dirty)| *part == key && dirty);
    // 同分区早先的异步奖励仍由轮询投递，不能在本次写入中提前消费。
    let mut old = Seen::default();
    collect_unlocks(&mut previous.fork(), &mut old, package, shop, now, &mut Vec::new(), changed_part);
    let mut seen = Seen::load(Some(&baseline))?;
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
            owned(state, &["background", "bgs"], unlocked),
        );
        if !backgrounds.is_empty() {
            out.push(message("newBackground", json!({"bgIdList":backgrounds})));
        }
    }
    if changed("homeTheme") {
        let themes = seen.take(
            "themes",
            owned(state, &["homeTheme", "themes"], unlocked),
        );
        if !themes.is_empty() {
            out.push(message("newHomeTheme", json!({"themeIdList":themes})));
        }
    }
    if changed("emoticon") {
        let emoji = state.get(&["emoticon", "unlockTheme"]).unwrap_or_default();
        for id in seen.take(
            "emoticons",
            emoji.array_items()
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
            owned(state, &["gallery", "leafMap"], |row| row.is_object()),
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
        for notice in crate::char_ops::eligible_template_notices(state, package) {
            let key = format!("{}:{}", notice.inst, notice.template);
            if !seen.take("templates", [key]).is_empty() {
                out.push(message(
                    "unlockCharTemplate",
                    json!({
                        "instId": notice.inst, "charId": notice.char_id,
                        "templateId": notice.template, "changed": notice.changed,
                    }),
                ));
            }
        }
    }
    if let Some(shop) = shop.filter(|_| changed("shop")) {
        let groups = seen.take(
            "lowShop",
            crate::shop::active_unlocked_low_groups(state, shop, now),
        );
        if !groups.is_empty() && state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]) > 0 {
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
    for unlock in crate::crisis::v2_extra_rune_unlocks(state, crisis) {
        let kind = format!(
            "crisis:{}:{}:{}",
            unlock.season_id, unlock.permanent_map, unlock.temporary_map,
        );
        let slots = seen.take(&kind, unlock.slots);
        if !slots.is_empty() {
            out.push(message("crisisV2UnlockExRune", json!({
                "seasonId": unlock.season_id,
                "pMapId": unlock.permanent_map,
                "tMapId": unlock.temporary_map,
                "slotIds": slots,
            })));
        }
    }
}

/// 只投递本次操作开放的槽，早先由后台刷新的槽留给账号同步。
pub fn crisis_notices(
    previous: &PlayerState,
    state: &mut PlayerState,
    crisis: &CrisisTables,
) -> RuleResult<Vec<Value>> {
    if previous.shares_partition(state, "crisisV2") {
        return Ok(Vec::new());
    }
    let baseline = some_or!(ext::ext_get(state, SEEN), return Ok(Vec::new()));
    let mut old = Seen::default();
    collect_crisis_unlocks(&mut previous.fork(), crisis, &mut old, &mut Vec::new());
    let mut seen = Seen::load(Some(&baseline))?;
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
) -> RuleResult<Vec<Value>> {
    let before = ext::ext_get(state, SEEN);
    let mut seen = Seen::load(before.as_ref())?;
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
    out.extend(RequestNotices::take_all(state)?);
    Ok(out)
}

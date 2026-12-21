use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_TABLE};
use dtnext_data::Package;

pub(crate) struct SkillValue<'a> {
    pub kind: &'a str,
    pub raw: &'a str,
    pub end: usize,
}

pub(crate) fn skill_values(text: &str, from: usize) -> impl Iterator<Item = SkillValue<'_>> {
    text[from..].match_indices("<@cc.").filter_map(move |(pos, marker)| {
        let (kind, tail) = text[from + pos + marker.len()..].split_once('>')?;
        let (raw, _) = tail.split_once('<')?;
        Some(SkillValue { kind, raw: raw.trim(), end: text.len() - tail.len() + raw.len() })
    })
}

pub(crate) fn stat_values(text: &str, from: usize) -> impl Iterator<Item = SkillValue<'_>> {
    skill_values(text, from).filter(|value| matches!(value.kind, "vup" | "vdown"))
}

pub(crate) fn percentages(text: &str) -> impl Iterator<Item = f64> + '_ {
    stat_values(text, 0)
        .filter_map(|tag| tag.raw.strip_suffix('%')?.trim().parse::<f64>().ok())
        .map(|value| value / 100.0)
}

pub(crate) fn cc_terms(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (_, tail) = text.split_once("<$cc.")?;
        let (term, rest) = tail.split_once('>')?;
        text = rest;
        Some(term)
    })
}

pub fn number_after(text: &str, anchor: &str) -> Option<i64> {
    let (_, rest) = text.split_once(anchor)?;
    let digits = rest.trim_start_matches(|ch: char| !ch.is_ascii_digit());
    let end = digits
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse().ok()
}

pub fn first_signed_number(text: &str) -> Option<i64> {
    let numeric = |ch: char| ch == '+' || ch == '-' || ch.is_ascii_digit();
    let tail = &text[text.find(numeric)?..];
    let end = tail.find(|ch| !numeric(ch)).unwrap_or(tail.len());
    tail[..end].parse().ok()
}

/// 名字前可能再包一层 `<$cc.*>` 标签。
pub fn keyword_texts(mut description: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (_, tail) = description.split_once("<@cc.kw>")?;
        let (raw, rest) = tail.split_once("</>")?;
        description = rest;
        raw.rsplit('>').next()
    })
}

pub fn keyword_after<'a>(description: &'a str, anchor: &str) -> Option<&'a str> {
    let (_, rest) = description.split_once(anchor)?;
    keyword_texts(rest).next()
}

pub fn character_name<'a>(package: &'a Package, char_id: &str) -> Option<&'a str> {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?
        .str("Name")
}

pub fn room_has_name(package: &Package, room_chars: &[String], name: &str) -> bool {
    room_chars
        .iter()
        .any(|id| character_name(package, id) == Some(name))
}

/// 官方术语（`gamedata_const.TermDescriptionDict`）名单里的干员显示名。
pub fn term_member_names(package: &Package, term_id: &str) -> Vec<String> {
    let Some(record) = package.record(GAME_DATA_TABLE, "TermDescriptionDict", term_id) else {
        return Vec::new();
    };
    record
        .str("Description")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .flat_map(|line| line.split(['、', '，', ',']))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

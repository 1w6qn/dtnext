use super::Scene;
use crate::roster::timing::standard::Fields;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Mode<'a> {
    pub(super) fields: &'a Fields<'a>,
    excluded: BTreeSet<&'a str>,
    replacements: BTreeMap<&'a str, &'a str>,
}

fn length(bytes: &mut &[u8]) -> Option<usize> {
    let (n, tail) = bytes.split_at_checked(4)?;
    *bytes = tail;
    Some(u32::from_le_bytes(n.try_into().ok()?) as usize)
}

fn string<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let n = length(bytes)?;
    let (value, tail) = bytes.split_at_checked(n.next_multiple_of(4))?;
    *bytes = tail;
    std::str::from_utf8(&value[..n]).ok()
}

impl<'a> Mode<'a> {
    fn read(scene: &'a Scene<'a>, id: i64, root: i64) -> Option<Self> {
        let fields = scene.components.get(&id)?;
        let go = fields.reference("m_GameObject")?;
        let parent = scene.parent(go)?;
        if !fields.enabled()
            || (parent != root
                && !(matches!(scene.name(parent), Some("Modes" | "Mode"))
                    && scene.parent(parent) == Some(root)))
        {
            return None;
        }
        let mut mode = Self {
            fields,
            excluded: BTreeSet::new(),
            replacements: BTreeMap::new(),
        };
        let hook = fields.reference("_animatorHooker")?;
        if hook != 0 {
            let mapping = scene.components.get(&hook)?;
            if !mapping.enabled()
                || mapping.reference("m_GameObject") != Some(go)
                || mapping.field("_disableSwitchSettings") != Some(&[0; 4])
            {
                return None;
            }
            let mut excluded = mapping.field("_excludeAnimKeys")?;
            for _ in 0..length(&mut excluded)? {
                mode.excluded.insert(string(&mut excluded)?);
            }
            let mut pairs = mapping.field("_replaceAnimPairs")?;
            for _ in 0..length(&mut pairs)? {
                let from = string(&mut pairs)?;
                let to = string(&mut pairs)?;
                if mode.replacements.insert(from, to).is_some() {
                    return None;
                }
            }
            if !excluded.is_empty() || !pairs.is_empty() {
                return None;
            }
        }
        Some(mode)
    }

    pub(super) fn animation(&self, key: &str, aliases: &BTreeMap<&str, &str>) -> Option<String> {
        if self.excluded.contains(key) {
            return None;
        }
        let key = match self.replacements.get(key).copied() {
            Some(to) if self.replacements.contains_key(to) || self.excluded.contains(to) => {
                return None;
            }
            Some(to) => to,
            None => key,
        };
        aliases.get(key).map(|s| s.to_string())
    }
}

pub(super) fn read<'a>(
    scene: &'a Scene<'a>,
    enemy: &Fields<'_>,
    root: i64,
) -> Option<Vec<Mode<'a>>> {
    let mut refs = enemy.field("_modes")?;
    let count = length(&mut refs)?;
    if count == 0 || count.checked_mul(12)? != refs.len() {
        return None;
    }
    let mut seen = BTreeSet::new();
    refs.chunks_exact(12)
        .map(|ptr| {
            let id = i64::from_le_bytes(ptr[4..].try_into().ok()?);
            if ptr[..4] != [0; 4] || id == 0 || !seen.insert(id) {
                return None;
            }
            Mode::read(scene, id, root)
        })
        .collect()
}

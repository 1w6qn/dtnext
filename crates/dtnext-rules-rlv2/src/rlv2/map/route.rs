use dtnext_rules_core::{ext, prelude::*};

pub(crate) struct Destination {
    pub ending: String,
    pub boss: String,
    pub extension: Option<&'static str>,
}

pub(super) fn evaluate(
    s: &mut PlayerState,
    detail: Record<'_>,
    theme: &str,
    floor: i64,
) -> RuleResult<Destination> {
    let relics = super::resource::held(s);
    let has = |suffix: &str| relics.contains(&format!("{theme}_relic_{suffix}"));
    let mark = |s: &mut PlayerState, key: &str| {
        ext::ext_get_i64(s, &["rlv2", "run", "flags", key]).unwrap_or(0) > 0
    };
    let (target, extension) = match theme {
        "rogue_1" if has("n02") => (4, Some("zone_6")),
        "rogue_1" if has("m21") => (3, Some("zone_6")),
        "rogue_1" if has("m16") => (2, None),
        "rogue_2" if has("grace_88") || has("grace_89") || has("grace_90") => (4, Some("zone_7")),
        "rogue_2" if has("curse_8") => (3, Some("zone_6")),
        "rogue_2" if has("grace_83") && !has("grace_84") || mark(s, "ending_2") => (2, None),
        "rogue_3" if mark(s, "ending_4") || has("boss_4a") && has("boss_4b") => (4, Some("zone_7")),
        "rogue_3" if has("boss_2b") => (3, Some("zone_6")),
        "rogue_3" if has("boss_1") || mark(s, "ending_2") => (2, None),
        "rogue_4" if has("final_11") => (5, Some("zone_8")),
        "rogue_4" if has("final_6") => (4, Some("zone_7")),
        "rogue_4" if has("final_4") => (3, Some("zone_6")),
        "rogue_4" if has("final_1") || mark(s, "ending_2") => (2, None),
        "rogue_5" if has("final_8") => (5, Some("zone_8")),
        "rogue_5" if has("final_6") => (4, Some("zone_7")),
        "rogue_5" if mark(s, "ending_3") => (3, Some("zone_6")),
        "rogue_5" if has("final_1") => (2, None),
        "rogue_6" if has("final_8") => (4, Some("zone_7")),
        "rogue_6" if has("final_3") => (3, Some("zone_6")),
        "rogue_6" if has("final_1") || has("final_2") => (2, None),
        _ => (1, None),
    };
    let prefix = theme.replace("rogue_", "ro");
    let ending = format!(
        "{}_ending_{target}",
        if theme == "rogue_1" { "ro" } else { &prefix }
    );
    detail
        .dict_record("Endings", &ending)
        .or_internal("未找到区域对应的结局")?;
    let path = &["rlv2", "current", "player", "toEnding"];
    if s.get_str(path)
        .is_some_and(|old| !old.is_empty() && old != ending)
    {
        s.set_value(&["rlv2", "current", "player", "chgEnding"], json!(true))?;
    }
    s.set_value(path, json!(ending))?;
    let base = if theme == "rogue_1" { 6 } else { 4 };
    let index = if floor == 5 && extension.is_some() {
        let alternate = match theme {
            "rogue_1" => has("m16"),
            "rogue_2" => has("grace_83") && !has("grace_84"),
            "rogue_3" => has("boss_1"),
            "rogue_4" | "rogue_5" => has("final_1"),
            _ => false,
        };
        base + i32::from(alternate)
    } else {
        base + target - 1
    };
    let boss = if theme == "rogue_5" && index == 8 {
        "ro5_b_10".to_owned()
    } else {
        format!("{prefix}_b_{index}")
    };
    Ok(Destination {
        ending,
        boss,
        extension,
    })
}

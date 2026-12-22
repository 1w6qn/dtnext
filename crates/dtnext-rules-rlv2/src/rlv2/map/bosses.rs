//! Resolve catalog route references against the selected theme. An ending icon is
//! a join key, not a stage ID. Ambiguous links do not produce a stage.
use super::*;

fn boss_rows<'a>(detail: &Record<'a>, theme: &str) -> Vec<(&'a str, &'a str, Record<'a>)> {
    let prefix = format!("ro{}_b_", theme_number(theme));
    detail
        .records("Stages")
        .filter_map(|row| {
            let id = row.str("Key")?;
            let n = id.strip_prefix(prefix.as_str())?;
            let (ordinal, variant) = n.split_once('_').unwrap_or((n, ""));
            let value = row.table("Value")?;
            (value.i64_or_zero("IsBoss") > 0
                && !ordinal.is_empty()
                && ordinal.bytes().all(|c| c.is_ascii_digit()))
            .then_some((id, variant, value))
        })
        .collect()
}

pub(super) fn middle(detail: &Record<'_>, theme: &str, include_b: bool) -> Vec<String> {
    boss_rows(detail, theme)
        .into_iter()
        .filter(|(_, variant, row)| {
            (variant.is_empty() || (include_b && *variant == "b"))
                && if theme == "rogue_1" {
                    row.str("SpecialNodeId").is_none_or(str::is_empty)
                } else {
                    row.str("Code") == Some("ISW-NO")
                }
        })
        .map(|(id, _, _)| id.to_owned())
        .collect()
}

fn match_ending<'a>(
    rows: &[(&'a str, &str, Record<'a>)],
    detail: &Record<'a>,
    ending: &str,
    variant: &str,
    when_unlinked: Option<&str>,
) -> Option<String> {
    let icon = detail
        .dict_record("Endings", ending)?
        .str("BossIconId")
        .filter(|s| !s.is_empty());
    let mut matches = rows.iter().filter(|(id, edition, row)| {
        *edition == variant
            && match icon {
                Some(icon) => row.str("SpecialNodeId") == Some(icon),
                None => when_unlinked.is_some_and(|base| {
                    if variant.is_empty() {
                        *id == base
                    } else {
                        *id == format!("{base}_{variant}")
                    }
                }),
            }
    });
    let (id, _, _) = matches.next()?;
    matches.next().is_none().then(|| (*id).to_owned())
}

pub(in crate::rlv2) fn linked_ending(
    detail: &Record<'_>,
    theme: &str,
    ending: &str,
) -> Option<String> {
    match_ending(&boss_rows(detail, theme), detail, ending, "", None)
}

pub(super) fn ending(
    detail: &Record<'_>,
    theme: &str,
    route: &str,
    variant: &str,
) -> Option<Vec<String>> {
    let bindings = listed::try_rules()?.ending_routes.get(theme)?.get(route)?;
    let rows = boss_rows(detail, theme);
    bindings
        .iter()
        .map(|binding| {
            match_ending(
                &rows,
                detail,
                &binding.ending,
                variant,
                binding.when_unlinked.as_deref(),
            )
        })
        .collect()
}

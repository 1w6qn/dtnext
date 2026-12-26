use anyhow::Result;
use dtnext_data::{Package, Record};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

// 展示上限按原始键序计算，无法解析的行也占用名额。
fn display_rows<'a>(
    package: &'a Package,
    table: &'a str,
    field: &'a str,
) -> impl Iterator<Item = (String, Record<'a>)> {
    package
        .keys(table, field)
        .into_iter()
        .flatten()
        .take(20_000)
        .filter_map(move |id| {
            let row = package.record(table, field, &id)?;
            Some((id, row))
        })
}

struct TemplateSource {
    owner: String,
    stars: Option<i64>,
}

fn register_templates(
    sources: &mut BTreeMap<String, Option<TemplateSource>>,
    package: &Package,
    id: &str,
    stars: Option<i64>,
) {
    let Some(templates) = package
        .record("char_patch_table", "Infos", id)
        .and_then(|row| row.list("TmplIds"))
    else {
        return;
    };
    // 多个干员共用的形态无法唯一确定本体和星级。
    for template in (0..templates.len()).filter_map(|idx| templates.str(idx)) {
        sources
            .entry(template.to_owned())
            .and_modify(|base| {
                if base.as_ref().is_some_and(|source| source.owner != id) {
                    *base = None;
                }
            })
            .or_insert_with(|| {
                Some(TemplateSource {
                    owner: id.to_owned(),
                    stars,
                })
            });
    }
}

fn operator_catalog(package: &Package) -> (BTreeMap<String, &str>, BTreeMap<String, Value>) {
    const CHARACTERS: (&str, &str) = ("character_table", "Characters");
    const FORMS: (&str, &str) = ("char_patch_table", "PatchChars");
    let mut template_sources = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut result = BTreeMap::new();

    for (table, container) in [CHARACTERS, FORMS] {
        for (id, row) in display_rows(package, table, container) {
            if let Some(name) = row.nonempty_str("Name") {
                names.entry(id.clone()).or_insert(name);
            }
            let stars = row
                .i64("Rarity")
                .filter(|n| (0..=5).contains(n))
                .map(|n| n + 1);
            let profession = dtnext_rules::record_profession(package, &row);
            let branch = row.nonempty_str("SubProfessionId");
            let branch_name = branch.and_then(|branch| {
                package
                    .record("uniequip_table", "SubProfDict", branch)?
                    .nonempty_str("SubProfessionName")
            });
            let mut details = json!({
                "profession": profession, "branch": branch, "branchName": branch_name,
                "stars": stars,
            });
            if (table, container) == CHARACTERS {
                register_templates(&mut template_sources, package, &id, stars);
            } else if let Some(Some(base)) = template_sources.get(&id) {
                details["baseId"] = json!(base.owner);
                if let Some(rarity) = base.stars {
                    details["stars"] = json!(rarity);
                }
            }
            result.insert(id, details);
        }
    }
    (names, result)
}

fn stage_names(package: &Package) -> BTreeMap<String, String> {
    display_rows(package, "stage_table", "Stages")
        .filter_map(|(id, row)| {
            let code = row.nonempty_str("Code");
            let name = row.nonempty_str("Name");
            let label = match (code, name) {
                (Some(code), Some(name)) if code != name => format!("{code} · {name}"),
                (Some(value), _) | (_, Some(value)) => value.to_owned(),
                _ => return None,
            };
            Some((id, label))
        })
        .collect()
}

pub fn print_display_catalog(path: &Path) -> Result<()> {
    let package = Package::open(path)?;
    let (operators, details) = operator_catalog(&package);
    let module_names: BTreeMap<_, _> = display_rows(&package, "uniequip_table", "EquipDict")
        .filter_map(|(id, row)| Some((id, row.nonempty_str("UniEquipName")?)))
        .collect();
    let skill_names: BTreeMap<_, _> = display_rows(&package, "skill_table", "Skills")
        .filter_map(|(id, row)| {
            let name = row.list("Levels")?.table(0)?.nonempty_str("Name")?;
            Some((id, name))
        })
        .collect();
    let mut items = BTreeMap::new();
    let mut item_icons = BTreeMap::new();
    let mut item_types = BTreeMap::new();
    for (id, row) in display_rows(&package, "item_table", "Items") {
        if let Some(name) = row.nonempty_str("Name") {
            items.insert(id.clone(), name);
        }
        if let Some(icon) = row.nonempty_str("IconId").filter(|icon| *icon != id) {
            item_icons.insert(id.clone(), icon);
        }
        if let Some(kind) = row.enum_name("ItemType", dtnext_data::enums::ITEM_TYPE) {
            item_types.insert(id, kind);
        }
    }
    println!(
        "{}",
        json!({
            "contentHash": package.content_hash,
            "items": items,
            "itemIcons": item_icons,
            "itemTypes": item_types,
            "operators": operators,
            "operatorDetails": details,
            "stageNames": stage_names(&package),
            "journeyRules": dtnext_rules::battle::journey::catalog(&package),
            "skillNames": skill_names,
            "moduleNames": module_names,
        })
    );
    Ok(())
}

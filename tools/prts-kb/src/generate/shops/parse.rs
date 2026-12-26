use super::{unique, Group, Item, Native, Offer, Sheet};
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

static MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\{\{\s*#invoke\s*:\s*EventShopList\s*\|\s*list\s*\r?\n").unwrap()
});
static ICON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{([^{}|]+)\|([^{}]+?)}}").unwrap());
static QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"×\s*([\d,]+)").unwrap());
static PROGRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"阶段商品\s*(\d+)\s*[：:]").unwrap());
static FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[\[(?:file|文件):[^]]+\]\]").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[(?:[^]|]+\|)?([^]\n]+)\]\]").unwrap());
static HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^={2,4}\s*([^=\n]+?)\s*={2,4}\s*$").unwrap());

pub(super) fn sheets(src: &str, native: &Native) -> Vec<Sheet> {
    let mut sheets = Vec::new();
    for m in MODULE.find_iter(src) {
        let Some((block, _)) = src[m.end()..].split_once("\n}}") else {
            continue;
        };
        let mut currency = String::new();
        let mut groups = Vec::<Group>::new();
        let mut bad = Vec::new();
        for line in block.lines().map(str::trim) {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "|token_alias" {
                    currency = v.trim().trim_start_matches("带框_").into();
                    continue;
                }
            }
            let fields: Vec<_> = line.split(";;").map(str::trim).collect();
            match fields[0] {
                "X" => groups.push(Group {
                    name: fields.get(1).copied().unwrap_or("").to_owned(),
                    rows: Vec::new(),
                }),
                "0" | "1" => {
                    if groups.is_empty() {
                        groups.push(Group {
                            name: String::new(),
                            rows: Vec::new(),
                        })
                    }
                    if let Some(row) = parse_offer(&fields, native) {
                        groups.last_mut().unwrap().rows.push(row)
                    } else {
                        bad.push(fields.get(1).unwrap_or(&"").to_string())
                    }
                }
                "G" => bad.push(format!(
                    "组合商品要求独立规则: {}",
                    fields.get(1).unwrap_or(&"")
                )),
                _ => {
                    if line.contains(";;") {
                        bad.push(format!("未知格式 {line}"))
                    }
                }
            }
        }
        if currency.is_empty() || groups.is_empty() {
            continue;
        }
        let title = HEAD
            .captures_iter(&src[..m.start()])
            .last()
            .and_then(|c| c.get(1))
            .map(|x| x.as_str().to_owned())
            .unwrap_or_default();
        sheets.push(Sheet {
            currency,
            title,
            groups,
            bad,
        })
    }
    sheets
}

fn parse_offer(fields: &[&str], native: &Native) -> Option<Offer> {
    if fields.len() < 4 {
        return None;
    }
    let mut text = FILE.replace_all(fields[1], "").into_owned();
    let step = PROGRESS.captures(&text).and_then(|m| m[1].parse().ok());
    text = PROGRESS.replace_all(&text, "").into_owned();
    let it = resolve_item(&text, native)?;
    let mut nums = QTY
        .captures_iter(&text)
        .map(|m| m[1].replace(',', "").parse::<i64>());
    let count = nums.next().transpose().ok()?.unwrap_or(1);
    if nums.next().is_some() {
        return None;
    }
    let stock = match fields[2] {
        "∞" => -1,
        v => v.parse().ok()?,
    };
    let price = fields[3].parse().ok()?;
    (count > 0 && price >= 0 && (stock > 0 || stock == -1)).then_some(Offer {
        it,
        count,
        avail: stock,
        price,
        step,
    })
}

fn resolve_item(text: &str, native: &Native) -> Option<Item> {
    let icon = ICON.captures(text)?;
    let tag = icon[1].trim();
    let first = icon[2]
        .split('|')
        .map(str::trim)
        .find(|v| !v.is_empty() && !v.contains('='))?;
    let name = &text[icon.get(0)?.end()..];
    let clean = LINK
        .replace_all(name, "$1")
        .replace("'''", "")
        .replace("<small>", "")
        .replace("</small>", "");
    let clean = QTY.replace_all(&clean, "");
    let clean = clean.trim();
    let it = if tag == "招聘合同" {
        let id = native.find_operator(first)?;
        Item {
            id: id.clone(),
            name: first.to_owned(),
            ty: "CHAR".to_owned(),
        }
    } else if tag == "皮肤头像" {
        let skin = clean
            .split("专属时装")
            .last()?
            .trim()
            .trim_matches(['：', ':', '“', '”', '「', '」', ' ']);
        let skin = native.find_skin(first, skin)?;
        Item {
            id: skin.id.clone(),
            name: skin.name.clone(),
            ty: "CHAR_SKIN".into(),
        }
    } else if matches!(
        tag,
        "材料消耗" | "道具图标" | "关卡报酬" | "家具" | "道具图"
    ) {
        let mut candidates = BTreeSet::new();
        for n in [first, clean] {
            candidates.extend(native.names.get(n).into_iter().flatten().cloned())
        }
        unique(candidates.into_iter())?
    } else {
        return None;
    };
    Some(it)
}

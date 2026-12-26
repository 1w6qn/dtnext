use super::{
    catalogue,
    inventory::Inventory,
    print_json, rift_orders,
    text::{header_title, story_text, transcript, valid_id},
};
use anyhow::{bail, ensure, Result};
use dtnext_data::resources::sha256;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
};

pub(super) struct Request {
    pub id: String,
    pub bundle: Option<String>,
    pub expected: Option<String>,
    pub source_id: Option<String>,
    pub package: Option<PathBuf>,
    pub raw: bool,
    pub plain: bool,
    pub rift_revisits: bool,
}

struct Script {
    name: String,
    hash: String,
    source: String,
    review: catalogue::Review,
    unique: bool,
}

impl Request {
    pub fn run(self, game_dir: &Path) -> Result<()> {
        let id = self.id.trim();
        ensure!(valid_id(id), "剧情 ID 格式不合法，请从列表选择");
        let inventory = Inventory::open(game_dir)?;
        if let Some(expected) = &self.source_id {
            ensure!(
                *expected == inventory.source_id(),
                "游戏资源已变化，请刷新剧情目录"
            );
        }
        if let Some(name) = self.bundle.as_ref() {
            ensure!(
                inventory.bundles.contains_key(name),
                "剧情资源包未安装或已更新，请重新读取目录"
            );
        }

        let script = self.find(&inventory, id)?;
        self.output(&inventory, script)
    }

    fn find(&self, inventory: &Inventory, id: &str) -> Result<Script> {
        let bundle = self.bundle.as_ref();
        let expected = self.expected.as_deref();
        let lookup_review = self.package.is_some();
        let mut matches = BTreeMap::new();
        let mut named_versions = BTreeSet::new();
        let mut review = catalogue::Review::default();
        for (name, current) in inventory.ordered() {
            let selected = bundle.is_none_or(|wanted| wanted == name);
            if !selected && !lookup_review {
                continue;
            }
            let assets = match inventory.assets(current) {
                Ok(assets) => assets,
                Err(_) if !selected || bundle.is_none() => continue,
                Err(error) => return Err(error),
            };
            for mut asset in assets {
                if (lookup_review && review.observe(&mut asset))
                    || !asset.name.eq_ignore_ascii_case(id)
                {
                    continue;
                }
                let Some((name, source)) = story_text(asset) else {
                    continue;
                };
                let hash = sha256(source.as_bytes());
                if lookup_review {
                    named_versions.insert((name.clone(), hash.clone()));
                }
                if selected && expected.is_none_or(|wanted| wanted.eq_ignore_ascii_case(&hash)) {
                    matches.entry((name, hash)).or_insert(source);
                }
            }
        }
        inventory.verify_manifest()?;
        if matches.keys().any(|(name, _)| name == id) {
            matches.retain(|(name, _), _| name == id);
        }
        ensure!(
            matches.len() <= 1,
            "存在多份同名剧情，请从目录选择对应的 --bundle 和 --sha256"
        );
        let Some(((name, hash), source)) = matches.into_iter().next() else {
            if expected.is_some() {
                bail!("所选剧情已变化或不再可用，请刷新目录");
            }
            bail!("本机资源找不到剧情 {id}，请从目录选择或更新游戏资源");
        };

        Ok(Script {
            name,
            hash,
            source,
            review,
            unique: named_versions.len() == 1,
        })
    }

    fn output(self, inventory: &Inventory, script: Script) -> Result<()> {
        let Script {
            name,
            hash,
            source,
            review,
            unique,
        } = script;
        let source = source.as_str();
        if self.rift_revisits {
            return print_json(&rift_orders::projection(&name, source)?);
        }
        let rendered;
        let view = if self.raw {
            source
        } else {
            rendered = transcript(source);
            &rendered
        };

        if self.plain {
            let mut out = std::io::stdout().lock();
            out.write_all(view.as_bytes())?;
            if !view.ends_with('\n') {
                out.write_all(b"\n")?;
            }

            return Ok(());
        }
        let entries = review.entries(self.package.as_deref())?;
        let entry = if unique {
            entries
                .get(&name.to_ascii_lowercase())
                .and_then(Option::as_ref)
        } else {
            None
        };
        let category = entry.and_then(|row| row.category);
        let title = entry
            .and_then(|row| row.title.as_deref())
            .or_else(|| header_title(source))
            .unwrap_or(&name);
        let current_source = self.source_id.unwrap_or_else(|| inventory.source_id());

        print_json(&json!({
            "id":name,
            "title":title,
            "sha256":hash,
            "sourceId":current_source,
            "category":category,
            "categorySource":category.map(|_| "storyReview"),
            "text":view,
            "raw":self.raw,
            "versionId":inventory.version_id
        }))
    }
}

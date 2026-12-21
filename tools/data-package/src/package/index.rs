mod containers;

use std::fs;
use std::path::Path;

use anyhow::{anyhow, ensure, Context, Result};
use dtnext_data::manifest::{PackageIndex, PackageManifest};

use crate::update;

#[derive(Default)]
pub(crate) struct IndexReport {
    built: usize,
    indexed: usize,
    first_error: Option<anyhow::Error>,
}

impl IndexReport {
    // 独立索引命令保留可用表，发布候选包时要求所有 FBO 成功。
    pub(crate) fn require_complete(self) -> Result<()> {
        if let Some(error) = self.first_error {
            return Err(error);
        }
        ensure!(self.indexed > 0, "no package indexes generated");
        Ok(())
    }
}

pub(crate) fn index_package(package: &Path, schemas_dir: &Path) -> Result<IndexReport> {
    let mut manifest = PackageManifest::load(package)?;
    let mut schemas = containers::load_schemas(schemas_dir)?;
    fs::create_dir_all(package.join("index"))?;

    let mut report = IndexReport::default();
    for table in manifest.tables.iter_mut().filter(|t| t.encoding() == "fbo") {
        let name = &table.name;
        let Some(schema) = schemas.get_mut(name) else {
            dtnext_log::diagnostic!("{name}: no schema, skipped");
            report.first_error.get_or_insert_with(|| anyhow!("missing schema for {name}"));
            continue;
        };
        let fbo = fs::read(package.join(&table.file)).with_context(|| format!("read {name} fbo"))?;
        if name == "gamedata_const" {
            schema.resolve_game_data_consts_layout(&fbo);
        }
        let containers = match containers::build_containers(&fbo, schema) {
            Ok(c) => c,
            Err(err) => {
                dtnext_log::diagnostic!("{name}: index build failed: {err:#}");
                report.first_error.get_or_insert_with(|| {
                    err.context(format!("invalid indexes for {name}"))
                });
                continue;
            }
        };
        let fbo_len = fbo.len();
        drop(fbo);
        let mut indexes = Vec::with_capacity(containers.len());
        for container in containers {
            if container.keys.is_empty() {
                continue;
            }
            let file = format!("index/{}.{}.idx", name, container.field);
            containers::write_index(&container, fbo_len, &package.join(&file))?;
            let extra = table.indexes.iter_mut().flatten()
                .find(|previous| previous.field == container.field)
                .map(|previous| std::mem::take(&mut previous.extra))
                .unwrap_or_default();
            indexes.push(PackageIndex {
                field: container.field,
                key_kind: Some(container.key_kind.name().to_owned()),
                value_type: container.value_type,
                count: Some(container.keys.len()),
                file,
                extra,
            });
        }
        report.built += 1;
        report.indexed += usize::from(!indexes.is_empty());
        table.indexes = (!indexes.is_empty()).then_some(indexes);
    }

    let schema_file = "schema.json";
    let (classes, enums) = containers::write_schema_json(&schemas, &package.join(schema_file))?;

    let (containers_total, entries_total) = manifest.tables.iter()
        .flat_map(|table| table.indexes.iter().flatten())
        .fold((0, 0), |(containers, entries), index| {
            (containers + 1, entries + index.count.unwrap_or(0))
        });
    manifest.index_container_count = Some(containers_total);
    manifest.index_entry_count = Some(entries_total);
    let schema = manifest.schema.get_or_insert_with(Default::default);
    schema.file = Some(schema_file.to_owned());
    schema.classes = Some(classes);
    schema.enums = Some(enums);
    // 发布以文件字节计算哈希，索引清单沿用有序键输出。
    let mut indexed = serde_json::to_value(&manifest)?;
    indexed.sort_all_objects();
    update::write_atomic(&package.join("manifest.json"), &serde_json::to_vec_pretty(&indexed)?)?;
    let skipped = manifest.tables.len() - report.built;
    dtnext_log::diagnostic!(
        "indexed: tables={} containers={} entries={} skipped={} schema_classes={} schema_enums={}",
        report.indexed, containers_total, entries_total, skipped, classes, enums
    );
    Ok(report)
}

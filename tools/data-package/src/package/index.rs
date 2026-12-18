mod containers;

use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use dtnext_data::manifest::{PackageIndex, PackageManifest};

use crate::update;

enum FboIndexes {
    Built(usize),
    MissingSchema,
    Failed(anyhow::Error),
}

pub(crate) struct IndexReport {
    tables: Vec<(String, FboIndexes)>,
}

impl IndexReport {
    pub(crate) fn require_complete(self) -> Result<()> {
        let mut containers = 0;
        for (name, result) in self.tables {
            match result {
                FboIndexes::Built(count) => containers += count,
                FboIndexes::MissingSchema => bail!("missing schema for {name}"),
                FboIndexes::Failed(error) => {
                    return Err(error).with_context(|| format!("invalid indexes for {name}"));
                }
            }
        }
        if containers == 0 {
            bail!("no package indexes generated");
        }
        Ok(())
    }
}

pub(crate) fn index_package(package: &Path, schemas_dir: &Path) -> Result<IndexReport> {
    let mut manifest = PackageManifest::load(package)?;
    let mut schemas = containers::load_schemas(schemas_dir)?;
    fs::create_dir_all(package.join("index"))?;

    let mut report = IndexReport { tables: Vec::new() };
    for table in manifest.tables.iter_mut().filter(|t| t.encoding() == "fbo") {
        let name = &table.name;
        let schema = match schemas.get_mut(name) {
            Some(s) => s,
            None => {
                dtnext_log::diagnostic!("{name}: no schema, skipped");
                report.tables.push((name.clone(), FboIndexes::MissingSchema));
                continue;
            }
        };
        let fbo = fs::read(package.join(&table.file)).with_context(|| format!("read {name} fbo"))?;
        if name == "gamedata_const" {
            schema.resolve_game_data_consts_layout(&fbo);
        }
        let containers = match containers::build_containers(&fbo, schema) {
            Ok(c) => c,
            Err(err) => {
                dtnext_log::diagnostic!("{name}: index build failed: {err:#}");
                report.tables.push((name.clone(), FboIndexes::Failed(err)));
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
            let count = containers::write_index(&container, fbo_len, &package.join(&file))?;
            let extra = table.indexes.iter_mut().flatten()
                .find(|previous| previous.field == container.field)
                .map(|previous| std::mem::take(&mut previous.extra))
                .unwrap_or_default();
            indexes.push(PackageIndex {
                field: container.field,
                key_kind: Some(container.key_kind.to_owned()),
                value_type: container.value_type,
                count: Some(count),
                file,
                extra,
            });
        }
        report.tables.push((name.clone(), FboIndexes::Built(indexes.len())));
        table.indexes = (!indexes.is_empty()).then_some(indexes);
    }

    // 运行期解码用的合并 schema（类字段表 + 枚举名表）落到包根目录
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
    let built = report.tables.iter().filter_map(|(_, result)| match result {
        FboIndexes::Built(count) => Some(*count),
        _ => None,
    });
    let skipped = manifest.tables.len() - built.clone().count();
    let tables_indexed = built.filter(|count| *count > 0).count();
    dtnext_log::diagnostic!(
        "indexed: tables={} containers={} entries={} skipped={} schema_classes={} schema_enums={}",
        tables_indexed, containers_total, entries_total, skipped, classes, enums
    );
    Ok(report)
}

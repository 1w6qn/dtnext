mod containers;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{ensure, Context, Result};
use dtnext_data::manifest::{PackageIndex, PackageManifest, PackageTable};
use dtnext_data::schema::{resolve_table_layout, ClassSpecs};

use crate::{tables::TableSchema, update};

enum Schemas<'a> {
    PerTable(&'a mut BTreeMap<String, TableSchema>),
    Release(&'a mut ClassSpecs),
}

fn index_table(
    package: &Path,
    table: &mut PackageTable,
    root: &str,
    classes: &mut ClassSpecs,
) -> Result<()> {
    let name = &table.name;
    let fbo = fs::read(package.join(&table.file)).with_context(|| format!("read {name} fbo"))?;
    resolve_table_layout(name, &fbo, classes);
    let containers = containers::build_containers(&fbo, root, classes)?;
    let fbo_len = fbo.len();
    drop(fbo);
    let mut indexes = Vec::with_capacity(containers.len());
    for container in containers {
        let file = format!("index/{}.{}.idx", name, container.field);
        containers::write_index(&container, fbo_len, &package.join(&file))?;
        let extra = table
            .indexes
            .iter_mut()
            .flatten()
            .find(|previous| previous.field == container.field)
            .map(|previous| std::mem::take(&mut previous.extra))
            .unwrap_or_default();
        indexes.push(PackageIndex {
            field: container.field,
            key_kind: Some(container.key_kind.name().to_owned()),
            value_type: container.value_type,
            count: Some(container.entries.len()),
            file,
            extra,
        });
    }
    table.indexes = (!indexes.is_empty()).then_some(indexes);
    Ok(())
}

fn write_indexes(
    package: &Path,
    manifest: &mut PackageManifest,
    mut schemas: Schemas<'_>,
) -> Result<()> {
    fs::create_dir_all(package.join("index"))?;
    for table in manifest.tables.iter_mut().filter(|t| t.encoding() == "fbo") {
        let name = &table.name;
        let (root, classes) = match &mut schemas {
            Schemas::PerTable(all) => {
                let schema = all
                    .get_mut(name)
                    .with_context(|| format!("missing schema for {name}"))?;
                (schema.root.as_str(), &mut schema.tables)
            }
            Schemas::Release(classes) => {
                let root = dtnext_data::tables::root_class(name)
                    .with_context(|| format!("unknown FBO root for {name}"))?;
                (root, &mut **classes)
            }
        };
        index_table(package, table, root, classes)
            .with_context(|| format!("rebuild indexes for {}", table.name))?;
    }

    let (containers_total, entries_total) = manifest
        .tables
        .iter()
        .flat_map(|table| table.indexes.iter().flatten())
        .fold((0, 0), |(containers, entries), index| {
            (containers + 1, entries + index.count.unwrap_or(0))
        });
    ensure!(containers_total > 0, "no package indexes generated");
    manifest.index_container_count = Some(containers_total);
    manifest.index_entry_count = Some(entries_total);
    dtnext_log::diagnostic!("indexed: containers={containers_total} entries={entries_total}");
    Ok(())
}

pub(crate) fn rebuild_indexes(
    package: &Path,
    manifest: &mut PackageManifest,
    classes: &mut ClassSpecs,
) -> Result<()> {
    write_indexes(package, manifest, Schemas::Release(classes))
}

pub(crate) fn index_package(package: &Path, schemas_dir: &Path) -> Result<()> {
    let mut manifest = PackageManifest::load(package)?;
    let mut schemas = containers::load_schemas(schemas_dir)?;
    write_indexes(package, &mut manifest, Schemas::PerTable(&mut schemas))?;

    let schema_file = "schema.json";
    let (classes, enums) = containers::write_schema_json(&schemas, &package.join(schema_file))?;
    let schema = manifest.schema.get_or_insert_with(Default::default);
    schema.file = Some(schema_file.to_owned());
    schema.classes = Some(classes);
    schema.enums = Some(enums);
    // 发布以文件字节计算哈希，索引清单沿用有序键输出。
    let mut indexed = serde_json::to_value(&manifest)?;
    indexed.sort_all_objects();
    update::write_atomic(
        &package.join("manifest.json"),
        &serde_json::to_vec_pretty(&indexed)?,
    )?;
    Ok(())
}

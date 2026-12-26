mod containers {
    use dtnext_data::fbo::{field_pos, read_int, read_table, read_vec, root_table, string_bytes};
    use dtnext_data::index::{encode_index, KeyKind, Pair};
    use dtnext_data::schema::{is_key_value, parse_kind, FieldSpec as Field};
    use dtnext_data::tables::root_class;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result, ensure};

    use crate::tables::TableSchema;

    pub fn load_schemas(dir: &Path) -> Result<BTreeMap<String, TableSchema>> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for entry in
            std::fs::read_dir(dir).with_context(|| format!("read schema dir {}", dir.display()))?
        {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                paths.push(path);
            }
        }
        paths.sort();

        let mut out = BTreeMap::new();
        for path in paths {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .with_context(|| format!("invalid schema file name {}", path.display()))?;
            let bytes =
                std::fs::read(&path).with_context(|| format!("read schema {}", path.display()))?;
            let schema: TableSchema = dtnext_json::from_slice(&bytes)
                .with_context(|| format!("parse schema {}", path.display()))?;
            if let Some(expected) = root_class(name) {
                ensure!(
                    schema.root == expected,
                    "schema {name} has root {}, expected {expected}",
                    schema.root
                );
            }
            for (class, fields) in &schema.tables {
                for field in fields {
                    field
                        .validate(class)
                        .with_context(|| format!("schema {name}"))?;
                }
            }
            out.insert(name.to_owned(), schema);
        }
        Ok(out)
    }

    /// 同名类或枚举可能跨表冲突，按 schema 文件名排序后取首份定义。
    pub fn write_schema_json(
        schemas: &BTreeMap<String, TableSchema>,
        out_path: &Path,
    ) -> Result<(usize, usize)> {
        let mut classes: BTreeMap<&str, &Vec<Field>> = BTreeMap::new();
        let mut enums = BTreeMap::new();
        for schema in schemas.values() {
            for (class, fields) in &schema.tables {
                classes.entry(class.as_str()).or_insert(fields);
            }
            for (name, members) in &schema.enums {
                enums
                    .entry(name.as_str())
                    .or_insert_with(|| members.clone());
            }
        }

        enums.retain(|name, members| dtnext_data::enums::retain_enum(name, members));

        #[derive(serde::Serialize)]
        struct SchemaDoc<'a> {
            classes: BTreeMap<&'a str, &'a Vec<Field>>,
            enums: BTreeMap<&'a str, BTreeMap<String, i64>>,
            version: u32,
        }
        let doc = SchemaDoc {
            classes,
            enums,
            version: 1,
        };
        std::fs::write(out_path, serde_json::to_vec(&doc)?)
            .with_context(|| format!("write schema json {}", out_path.display()))?;
        Ok((doc.classes.len(), doc.enums.len()))
    }

    fn index_string(buf: &[u8], offset: usize) -> Option<String> {
        Some(String::from_utf8_lossy(string_bytes(buf, offset)?).into_owned())
    }

    pub struct Container {
        pub field: String,
        pub key_kind: KeyKind,
        pub value_type: String,
        pub entries: Vec<(Vec<u8>, u32)>,
    }

    enum IndexSource<'a> {
        Record(Vec<&'a Field>),
        Pair {
            key_slot: usize,
            key_kind: KeyKind,
            indirect_value_slot: Option<usize>,
        },
    }

    impl<'a> IndexSource<'a> {
        fn for_class(ty: &str, fields: &'a [Field]) -> Result<Option<Self>> {
            if !is_key_value(ty) {
                let mut candidates: Vec<_> = fields.iter().filter(|f| f.ty == "string").collect();
                // 同优先级沿用 schema 声明顺序。
                candidates.sort_by_key(|f| !f.name.to_ascii_lowercase().ends_with("id"));
                return Ok(Some(Self::Record(candidates)));
            }
            Ok(Pair::from_fields(ty, fields)?.map(|pair| Self::Pair {
                key_slot: pair.key_slot,
                key_kind: pair.key_kind,
                indirect_value_slot: (!parse_kind(&pair.value.ty).0.is_inline()).then_some(pair.value.slot),
            }))
        }

        fn key_kind(&self) -> KeyKind {
            match self {
                Self::Record(_) => KeyKind::Utf8,
                Self::Pair { key_kind, .. } => *key_kind,
            }
        }

        fn entry(&self, buf: &[u8], pos: usize) -> Option<(String, usize)> {
            match self {
                Self::Record(candidates) => {
                    let key = candidates.iter().find_map(|field| {
                        let offset = field_pos(buf, pos, field.slot)?;
                        index_string(buf, offset).filter(|key| !key.is_empty())
                    })?;
                    Some((key, pos))
                }
                Self::Pair {
                    key_slot,
                    key_kind,
                    indirect_value_slot,
                } => {
                    let key_pos = field_pos(buf, pos, *key_slot);
                    let key = match key_kind {
                        KeyKind::Utf8 => index_string(buf, key_pos?)?,
                        KeyKind::U32 => match key_pos {
                            Some(offset) => read_int(buf, offset, 4)?,
                            None => 0,
                        }
                        .to_string(),
                    };
                    // 内联零值可省略整个 Value 槽，索引统一指向键值对表。
                    let target = match indirect_value_slot {
                        Some(slot) => read_table(buf, field_pos(buf, pos, *slot)?)?,
                        None => pos,
                    };
                    Some((key, target))
                }
            }
        }
    }

    pub fn build_containers(fbo: &[u8], schema: &TableSchema) -> Result<Vec<Container>> {
        let root_pos = root_table(fbo).context("invalid FBO root table")?;
        let root_fields = schema
            .tables
            .get(&schema.root)
            .with_context(|| format!("schema root {} not found", schema.root))?;

        let mut out = Vec::new();
        for field in root_fields {
            let Some(ty) = field.ty.strip_prefix("vec:") else {
                continue;
            };
            if !is_key_value(ty) && !ty.starts_with("clz_") {
                continue;
            }
            let Some(field_off) = field_pos(fbo, root_pos, field.slot) else {
                continue;
            };
            let (len, base) = read_vec(fbo, field_off)
                .with_context(|| format!("invalid vector {}", field.name))?;
            ensure!(
                len <= (fbo.len() - base) / 4,
                "truncated vector {}",
                field.name
            );

            let fields = schema
                .tables
                .get(ty)
                .with_context(|| format!("{} references missing schema class {ty}", field.name))?;
            let Some(source) = IndexSource::for_class(ty, fields)? else {
                continue;
            };
            let mut entries = Vec::with_capacity(len);
            for i in 0..len {
                let Some(elem_pos) = read_table(fbo, base + 4 * i) else {
                    continue;
                };
                if let Some((key, offset)) = source.entry(fbo, elem_pos) {
                    let offset = u32::try_from(offset).context("DPI1 record offset exceeds u32")?;
                    entries.push((key.into_bytes(), offset));
                }
            }
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            out.push(Container {
                field: field.name.clone(),
                key_kind: source.key_kind(),
                value_type: ty.to_string(),
                entries,
            });
        }
        Ok(out)
    }

    pub fn write_index(container: &Container, fbo_len: usize, out_path: &Path) -> Result<()> {
        let bytes = encode_index(&container.entries, container.key_kind, fbo_len as u64)?;
        std::fs::write(out_path, bytes)?;
        Ok(())
    }
}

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
            report
                .first_error
                .get_or_insert_with(|| anyhow!("missing schema for {name}"));
            continue;
        };
        let fbo =
            fs::read(package.join(&table.file)).with_context(|| format!("read {name} fbo"))?;
        dtnext_data::schema::resolve_table_layout(name, &fbo, &mut schema.tables);
        let containers = match containers::build_containers(&fbo, schema) {
            Ok(c) => c,
            Err(err) => {
                dtnext_log::diagnostic!("{name}: index build failed: {err:#}");
                report
                    .first_error
                    .get_or_insert_with(|| err.context(format!("invalid indexes for {name}")));
                continue;
            }
        };
        let fbo_len = fbo.len();
        drop(fbo);
        let mut indexes = Vec::with_capacity(containers.len());
        for container in containers {
            if container.entries.is_empty() {
                continue;
            }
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
        report.built += 1;
        report.indexed += usize::from(!indexes.is_empty());
        table.indexes = (!indexes.is_empty()).then_some(indexes);
    }

    let schema_file = "schema.json";
    let (classes, enums) = containers::write_schema_json(&schemas, &package.join(schema_file))?;

    let (containers_total, entries_total) = manifest
        .tables
        .iter()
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
    update::write_atomic(
        &package.join("manifest.json"),
        &serde_json::to_vec_pretty(&indexed)?,
    )?;
    let skipped = manifest.tables.len() - report.built;
    dtnext_log::diagnostic!(
        "indexed: tables={} containers={} entries={} skipped={} schema_classes={} schema_enums={}",
        report.indexed,
        containers_total,
        entries_total,
        skipped,
        classes,
        enums
    );
    Ok(report)
}

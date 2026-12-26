mod layout;

use anyhow::{anyhow, bail, ensure, Context, Result};
use dtnext_data::schema::{ClassSpecs, FieldSpec};
use il2cpp_metadata::{Metadata, PeFile, RuntimeView, TypeDef};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

const ACTIVITY_ROOT: &str = "Torappu.ActivityTable";
const RULES: &[(&[&str], &str)] = &[
    (&[], "AutoChessData"),
    (&["Activity"], "DefaultAutoChessData"),
];

#[derive(Clone, Debug)]
struct Ty(String, Vec<Ty>);
impl Ty {
    fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if let Some(elem) = text.strip_suffix("[]") {
            return Ok(Self("[]".into(), vec![Self::parse(elem)?]));
        }
        let Some((name, body)) = text.split_once('<') else {
            ensure!(
                !text.is_empty() && !text.contains(['>', ',']),
                "invalid native type {text}"
            );
            return Ok(Self(text.into(), Vec::new()));
        };
        let body = body.strip_suffix('>').context("incomplete generic type")?;
        let mut start = 0;
        let mut depth = 0usize;
        let mut args = Vec::new();
        for (i, ch) in body.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => depth = depth.checked_sub(1).context("unbalanced native type")?,
                ',' if depth == 0 => {
                    args.push(Self::parse(&body[start..i])?);
                    start = i + 1;
                }
                _ => {}
            }
        }
        ensure!(depth == 0, "unbalanced native type");
        args.push(Self::parse(&body[start..])?);
        Ok(Self(name.into(), args))
    }
    fn bind(&self, vars: &HashMap<String, Ty>) -> Self {
        if self.1.is_empty() {
            if let Some(t) = vars.get(&self.0) {
                return t.clone();
            }
        }
        Self(
            self.0.clone(),
            self.1.iter().map(|s| s.bind(vars)).collect(),
        )
    }
}
fn spec(name: String, ty: String, slot: usize) -> FieldSpec {
    FieldSpec { name, ty, slot }
}
fn pascal(name: &str) -> Result<String> {
    let mut c = name.chars();
    let first = c.next().context("empty native field")?;
    Ok(first.to_uppercase().chain(c).collect())
}
fn class_key(name: &str) -> String {
    format!("clz_{}", name.replace('.', "_"))
}

struct Compiler<'m, 'p> {
    md: &'m Metadata,
    view: RuntimeView<'p>,
    types: HashMap<String, usize>,
    collisions: HashSet<String>,
    fields: BTreeMap<String, Vec<FieldSpec>>,
    enums: BTreeMap<String, BTreeMap<String, i64>>,
    defaults: HashMap<usize, (i32, usize)>,
}
impl<'m, 'p> Compiler<'m, 'p> {
    fn new(md: &'m Metadata, pe: &'p PeFile) -> Result<Self> {
        let view = RuntimeView::open(pe, md)?;
        let mut types = HashMap::new();
        let mut collisions = HashSet::new();
        for (idx, ty) in md.types().iter().enumerate() {
            let name = view
                .declaration_name(md, ty, 0)
                .map_err(|msg| anyhow!(msg))?;
            if types.insert(name.clone(), idx).is_some() {
                collisions.insert(name);
            }
        }
        let blob = md
            .section_bytes("fieldDefaultValues")
            .context("missing field defaults")?;
        ensure!(blob.len() % 12 == 0, "invalid field defaults");
        let defaults = blob
            .chunks_exact(12)
            .filter_map(|r| {
                let value = |i| i32::from_le_bytes(r[i..i + 4].try_into().unwrap());
                Some((
                    usize::try_from(value(0)).ok()?,
                    (value(4), usize::try_from(value(8)).ok()?),
                ))
            })
            .collect();
        Ok(Self {
            md,
            view,
            types,
            collisions,
            fields: BTreeMap::new(),
            enums: BTreeMap::new(),
            defaults,
        })
    }
    fn definition(&self, name: &str) -> Result<&'m TypeDef> {
        ensure!(
            !self.collisions.contains(name),
            "ambiguous native type {name}"
        );
        Ok(&self.md.types()[*self
            .types
            .get(name)
            .with_context(|| format!("missing native type {name}"))?])
    }
    fn type_ref(&self, index: i32) -> Result<Ty> {
        Ty::parse(
            &self
                .view
                .qualified_type_name(self.md, index)
                .map_err(|msg| anyhow!(msg))?,
        )
    }
    fn vector(&mut self, elem: String, nested: bool) -> String {
        let vec = format!("vec:{elem}");
        if !nested {
            return vec;
        }
        let name = format!("list_{elem}");
        self.fields
            .entry(name.clone())
            .or_insert_with(|| vec![spec("Items".into(), vec, 4)]);
        name
    }
    fn vars(&self, def: &TypeDef, args: &[Ty]) -> Result<HashMap<String, Ty>> {
        if args.is_empty() {
            return Ok(HashMap::new());
        }
        let generics = self
            .md
            .generic_containers()
            .get(usize::try_from(def.generic_container_index)?)
            .context("missing native generic")?;
        ensure!(
            usize::try_from(generics.type_argc)? == args.len(),
            "generic arity mismatch"
        );
        let i = usize::try_from(generics.generic_parameter_start)?;
        let params = self
            .md
            .generic_parameters()
            .get(i..i + args.len())
            .context("missing generic parameters")?;
        params
            .iter()
            .zip(args)
            .map(|(p, v)| Ok((self.md.string(p.name_index)?.into(), v.clone())))
            .collect()
    }
    fn dictionary(&mut self, k: &Ty, v: &Ty, element: bool, depth: usize) -> Result<String> {
        let k = self.convert(k, false, depth + 1)?;
        let v = self.convert(v, false, depth + 1)?;
        let pair = format!("dict__{k}__{v}");
        self.fields
            .entry(pair.clone())
            .or_insert_with(|| vec![spec("Key".into(), k, 4), spec("Value".into(), v, 6)]);
        Ok(self.vector(pair, element))
    }
    fn convert(&mut self, ty: &Ty, element: bool, depth: usize) -> Result<String> {
        ensure!(depth <= 64, "resource type nesting exceeds limit");
        match ty.0.as_str() {
            "bool" | "string" | "short" | "ushort" | "int" | "uint" | "long" | "ulong"
            | "float" | "double" => return Ok(ty.0.clone()),
            "sbyte" => return Ok("byte".into()),
            "byte" => return Ok("ubyte".into()),
            "[]" | "System.Collections.Generic.List`1" => {
                let [e] = ty.1.as_slice() else {
                    bail!("invalid list element");
                };
                if e.0 == "System.Collections.Generic.KeyValuePair`2" {
                    let [key, value] = e.1.as_slice() else {
                        bail!("invalid list dictionary");
                    };
                    return self.dictionary(key, value, element, depth);
                }
                let field = self.convert(e, true, depth + 1)?;
                return Ok(self.vector(field, element));
            }
            "System.Collections.Generic.Dictionary`2" => {
                let [key, value] = ty.1.as_slice() else {
                    bail!("invalid dictionary");
                };
                return self.dictionary(key, value, element, depth);
            }
            _ => {}
        }
        let def = self.definition(&ty.0)?;
        if def.is_enum() {
            let key = format!("enum__{}", ty.0.replace('.', "_"));
            if !self.enums.contains_key(&key) {
                let rows = self
                    .md
                    .fields_of(def)
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| self.md.field_name(f) != "value__")
                    .map(|(i, f)| {
                        let index = usize::try_from(def.field_start)? + i;
                        let &(native, at) =
                            self.defaults.get(&index).context("missing enum literal")?;
                        let raw = self
                            .md
                            .section_bytes("fieldAndParameterDefaultValueData")
                            .and_then(|b| b.get(at..))
                            .context("invalid enum literal")?;
                        let value =
                            enum_int(self.view.read_type(u32::try_from(native)?)?.kind, raw)?;
                        Ok((self.md.field_name(f).to_owned(), value))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?;
                self.enums.insert(key, rows);
            }
            let storage = self
                .md
                .fields_of(def)
                .iter()
                .find(|f| self.md.field_name(f) == "value__")
                .context("missing enum storage")?;
            let underlying = self.type_ref(storage.type_index)?;
            return match underlying.0.as_str() {
                "int" => Ok("enum".into()),
                _ => self.convert(&underlying, false, depth + 1),
            };
        }
        let vars = self.vars(def, &ty.1)?;
        let parent = self.type_ref(def.parent_type_index)?.bind(&vars);
        let mut columns = Vec::new();
        for f in self.md.fields_of(def) {
            let attr = self.view.read_type(u32::try_from(f.type_index)?)?.attrs;
            if attr & 7 != 6 || attr & (0x10 | 0x20 | 0x40 | 0x80) != 0 {
                continue;
            }
            columns.push((
                pascal(self.md.field_name(f))?,
                self.type_ref(f.type_index)?.bind(&vars),
            ));
        }
        if columns.is_empty()
            && (parent.0.starts_with("System.Collections.Generic.") || !ty.1.is_empty())
        {
            return self.convert(&parent, element, depth + 1);
        }
        ensure!(
            ty.1.is_empty(),
            "unsupported non-collection generic {}",
            ty.0
        );
        let key = class_key(&ty.0);
        if !self.fields.contains_key(&key) {
            self.fields.insert(key.clone(), Vec::new());
            let mut fields = Vec::new();
            for (name, t) in columns {
                let converted = self
                    .convert(&t, false, depth + 1)
                    .with_context(|| format!("{}.{name}", ty.0))?;
                fields.push(spec(name, converted, 4 + 2 * fields.len()));
            }
            self.fields.insert(key.clone(), fields);
        }
        Ok(key)
    }
    fn field(&self, owner: &str, name: &str) -> Result<Ty> {
        let def = self.definition(owner)?;
        let f = self
            .md
            .fields_of(def)
            .iter()
            .find(|f| pascal(self.md.field_name(f)).is_ok_and(|n| n == name))
            .with_context(|| format!("missing resource declaration {owner}.{name}"))?;
        self.type_ref(f.type_index)
    }
}

fn enum_int(kind: u8, b: &[u8]) -> Result<i64> {
    use il2cpp_metadata::registry::type_kind::*;
    let first = *b.first().context("empty enum literal")?;
    let v = match kind {
        I1 => first as i8 as i64,
        U1 => first as i64,
        I2 => i16::from_le_bytes(b.get(..2).context("short enum")?.try_into()?) as i64,
        U2 => u16::from_le_bytes(b.get(..2).context("short enum")?.try_into()?) as i64,
        I8 => i64::from_le_bytes(b.get(..8).context("short enum")?.try_into()?),
        U8 => i64::try_from(u64::from_le_bytes(
            b.get(..8).context("short enum")?.try_into()?,
        ))?,
        I4 | U4 => {
            let u = match first {
                0..=0x7f => first.into(),
                0x80..=0xbf => u32::from(u16::from_be_bytes([
                    first & 0x3f,
                    *b.get(1).context("short enum")?,
                ])),
                0xc0..=0xdf => u32::from_be_bytes([
                    first & 0x1f,
                    *b.get(1).context("short enum")?,
                    *b.get(2).context("short enum")?,
                    *b.get(3).context("short enum")?,
                ]),
                0xf0 => u32::from_le_bytes(b.get(1..5).context("short enum")?.try_into()?),
                0xfe => u32::MAX - 1,
                0xff => u32::MAX,
                _ => bail!("invalid enum literal"),
            };
            if kind == I4 {
                i64::from((u >> 1) as i32 ^ -((u & 1) as i32))
            } else {
                i64::from(u)
            }
        }
        _ => bail!("non-integral enum literal"),
    };
    Ok(v)
}
fn resolve(
    classes: &mut ClassSpecs,
    enums: &mut BTreeMap<String, BTreeMap<String, i64>>,
    game: &Path,
    client: Option<&str>,
) -> Result<()> {
    let md = Metadata::open(game.join("Arknights_Data/il2cpp_data/Metadata/global-metadata.dat"))?;
    let pe = PeFile::open(game.join("GameAssembly.dll"))?;
    let mut compiler = Compiler::new(&md, &pe)?;
    for &(path, name) in RULES {
        let mut owner = ACTIVITY_ROOT.to_owned();
        for &p in path {
            owner = compiler.field(&owner, p)?.0;
        }
        let ty = compiler.field(&owner, name)?;
        let field = classes
            .get_mut(&class_key(&owner))
            .and_then(|items| items.iter_mut().find(|f| f.name == name))
            .with_context(|| format!("missing resource schema {owner}.{name}"))?;
        field.ty = compiler.convert(&ty, false, 0)?;
    }
    classes.extend(std::mem::take(&mut compiler.fields));
    if client == Some("2.8.01") {
        layout::align_v080(classes)?;
    }
    compiler.refine_integers(classes)?;
    enums.extend(compiler.enums);
    Ok(())
}

#[derive(serde::Deserialize, serde::Serialize)]
struct SchemaFile {
    classes: ClassSpecs,
    #[serde(default)]
    enums: BTreeMap<String, BTreeMap<String, i64>>,
    version: u32,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}
fn rebuild_package(
    package: &Path,
    game: &Path,
    client: Option<&str>,
    rebuild_indexes: bool,
) -> Result<()> {
    let mut desc = dtnext_data::manifest::PackageManifest::load(package)?;
    let sf = desc.schema_file().to_owned();
    let mut schema: SchemaFile = dtnext_json::from_slice(&std::fs::read(package.join(&sf))?)?;
    ensure!(schema.version == 1, "unsupported schema version");
    if rebuild_indexes {
        // 旧包可能仍用上一版本的槽。先还原表根，才能按同名客户端字段校正类型。
        use dtnext_data::tables::{GAME_DATA_TABLE, MEDAL_TABLE};
        for table in &desc.tables {
            if matches!(table.name.as_str(), GAME_DATA_TABLE | MEDAL_TABLE) {
                let bytes = std::fs::read(package.join(&table.file))?;
                dtnext_data::schema::resolve_table_layout(&table.name, &bytes, &mut schema.classes);
            }
        }
    }
    resolve(&mut schema.classes, &mut schema.enums, game, client)?;
    if rebuild_indexes {
        crate::package::rebuild_indexes(package, &mut desc, &mut schema.classes)?;
    }
    schema
        .enums
        .retain(|name, rows| dtnext_data::enums::retain_enum(name, rows));
    let info = desc
        .schema
        .as_mut()
        .context("missing package schema metadata")?;
    info.classes = Some(schema.classes.len());
    info.enums = Some(schema.enums.len());
    let mut indexed = serde_json::to_value(desc)?;
    indexed.sort_all_objects();
    super::write_atomic(&package.join(&sf), &serde_json::to_vec(&schema)?)?;
    super::write_atomic(
        &package.join("manifest.json"),
        &serde_json::to_vec_pretty(&indexed)?,
    )
}

// An installed build must not publish an edition with native Stronghold data
// that its generated generic schema cannot decode.
pub(super) fn ensure_installed_catalog(
    package: &Path,
    game: &Path,
    client: Option<&str>,
) -> Result<bool> {
    {
        let pkg = dtnext_data::Package::open_tables(package, &["activity_table"])?;
        if dtnext_rules::autochess::AutoChessData::load(&pkg).is_some() {
            return Ok(false);
        }
        let has_catalog = pkg.root("activity_table").is_some_and(|root| {
            root.has("AutoChessData")
                && root
                    .table("Activity")
                    .is_some_and(|activity| activity.has("DefaultAutoChessData"))
        });
        if !has_catalog {
            return Ok(false);
        }
    }
    verify_client(game, client)?;
    rebuild_package(package, game, client, false)?;
    verify_catalog(package)?;
    Ok(true)
}

fn verify_catalog(package: &Path) -> Result<()> {
    let pkg = dtnext_data::Package::open(package)?;
    dtnext_rules::autochess::AutoChessData::load(&pkg)
        .context("native Stronghold catalogue cannot be decoded with the reconstructed schema")?;
    Ok(())
}

fn verify_client(game: &Path, expected: Option<&str>) -> Result<()> {
    let pc =
        super::installed::read_file(&game.join("Arknights_Data/globalgamemanagers"), 16 << 20)?;
    let pattern = regex::bytes::Regex::new(
        r"(?-u)\x01\x00\x01\x01\x01\x00\x00\x00([\x05-\x10])\x00\x00\x00([0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00",
    )?;
    let versions: std::collections::BTreeSet<_> = pattern
        .captures_iter(&pc)
        .filter(|c| usize::from(c[1][0]) == c[2].len())
        .map(|c| std::str::from_utf8(&c[2]).unwrap().to_owned())
        .collect();
    ensure!(
        versions.len() == 1 && versions.first().map(String::as_str) == expected,
        "installed client version does not match content package"
    );
    Ok(())
}

pub(crate) fn reindex(root: &Path, id: &str, game: &Path) -> Result<()> {
    use dtnext_data::{manifest::PackageManifest, resources};
    use std::fs;
    let game = game.canonicalize()?;
    let root = root.canonicalize()?;
    super::installed::ensure_output_outside(&game, &root)?;
    let _lock = super::lock_directory(&root, "资源库正在使用，未更改发布")?;
    let source = resources::load_release(&root, id)?;
    let mut manifest = source.manifest;
    verify_client(&game, manifest.client_version.as_deref())?;
    // Read gameplay from this immutable release, not from the installation's active hot update.
    ensure!(
        manifest.files.contains_key("version.json"),
        "源发布缺少版本信息"
    );
    let source_version: serde_json::Value =
        dtnext_json::from_slice(&fs::read(source.root.join("version.json"))?)?;
    ensure!(
        source_version["resVersion"].as_str() == manifest.res_version.as_deref()
            && source_version["clientVersion"].as_str() == manifest.client_version.as_deref(),
        "源发布资源版本不一致"
    );
    let pkg = manifest
        .package
        .as_deref()
        .context("源发布没有内容包")?
        .to_owned();
    let package_manifest = PackageManifest::load(&source.root.join(&pkg))?;
    let staging = tempfile::Builder::new()
        .prefix(".staging-index-")
        .tempdir_in(&root)?;
    // 旧索引可有共享硬链接。暂存目录只继承原表和其余资源，索引全集从 FBO 生成。
    for index in package_manifest
        .tables
        .iter()
        .flat_map(|t| t.indexes.iter().flatten())
    {
        manifest.files.remove(&format!("{pkg}/{}", index.file));
    }
    for name in manifest.files.keys() {
        let dest = staging.path().join(name);
        fs::create_dir_all(dest.parent().context("invalid artifact path")?)?;
        let src = source.root.join(name);
        if fs::hard_link(&src, &dest).is_err() {
            fs::copy(src, dest)?;
        }
    }
    let package = staging.path().join(&pkg);
    rebuild_package(&package, &game, manifest.client_version.as_deref(), true)?;
    verify_catalog(&package)?;
    let artifacts = crate::package::verify(&package)?;
    if manifest.files.contains_key("excel-input.json") {
        let path = staging.path().join("excel-input.json");
        let mut inputs: serde_json::Value = dtnext_json::from_slice(&fs::read(&path)?)?;
        let object = inputs.as_object_mut().context("invalid excel inputs")?;
        object.insert("schema_resolution".into(), super::SCHEMA_RESOLUTION.into());
        let schema_hash = artifacts
            .get(package_manifest.schema_file())
            .context("missing verified schema")?;
        object.insert("native_rules_schema".into(), schema_hash.clone().into());
        let bytes = serde_json::to_vec(&inputs)?;
        super::write_atomic(&path, &bytes)?;
        manifest
            .files
            .insert("excel-input.json".into(), resources::sha256(&bytes));
    }
    manifest.files.extend(
        artifacts
            .into_iter()
            .map(|(name, hash)| (format!("{pkg}/{name}"), hash)),
    );

    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let replacement = resources::sha256(&bytes);
    fs::write(staging.path().join("release.json"), bytes)?;
    let candidate = super::install_candidate(
        &root,
        super::Candidate {
            stage: staging,
            id: replacement,
        },
    )?;
    super::report_candidate(None, &candidate, Some(id))
}

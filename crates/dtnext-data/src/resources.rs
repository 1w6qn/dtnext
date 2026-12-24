//! 不可变资源发布。current.json 只保存 release.json 的 SHA-256，校验后才供启动使用。
mod storage {
    //! Share *bytes* between immutable releases. Keep every descriptor and every
    //! original path: sharing an object never changes a replay's release id.
    use super::{read_release_manifest, safe_relative, validate_release_id, Manifest};
    use anyhow::{ensure, Context, Result};
    use sha2::{Digest, Sha256};
    use std::{
        collections::BTreeMap,
        fs, io,
        path::{Path, PathBuf},
    };

    fn identical(file: &Path, expected: &str, length: u64) -> bool {
        let check = || -> Result<bool> {
            ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file);
            let mut source = fs::File::open(file)?;
            if source.metadata()?.len() != length {
                return Ok(false);
            }
            let mut hash = Sha256::new();
            io::copy(&mut source, &mut hash)?;
            Ok(format!("{:x}", hash.finalize()) == expected)
        };
        check().unwrap_or(false)
    }

    /// May only replace files inside a newly-created, unpublished candidate.
    /// Caller still verifies the entire staged release after linking and before
    /// committing it. Unsupported hard links (e.g. FAT) leave the private copy.
    pub fn share_candidate_files(
        root: &Path,
        stage: &Path,
        manifest: &Manifest,
    ) -> Result<(usize, u64)> {
        let canonical = root.canonicalize()?;
        let releases = canonical.join("releases");
        let stage = stage.canonicalize()?;
        let name = stage
            .file_name()
            .and_then(|s| s.to_str())
            .context("资源暂存目录无效")?;
        ensure!(
            (stage.parent() == Some(&canonical) && name.starts_with(".staging-"))
                || (stage.parent() == Some(&releases) && name.starts_with(".desktop-import-")),
            "只能在本次尚未发布的暂存目录中合并资源"
        );

        let mut pool: BTreeMap<String, PathBuf> = BTreeMap::new();
        if releases.try_exists()? {
            ensure!(
                releases.canonicalize()? == releases,
                "资源库不能指向其他位置"
            );
            for peer in fs::read_dir(&releases)?.flatten() {
                let dir = peer.path();
                let id = peer.file_name();
                let Some(id) = id.to_str().filter(|id| validate_release_id(id).is_ok()) else {
                    continue;
                };
                if !peer.file_type().is_ok_and(|t| t.is_dir())
                    || !dir
                        .join("release.json")
                        .canonicalize()
                        .is_ok_and(|p| p == dir.join("release.json"))
                {
                    continue;
                }
                if let Ok(previous) = read_release_manifest(&dir, id) {
                    for (file, hash) in previous.files {
                        pool.entry(hash).or_insert_with(|| dir.join(file));
                    }
                }
            }
        }

        let mut shared = 0;
        let mut saved = 0;
        for (relative, expected) in &manifest.files {
            let path = stage.join(safe_relative(relative)?);
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file() && path.canonicalize()? == path,
                "资源载荷不是本地普通文件：{relative}"
            );
            // 暂存副本即将被替换；无论链接是否成功，发布前都会校验最终留下的文件。
            if let Some(source) = pool
                .get(expected)
                .filter(|source| identical(source, expected, meta.len()))
            {
                // The temporary entry is on the same volume. A failed operation
                // cannot unlink the candidate's only copy or change the old release.
                let link = stage.join(format!(".reusing-{shared}-{expected}"));
                if fs::hard_link(source, &link).is_ok() {
                    if let Err(e) = fs::rename(&link, &path) {
                        fs::remove_file(&link)?;
                        if !matches!(
                            e.kind(),
                            io::ErrorKind::PermissionDenied | io::ErrorKind::AlreadyExists
                        ) {
                            return Err(e.into());
                        }
                    } else {
                        shared += 1;
                        saved += meta.len();
                    }
                }
            }
            pool.insert(expected.clone(), path);
        }
        Ok((shared, saved))
    }
}
pub use storage::share_candidate_files;

fn gameplay_catalog_bytes(name: &str) -> Result<Vec<u8>> {
    let exe = std::env::current_exe()?;
    // An installed executable belongs to its release root, never the caller's working directory.
    // Development commands and other library tools use their explicit workspace as cwd.
    let root = exe
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.join("build-manifest.json").is_file()
                || dir.join("Cargo.toml").is_file()
                    && dir.join("crates/dtnext-rules-rlv2/Cargo.toml").is_file()
        })
        .map(Path::to_owned)
        .map(Ok)
        .unwrap_or_else(std::env::current_dir)?;
    let path = root.join("data").join(name);
    fs::read(&path).with_context(|| format!("读取规则 {}", path.display()))
}

pub fn rlv2_catalog_bytes() -> Result<Vec<u8>> {
    gameplay_catalog_bytes("rlv2.json")
}

pub fn drop_catalog_bytes() -> Result<Vec<u8>> {
    gameplay_catalog_bytes("drop.json")
}

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Current {
    pub release: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format_version: u32,
    pub res_version: Option<String>,
    pub client_version: Option<String>,
    pub package: Option<String>,
    pub config_keys: Vec<String>,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseIdentity {
    pub release_id: String,
    pub res_version: Option<String>,
    pub client_version: Option<String>,
}

pub struct Release {
    pub id: String,
    pub root: PathBuf,
    pub manifest: Manifest,
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn safe_relative(value: &str) -> Result<&Path> {
    let path = Path::new(value);
    if value.is_empty()
        || value.contains('\\')
        || value.contains(':')
        || !path.components().all(|p| matches!(p, Component::Normal(_)))
    {
        bail!("unsafe resource path: {value}");
    }
    Ok(path)
}

// Earlier releases may list opaque sidecars. Keep their original hashes verifiable,
// but never parse them as game data or admit them to a new release.
pub fn archived_rule_key(key: &str) -> bool {
    key.strip_prefix("rule-data/")
        .and_then(|file| file.strip_suffix(".json"))
        .is_some_and(|name| {
            (1..=96).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub fn validate_key(key: &str) -> Result<()> {
    safe_relative(key)?;
    match key.split_once('/') {
        Some(("shop" | "gacha" | "crisis" | "crisisV2" | "depot", file))
            if !file.contains('/') && file.ends_with(".json") =>
        {
            Ok(())
        }
        _ => bail!("unsupported resource config key: {key}"),
    }
}

/// 发布与启动共用的辅助资源形状校验；只约束规则实际读取的容器，不绑定当前赛季或商品数量。
pub fn validate_config(key: &str, value: &serde_json::Value) -> Result<()> {
    validate_key(key)?;
    validate_config_shape(key, value).with_context(|| format!("invalid resource config {key}"))
}

fn config_object<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a serde_json::Map<String, serde_json::Value>> {
    value
        .as_object()
        .with_context(|| format!("{field} must be an object"))
}

fn config_array<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a Vec<serde_json::Value>> {
    value
        .as_array()
        .with_context(|| format!("{field} must be an array"))
}

fn config_id<'a>(value: &'a serde_json::Value, field: &str) -> Result<&'a str> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
        .with_context(|| format!("{field} must be a nonempty string"))
}

fn config_object_list(value: &serde_json::Value, field: &str, id: &str) -> Result<()> {
    for entry in config_array(value, field)? {
        config_id(&entry[id], id)?;
    }
    Ok(())
}

fn optional_objects(value: &serde_json::Value, fields: &[&str]) -> Result<()> {
    for &field in fields {
        if let Some(map) = value.get(field) {
            config_object(map, field)?;
        }
    }
    Ok(())
}

fn validate_config_shape(key: &str, value: &serde_json::Value) -> Result<()> {
    use serde_json::Value;

    if !value.is_object() && !value.is_array() {
        bail!("resource must be an object/array");
    }
    if key == "gacha/gacha_detail_table.json" {
        let details = config_object(&value["details"], "details")?;
        if details.is_empty() {
            bail!("details is empty");
        }
        let mut has_characters = false;
        for (pool, detail) in details {
            if pool.is_empty() {
                bail!("empty gacha pool id");
            }
            config_object(detail, "gacha detail")?;
            config_object(&detail["availCharInfo"], "availCharInfo")?;
            for entry in config_array(&detail["availCharInfo"]["perAvailList"], "perAvailList")? {
                config_object(entry, "perAvailList entry")?;
                if entry["rarityRank"].as_i64().is_none() {
                    bail!("rarityRank must be an integer");
                }
                let characters = config_array(&entry["charIdList"], "charIdList")?;
                for character in characters {
                    config_id(character, "charIdList entry")?;
                }
                has_characters |= !characters.is_empty();
                if entry.get("totalPercent").is_some_and(|v| !v.is_number()) {
                    bail!("totalPercent must be numeric");
                }
            }
            if let Some(info) = detail.get("upCharInfo").filter(|v| !v.is_null()) {
                config_object(info, "upCharInfo")?;
                for entry in config_array(&info["perCharList"], "perCharList")? {
                    config_object(entry, "perCharList entry")?;
                    for character in config_array(&entry["charIdList"], "UP charIdList")? {
                        config_id(character, "UP charIdList entry")?;
                    }
                }
            }
            for field in ["gachaObjList", "weightUpCharInfoList", "limitedChar"] {
                if let Some(list) = detail.get(field).filter(|v| !v.is_null()) {
                    config_array(list, field)?;
                }
            }
        }
        if !has_characters {
            bail!("gacha details have no available characters");
        }
    } else if key == "depot/voucher.json" {
        let vouchers = config_object(value, "voucher table")?;
        let mut has_items = false;
        for (id, entry) in vouchers {
            if id.is_empty() {
                bail!("empty voucher id");
            }
            config_object(entry, "voucher entry")?;
            let items = config_array(&entry["itemList"], "itemList")?;
            has_items |= !items.is_empty();
            for item in items {
                config_id(&item["id"], "voucher item id")?;
                if item.get("count").is_some_and(|v| v.as_i64().is_none()) {
                    bail!("voucher item count must be an integer");
                }
                if let Some(ty) = item.get("type") {
                    config_id(ty, "voucher item type")?;
                }
            }
            if let Some(ty) = entry.get("voucherType") {
                config_id(ty, "voucherType")?;
            }
            if entry.get("pickNum").is_some_and(|v| v.as_i64().is_none()) {
                bail!("pickNum must be an integer");
            }
            if let Some(extra) = entry.get("extraDataDic") {
                config_object(extra, "extraDataDic")?;
            }
            if let Some(time) = entry.get("validTimeInfo") {
                config_object(time, "validTimeInfo")?;
                for field in ["startTs", "endTs"] {
                    if time.get(field).is_some_and(|v| v.as_i64().is_none()) {
                        bail!("validTimeInfo.{field} must be an integer");
                    }
                }
            }
        }
        if !has_items {
            bail!("voucher table has no items");
        }
    } else if key.starts_with("crisis/") {
        let data = &value["data"];
        config_object(data, "data")?;
        let seasons = config_array(&data["seasonInfo"], "seasonInfo")?;
        for season in seasons {
            config_object(season, "seasonInfo entry")?;
            config_id(&season["seasonId"], "seasonId")?;
            if let Some(stages) = season.get("stages") {
                config_object(stages, "stages")?;
            }
        }
        if let Some(training) = data.get("trainingInfo") {
            config_object(training, "trainingInfo")?;
            optional_objects(training, &["stages", "runeInfo"])?;
        }
        optional_objects(data, &["runeInfoList", "stageRune"])?;
        if seasons.is_empty()
            && data["trainingInfo"]["stages"]
                .as_object()
                .is_none_or(|stages| stages.is_empty())
        {
            bail!("crisis data has neither seasons nor training stages");
        }
    } else if key.starts_with("crisisV2/") {
        let info = &value["info"];
        config_object(info, "info")?;
        config_id(&info["seasonId"], "seasonId")?;
        let stages = config_object(&info["mapStageDataMap"], "mapStageDataMap")?;
        let details = config_object(&info["mapDetailDataMap"], "mapDetailDataMap")?;
        if stages.is_empty() && details.is_empty() {
            bail!("crisisV2 info has no maps");
        }
        for map in stages.values().chain(details.values()) {
            config_object(map, "crisisV2 map entry")?;
        }
        optional_objects(info, &["seasonConst", "achievementDataMap"])?;
    } else if key == "shop/GPGoodList.json" {
        config_object(value, "GP shop")?;
        config_object_list(&value["monthlySub"], "monthlySub", "goodId")?;
        for field in ["levelGP", "oneTimeGP"] {
            if let Some(list) = value.get(field) {
                config_object_list(list, field, "goodId")?;
            }
        }
        for field in ["weeklyGroup", "monthlyGroup"] {
            if let Some(group) = value.get(field) {
                config_object(group, field)?;
                let packages = config_object(&group["packages"], "packages")?;
                for (id, package) in packages {
                    if id.is_empty() {
                        bail!("empty GP package id");
                    }
                    config_object(package, "GP package")?;
                }
            }
        }
        for field in [
            "chooseGroup",
            "conditionChooseGroup",
            "condtionTriggerGroup",
        ] {
            if let Some(list) = value.get(field) {
                config_array(list, field)?;
            }
        }
    } else if key == "shop/SkinGoodList.json" && value.get("windows").is_some() {
        for (id, periods) in config_object(&value["windows"], "skin sale windows")? {
            if id.is_empty() {
                bail!("empty skin id");
            }
            let mut starts = std::collections::BTreeSet::new();
            for row in config_array(periods, "skin sale periods")? {
                let window = config_array(row, "skin sale window")?;
                let (Some(start), Some(end), Some(price)) =
                    (row[0].as_i64(), row[1].as_i64(), row[2].as_i64())
                else {
                    bail!("invalid skin sale window: {id}")
                };
                if window.len() != 3
                    || start <= 0
                    || end != -1 && end < start
                    || price < 0
                    || !starts.insert(start)
                {
                    bail!("invalid or repeated skin sale window: {id}")
                };
            }
        }
    } else if key.starts_with("shop/") && key.ends_with("GoodList.json") {
        let field = if key == "shop/FurniGoodList.json" {
            "goods"
        } else {
            "goodList"
        };
        config_object_list(&value[field], field, "goodId")?;
    } else if key == "shop/AllProductList.json" {
        for product in config_array(&value["productList"], "productList")? {
            config_object(product, "product")?;
            if product["store_id"].as_i64().is_none() {
                bail!("product store_id must be an integer");
            }
        }
    } else if key == "shop/shop-schedule.json" {
        crate::shop_schedule::ShopSchedule::deserialize(value)?;
    } else if key == "shop/credit-shop-rows.json" {
        for row in config_array(&value["rows"], "rows")? {
            config_object_list(row, "credit row", "id")?;
        }
    } else if key == "shop/templateShop.json" {
        let shops = config_object(value, "template shops")?;
        for (id, shop) in shops {
            if id.is_empty() {
                bail!("empty template shop id");
            }
            if shop.is_null() {
                continue;
            }
            config_object(shop, "template shop")?;
            let groups: Vec<_> = match &shop["shopGroup"] {
                Value::Object(groups) => groups.values().collect(),
                Value::Array(groups) => groups.iter().collect(),
                _ => bail!("shopGroup must be an object/array"),
            };
            for group in groups {
                config_object(group, "template shop group")?;
                for field in ["shopGood", "progressGoods"] {
                    if let Some(goods) = group.get(field) {
                        if !goods.is_object() && !goods.is_array() {
                            bail!("{field} must be an object/array");
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// 服务启动沿用已打开的索引和 schema。只查看元数据的工具会立即释放映射。
pub struct OpenedRelease {
    pub release: Release,
    pub package: Option<crate::Package>,
}

pub fn current_id_if_present(root: &Path) -> Result<Option<String>> {
    let current = root.join("current.json");
    match fs::symlink_metadata(&current) {
        Ok(_) => {
            let pointer: Current = dtnext_json::from_slice(&fs::read(&current)?)
                .with_context(|| format!("read resource current pointer {}", current.display()))?;
            Ok(Some(pointer.release))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("inspect resource current pointer {}", current.display())),
    }
}

impl OpenedRelease {
    /// 本机不可变发布在安装时已验过载荷。按需打开指定表，服务端传 None 加载全部。
    pub fn open_local(root: &Path, id: &str, tables: Option<&[&str]>) -> Result<Self> {
        validate_release_id(id)?;
        let dir = root.join("releases").join(id);
        let manifest = read_release_manifest(&dir, id)?;
        for name in manifest.files.keys() {
            if !dir.join(name).is_file() {
                bail!("missing resource file: {name}");
            }
        }
        load_release_dir(dir, id, manifest, tables)
    }

    pub fn current_if_present(root: &Path) -> Result<Option<Self>> {
        current_id_if_present(root)?
            .map(|id| Self::open(root, &id))
            .transpose()
    }

    pub fn open(root: &Path, id: &str) -> Result<Self> {
        validate_release_id(id)?;
        open_release_dir(root.join("releases").join(id), id)
    }

    pub fn verify_dir(dir: PathBuf, id: &str) -> Result<Self> {
        open_release_dir(dir, id)
    }
}

pub fn load_current_if_present(root: &Path) -> Result<Option<Release>> {
    Ok(OpenedRelease::current_if_present(root)?.map(|opened| opened.release))
}

pub fn load_current(root: &Path) -> Result<Release> {
    load_current_if_present(root)?.context("missing resource current pointer")
}

pub fn load_release(root: &Path, id: &str) -> Result<Release> {
    Ok(OpenedRelease::open(root, id)?.release)
}

pub fn verify_release_dir(root: PathBuf, id: &str) -> Result<Release> {
    Ok(open_release_dir(root, id)?.release)
}

/// 完整校验时限制并发和缓冲区大小，按清单顺序报告首个错误。
fn verify_release_files(root: &Path, files: &BTreeMap<String, String>) -> Result<()> {
    use std::io::Read;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let entries: Vec<_> = files.iter().collect();
    let workers = std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(4)
        .min(entries.len().div_ceil(24));
    let next = AtomicUsize::new(0);
    let verify = || {
        let mut scratch = vec![0u8; 128 * 1024];
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(&(name, expected)) = entries.get(index) else {
                return None;
            };
            let result = (|| -> Result<()> {
                let mut file = fs::File::open(root.join(name))
                    .with_context(|| format!("read resource {name}"))?;
                let mut hash = Sha256::new();
                loop {
                    let count = match file.read(&mut scratch) {
                        Ok(0) => break,
                        Ok(count) => count,
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            return Err(error).with_context(|| format!("read resource {name}"))
                        }
                    };
                    hash.update(&scratch[..count]);
                }
                if format!("{:x}", hash.finalize()) != *expected {
                    bail!("resource hash mismatch: {name}");
                }
                Ok(())
            })();
            if let Err(error) = result {
                return Some((index, error));
            }
        }
    };
    let failure = if workers == 1 {
        verify()
    } else {
        std::thread::scope(|scope| {
            let mut tasks = Vec::with_capacity(workers - 1);
            for _ in 1..workers {
                // An OS thread limit only lowers concurrency.
                if let Ok(task) = std::thread::Builder::new().spawn_scoped(scope, &verify) {
                    tasks.push(task);
                }
            }
            let local = verify();
            tasks
                .into_iter()
                .filter_map(|task| task.join().expect("resource verifier panicked"))
                .chain(local)
                .min_by_key(|(index, _)| *index)
        })
    };
    match failure {
        Some((_, error)) => Err(error),
        None => Ok(()),
    }
}

pub fn validate_release_id(id: &str) -> Result<()> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        bail!("invalid resource release id");
    }
    Ok(())
}

/// Read a bounded, hash-addressed descriptor for discovery. This does not
/// verify files named in the manifest; use OpenedRelease before runtime use.
pub fn read_release_manifest(entry: &Path, id: &str) -> Result<Manifest> {
    use std::io::Read;
    const MAX_BYTES: u64 = 2 * 1024 * 1024;

    let mut bytes = Vec::new();
    let path = entry.join("release.json");
    fs::File::open(&path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .with_context(|| format!("read resource release manifest {}", path.display()))?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "resource release manifest too large"
    );
    parse_release_manifest(&bytes, id)
}

/// Validate a descriptor already read by the caller without hashing referenced artifacts.
pub fn parse_release_manifest(bytes: &[u8], id: &str) -> Result<Manifest> {
    validate_release_id(id)?;
    if sha256(bytes) != id {
        bail!("resource release manifest hash mismatch");
    }
    let manifest: Manifest = dtnext_json::from_slice(bytes)?;
    if manifest.format_version != 1 || manifest.files.is_empty() {
        bail!("unsupported or empty resource release");
    }
    for name in manifest.files.keys() {
        safe_relative(name)?;
    }
    if let Some(package) = &manifest.package {
        safe_relative(package)?;
        if !manifest
            .files
            .contains_key(&format!("{package}/manifest.json"))
            || !manifest
                .files
                .contains_key(&format!("{package}/schema.json"))
        {
            bail!("resource package missing manifest/schema");
        }
    }
    let mut keys = BTreeSet::new();
    for key in &manifest.config_keys {
        if !archived_rule_key(key) {
            validate_key(key)?;
        }
        if !keys.insert(key) || !manifest.files.contains_key(&format!("configs/{key}")) {
            bail!("missing or duplicate resource config: {key}");
        }
    }
    Ok(manifest)
}

fn open_release_dir(root: PathBuf, id: &str) -> Result<OpenedRelease> {
    let manifest = read_release_manifest(&root, id)?;
    verify_release_files(&root, &manifest.files)?;
    // A full archive inspection verifies the other artifacts without installing
    // them as gameplay. Normal startup never opens these auxiliary JSON files.
    for key in manifest
        .config_keys
        .iter()
        .filter(|key| !archived_rule_key(key))
    {
        let bytes = fs::read(root.join(format!("configs/{key}")))?;
        let value: serde_json::Value = dtnext_json::from_slice(&bytes)?;
        validate_config_shape(key, &value)
            .with_context(|| format!("invalid resource config {key}"))?;
    }
    load_release_dir(root, id, manifest, None)
}

fn load_release_dir(
    root: PathBuf,
    id: &str,
    manifest: Manifest,
    tables: Option<&[&str]>,
) -> Result<OpenedRelease> {
    let package = if let Some(package) = &manifest.package {
        let package_manifest = crate::manifest::PackageManifest::load(&root.join(package))?;
        let table_files = package_manifest.tables.iter().flat_map(|table| {
            let indexes = table
                .indexes
                .iter()
                .flatten()
                .map(|index| index.file.as_str());
            std::iter::once(table.file.as_str()).chain(indexes)
        });
        for file in std::iter::once(package_manifest.schema_file()).chain(table_files) {
            safe_relative(file)?;
            if !manifest.files.contains_key(&format!("{package}/{file}")) {
                bail!("unlisted file referenced by resource package: {file}");
            }
        }
        let mut loaded =
            crate::Package::from_manifest(root.join(package), package_manifest, tables)?;
        loaded.release = Some(ReleaseIdentity {
            release_id: id.to_owned(),
            res_version: manifest.res_version.clone(),
            client_version: manifest.client_version.clone(),
        });
        Some(loaded)
    } else {
        None
    };
    Ok(OpenedRelease {
        release: Release {
            id: id.to_owned(),
            root,
            manifest,
        },
        package,
    })
}

impl Release {
    pub fn package_path(&self) -> Option<PathBuf> {
        self.manifest.package.as_ref().map(|p| self.root.join(p))
    }
}

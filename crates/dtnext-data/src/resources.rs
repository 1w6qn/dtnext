//! 不可变资源发布。current.json 只保存 release.json 的 SHA-256，校验后才供启动使用。
use std::collections::BTreeMap;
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

pub struct Release {
    pub id: String,
    pub root: PathBuf,
    pub manifest: Manifest,
    pub configs: BTreeMap<String, Vec<u8>>,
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

pub fn validate_key(key: &str) -> Result<()> {
    safe_relative(key)?;
    let parts: Vec<_> = key.split('/').collect();
    if parts.len() != 2
        || !matches!(parts[0], "shop" | "gacha" | "crisis" | "crisisV2" | "depot")
        || !parts[1].ends_with(".json")
    {
        bail!("unsupported resource config key: {key}");
    }
    Ok(())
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

fn config_object_list(value: &serde_json::Value, field: &str, id: Option<&str>) -> Result<()> {
    for entry in config_array(value, field)? {
        config_object(entry, field)?;
        if let Some(id) = id {
            config_id(&entry[id], id)?;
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
            config_object_list(&entry["itemList"], "itemList", Some("id"))?;
            for item in items {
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
            for field in ["stages", "runeInfo"] {
                if let Some(map) = training.get(field) {
                    config_object(map, field)?;
                }
            }
        }
        for field in ["runeInfoList", "stageRune"] {
            if let Some(map) = data.get(field) {
                config_object(map, field)?;
            }
        }
        if seasons.is_empty()
            && data["trainingInfo"]["stages"]
                .as_object()
                .map_or(true, |stages| stages.is_empty())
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
        for field in ["seasonConst", "achievementDataMap"] {
            if let Some(map) = info.get(field) {
                config_object(map, field)?;
            }
        }
    } else if key == "shop/GPGoodList.json" {
        config_object(value, "GP shop")?;
        config_object_list(&value["monthlySub"], "monthlySub", Some("goodId"))?;
        for field in ["levelGP", "oneTimeGP"] {
            if let Some(list) = value.get(field) {
                config_object_list(list, field, Some("goodId"))?;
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
    } else if key.starts_with("shop/") && key.ends_with("GoodList.json") {
        let field = if key == "shop/FurniGoodList.json" {
            "goods"
        } else {
            "goodList"
        };
        config_object_list(&value[field], field, Some("goodId"))?;
    } else if key == "shop/AllProductList.json" {
        for product in config_array(&value["productList"], "productList")? {
            config_object(product, "product")?;
            if product["store_id"].as_i64().is_none() {
                bail!("product store_id must be an integer");
            }
        }
    } else if key == "shop/shop-schedule.json" {
        config_object(value, "shop schedule")?;
        if value
            .as_object()
            .is_some_and(|map| map.keys().any(|key| key != "version" && key != "stores"))
        {
            bail!("shop schedule has unknown fields");
        }
        if value["version"].as_u64() != Some(1) {
            bail!("shop schedule version must be 1");
        }
        let stores = config_object(&value["stores"], "stores")?;
        if stores.is_empty() {
            bail!("shop schedule stores is empty");
        }
        const STORE_KEYS: &[&str] = &[
            "low",
            "high",
            "classic",
            "extra",
            "lmtgs",
            "epgs",
            "rep",
            "skin",
            "cash",
            "gp",
            "furni",
            "social",
            "voucher-skin",
        ];
        const GENERATORS: &[&str] = &[
            "snapshot",
            "daily_credit_rows",
            "limited_pool",
            "scheduled_packages",
            "voucher_skins",
        ];
        const LIST_WINDOWS: &[&str] = &[
            "pass_through",
            "shop_end",
            "active_good_list",
            "active_goods_and_groups",
        ];
        for (name, entry) in stores {
            if !STORE_KEYS.contains(&name.as_str()) {
                bail!("unknown shop schedule store: {name}");
            }
            config_object(entry, "shop schedule entry")?;
            if entry.as_object().is_some_and(|map| {
                map.len() != 2
                    || map
                        .keys()
                        .any(|key| key != "generator" && key != "listWindow")
            }) {
                bail!("shop schedule entry has unknown or missing fields: {name}");
            }
            let generator = entry
                .get("generator")
                .and_then(Value::as_str)
                .filter(|value| GENERATORS.contains(value))
                .ok_or_else(|| anyhow::anyhow!("invalid shop generator for {name}"))?;
            let supported_generators: &[&str] = match name.as_str() {
                "lmtgs" => &["limited_pool"],
                "gp" => &["scheduled_packages"],
                "social" => &["daily_credit_rows"],
                "voucher-skin" => &["voucher_skins"],
                _ => &["snapshot"],
            };
            if !supported_generators.contains(&generator) {
                bail!("invalid shop generator for {name}");
            }
            if !entry
                .get("listWindow")
                .and_then(Value::as_str)
                .is_some_and(|value| LIST_WINDOWS.contains(&value))
            {
                bail!("invalid shop listWindow for {name}");
            }
        }
    } else if key == "shop/credit-shop-rows.json" {
        for row in config_array(&value["rows"], "rows")? {
            config_object_list(row, "credit row", Some("id"))?;
        }
    } else if key == "shop/templateShop.json" {
        let shops = config_object(value, "template shops")?;
        if shops.is_empty() {
            bail!("template shops is empty");
        }
        for (id, shop) in shops {
            if id.is_empty() {
                bail!("empty template shop id");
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

pub fn load_current(root: &Path) -> Result<Release> {
    let current: Current = serde_json::from_slice(
        &fs::read(root.join("current.json")).context("read resource current pointer")?,
    )?;
    load_release(root, &current.release)
}

pub fn load_release(root: &Path, id: &str) -> Result<Release> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        bail!("invalid resource release id");
    }
    verify_release_dir(root.join("releases").join(id), id)
}

pub fn verify_release_dir(root: PathBuf, id: &str) -> Result<Release> {
    let bytes = fs::read(root.join("release.json"))?;
    if sha256(&bytes) != id {
        bail!("resource release manifest hash mismatch");
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    if manifest.format_version != 1 || manifest.files.is_empty() {
        bail!("unsupported or empty resource release");
    }
    for (name, hash) in &manifest.files {
        let bytes = fs::read(root.join(safe_relative(name)?))
            .with_context(|| format!("read resource {name}"))?;
        if sha256(&bytes) != *hash {
            bail!("resource hash mismatch: {name}");
        }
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
        let package_manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(package).join("manifest.json"))?)?;
        let tables = package_manifest["tables"]
            .as_array()
            .context("resource package tables")?;
        let mut references = vec![package_manifest["schema"]["file"]
            .as_str()
            .unwrap_or("schema.json")];
        for table in tables {
            references.push(table["file"].as_str().context("resource table path")?);
            if let Some(indexes) = table["indexes"].as_array() {
                for index in indexes {
                    references.push(index["file"].as_str().context("resource index path")?);
                }
            }
        }
        for file in references {
            safe_relative(file)?;
            if !manifest.files.contains_key(&format!("{package}/{file}")) {
                bail!("unverified file referenced by resource package: {file}");
            }
        }
        // 使用实际运行期加载器校验索引与 schema；不修改现有内容包。
        crate::Package::open(root.join(package))?;
    }
    let mut configs = BTreeMap::new();
    for key in &manifest.config_keys {
        validate_key(key)?;
        let name = format!("configs/{key}");
        if !manifest.files.contains_key(&name) || configs.contains_key(key) {
            bail!("missing or duplicate resource config: {key}");
        }
        let bytes = fs::read(root.join(name))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        validate_config(key, &value)?;
        configs.insert(key.clone(), bytes);
    }
    Ok(Release {
        id: id.to_owned(),
        root,
        manifest,
        configs,
    })
}

impl Release {
    pub fn package_path(&self) -> Option<PathBuf> {
        self.manifest.package.as_ref().map(|p| self.root.join(p))
    }
}

//! data-package (M0): unpack official .dat -> UnityFS -> SerializedFile -> TextAsset.
//!
//! M0 只做「提取 + 清点 + 落盘」：验证 Rust 侧能解出官方 bundle 里的 TextAsset（表载荷）。
//! 索引 sidecar / manifest / mmap 访问器在后续步骤接入。

mod custom_content;
mod indexer;
mod unityfs;
mod update;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// CRYPTIC_A 掩码（= excel 管线 MASK_V2 / chatMask，32 字符）。
/// Key = mask[0..16]；IV = payload[0..16] XOR mask[16..32]。
const CRYPT_MASK: &[u8; 32] = b"UITpAi82pHAWwnzqHRMCwPonJLIB3WCl";

#[derive(Debug, Parser)]
#[command(name = "data-package", about = "DoctorateNext data package tool (M0)")]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// 初始化、检查和导出自定义内容工程。
    CustomContent {
        #[command(subcommand)]
        command: custom_content::Command,
    },
    /// 下载/校验并原子发布官方 Excel、商店及卡池资源（不热切运行中的服务）
    Update {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
        /// 定时检查间隔（秒）；不指定则执行一次。失败保留当前发布并等待下一轮。
        #[arg(long, value_parser = clap::value_parser!(u64).range(60..))]
        watch: Option<u64>,
    },
    /// 只校验资源更新器配置，不下载、不读凭据、不写资源库。
    CheckConfig {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
    },
    /// 生成并校验独立候选，不改 current.json；stdout 为 JSON。
    Prepare {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
        /// 指定目标资源版本，若发现上游已变则停止。
        #[arg(long)]
        expect_res_version: Option<String>,
        #[arg(long, hide = true)]
        expect_root: Option<PathBuf>,
    },
    /// 列出每个 .dat 里解出的 TextAsset（名称/大小/类型猜测）
    List {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit_bundles: usize,
    },
    /// 扫描所有 .dat，只报告命中官方表名的 TextAsset（含 6 位 hex 后缀归一化）
    Scan {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        hot_update: Option<PathBuf>,
        #[arg(long)]
        limit_bundles: Option<usize>,
    },
    /// 选出每个官方表的最新 FBO（按 hot_update_list cid），落盘成内容包
    Build {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        hot_update: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// 校验已生成内容包：manifest 完整、每个 FBO 可读、sha256 一致
    Verify {
        #[arg(long)]
        package: PathBuf,
    },
    /// 生成主键索引 sidecar（schema 驱动，写入 pkg/index/ 并更新 manifest）
    Index {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        schemas: PathBuf,
    },
    /// 解包 .dat 并把 TextAsset 落盘 + 生成部分 manifest（JSON）
    Extract {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        limit_bundles: Option<usize>,
    },
}

fn main() -> Result<()> {
    let args = Args::parse();
    match args.cmd {
        Cmd::CustomContent { command } => custom_content::run(command),
        Cmd::Update { config, watch } => update::run(&config, watch),
        Cmd::CheckConfig { config } => update::check_config(&config),
        Cmd::Prepare {
            config,
            expect_res_version,
            expect_root,
        } => update::prepare(&config, expect_res_version.as_deref(), expect_root.as_deref()),
        Cmd::List {
            input,
            limit_bundles,
        } => list(&input, limit_bundles),
        Cmd::Scan {
            input,
            hot_update,
            limit_bundles,
        } => scan(&input, hot_update.as_deref(), limit_bundles),
        Cmd::Build {
            input,
            hot_update,
            output,
        } => build(&input, &hot_update, &output),
        Cmd::Verify { package } => verify(&package),
        Cmd::Index { package, schemas } => index_package(&package, &schemas),
        Cmd::Extract {
            input,
            output,
            limit_bundles,
        } => extract(&input, &output, limit_bundles),
    }
}

fn collect_dat_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        bail!("input path does not exist: {}", path.display());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(path).with_context(|| format!("read dir {}", path.display()))? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("dat") {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

fn read_dat_entry(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip =
        zip::ZipArchive::new(file).with_context(|| format!("zip open {}", path.display()))?;
    if zip.len() == 0 {
        bail!("empty zip: {}", path.display());
    }
    let mut entry = zip.by_index(0)?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn kind_of(script: &[u8]) -> &'static str {
    if script.len() > 132 {
        let off = u32::from_le_bytes(script[128..132].try_into().unwrap()) as usize;
        if (4..=4096).contains(&off) && 128 + off < script.len() {
            return "signed+fbo";
        }
        return "signed+other";
    }
    if script.first() == Some(&b'{') {
        return "json";
    }
    "short"
}

const TABLE_NAMES: &[&str] = &[
    "activity_table",
    "arkvent_table",
    "audio_data",
    "battle_equip_table",
    "building_data",
    "building_local_data",
    "campaign_table",
    "chapter_table",
    "char_master_table",
    "char_meta_table",
    "char_patch_table",
    "character_table",
    "charm_table",
    "charword_table",
    "checkin_table",
    "climb_tower_table",
    "clue_data",
    "cooperate_battle_table",
    "crisis_table",
    "crisis_v2_table",
    "display_meta_table",
    "enemy_database",
    "enemy_handbook_table",
    "ep_breakbuff_table",
    "extra_battlelog_table",
    "favor_table",
    "gacha_table",
    "gamedata_const",
    "handbook_info_table",
    "handbook_table",
    "handbook_team_table",
    "hotupdate_meta_table",
    "init_text",
    "item_table",
    "legion_mode_buff_table",
    "level_script_table",
    "main_text",
    "medal_table",
    "meta_ui_table",
    "mission_table",
    "open_server_table",
    "player_avatar_table",
    "range_table",
    "replicate_table",
    "retro_table",
    "roguelike_table",
    "roguelike_topic_table",
    "sandbox_perm_table",
    "sandbox_table",
    "shop_client_table",
    "skill_table",
    "skin_table",
    "special_operator_table",
    "stage_table",
    "story_review_meta_table",
    "story_review_table",
    "story_table",
    "tech_buff_table",
    "tip_table",
    "token_table",
    "uniequip_data",
    "uniequip_table",
    "zone_table",
];

/// 归一化：TextAsset 名可能是「表名 + 6 位 hex」；命中白名单返回表名。
fn canonical_table(name: &str) -> Option<&'static str> {
    let base = if name.len() > 6 {
        let tail = &name[name.len() - 6..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_hexdigit()) {
            &name[..name.len() - 6]
        } else {
            name
        }
    } else {
        name
    };
    TABLE_NAMES.iter().find(|t| **t == base).copied()
}

struct ScanRecord {
    table: &'static str,
    raw_name: String,
    len: usize,
    dat: String,
    cid: Option<u64>,
    head16: String,
    payload_head16: String,
}

fn scan(input: &Path, hot_update: Option<&Path>, limit_bundles: Option<usize>) -> Result<()> {
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let hot = match hot_update {
        Some(path) => Some(load_hot_update(path)?),
        None => None,
    };
    let take = limit_bundles.unwrap_or(dats.len());
    let mut records: Vec<ScanRecord> = Vec::new();
    let mut bundles_with_hits = 0usize;
    let mut bundles_ok = 0usize;
    let mut total_assets = 0usize;
    let mut failures = 0usize;

    for dat in dats.iter().take(take) {
        let dat_name = dat
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let bundle_bytes = match read_dat_entry(dat) {
            Ok(b) => b,
            Err(err) => {
                failures += 1;
                eprintln!("{dat_name}: read error: {err:#}");
                continue;
            }
        };
        let assets = match unityfs::extract_text_assets(&bundle_bytes) {
            Ok(a) => a,
            Err(err) => {
                failures += 1;
                eprintln!("{dat_name}: parse error: {err:#}");
                continue;
            }
        };
        bundles_ok += 1;
        let mut hits = 0usize;
        for asset in assets {
            total_assets += 1;
            if let Some(table) = canonical_table(&asset.name) {
                hits += 1;
                let payload_head16 = if asset.script.len() > 136 {
                    hex_prefix(&asset.script[128..], 16)
                } else {
                    String::new()
                };
                let md5 = dat.file_stem().map(|s| s.to_string_lossy().to_string());
                let cid = hot.as_ref().and_then(|m| {
                    md5.as_deref()
                        .and_then(|s| s.strip_prefix("anon_"))
                        .and_then(|md5| m.get(md5).copied())
                });
                records.push(ScanRecord {
                    table,
                    raw_name: asset.name.clone(),
                    len: asset.script.len(),
                    dat: dat_name.clone(),
                    cid,
                    head16: hex_prefix(&asset.script, 16),
                    payload_head16,
                });
            }
        }
        if hits > 0 {
            bundles_with_hits += 1;
        }
    }

    records.sort_by(|a, b| {
        a.table
            .cmp(b.table)
            .then(a.cid.cmp(&b.cid))
            .then(a.len.cmp(&b.len))
    });
    for record in &records {
        println!(
            "{:<26} raw={:<34} len={:>9} cid={:<6} dat={} head={} payload={}",
            record.table,
            record.raw_name,
            record.len,
            record
                .cid
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            record.dat,
            record.head16,
            record.payload_head16
        );
    }
    println!(
        "summary: bundles_scanned={} bundles_ok={} bundles_with_table={} assets={} table_hits={} failures={}",
        dats.len().min(take),
        bundles_ok,
        bundles_with_hits,
        total_assets,
        records.len(),
        failures
    );
    Ok(())
}

#[derive(Serialize)]
struct PackageTable {
    name: String,
    raw_name: String,
    source_dat: String,
    cid: u64,
    decode: String,
    payload_bytes: usize,
    payload_sha256: String,
    file: String,
}

#[derive(Serialize)]
struct PackageManifest {
    tool: String,
    version: String,
    hot_update: String,
    content_hash: String,
    expected_tables: usize,
    table_count: usize,
    tables: Vec<PackageTable>,
}

fn build(input: &Path, hot_update: &Path, output: &Path) -> Result<()> {
    let hot = load_hot_update(hot_update)?;
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }

    struct Best {
        cid: u64,
        dat: String,
        raw_name: String,
        script: Vec<u8>,
    }

    let mut best: std::collections::HashMap<&'static str, Best> = std::collections::HashMap::new();
    let mut scanned = 0usize;
    let mut skipped_old = 0usize;
    for dat in &dats {
        let dat_name = dat
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let md5 = dat_md5(dat);
        let cid = match md5.as_deref().and_then(|m| hot.get(m)) {
            Some(cid) => *cid,
            None => {
                skipped_old += 1;
                continue;
            }
        };
        let bundle_bytes = match read_dat_entry(dat) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("{dat_name}: read error: {err:#}");
                continue;
            }
        };
        let assets = match unityfs::extract_text_assets(&bundle_bytes) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("{dat_name}: parse error: {err:#}");
                continue;
            }
        };
        scanned += 1;
        for asset in assets {
            if let Some(table) = canonical_table(&asset.name) {
                let replace = match best.get(table) {
                    Some(prev) => prev.cid < cid,
                    None => true,
                };
                if replace {
                    best.insert(
                        table,
                        Best {
                            cid,
                            dat: dat_name.clone(),
                            raw_name: asset.name,
                            script: asset.script,
                        },
                    );
                }
            }
        }
    }

    if best.is_empty() {
        bail!("no table assets found; check --input and --hot-update");
    }

    let mut entries: Vec<(&'static str, Best)> = best.into_iter().collect();
    entries.sort_by_key(|(table, _)| *table);

    let mut written: Vec<PackageTable> = Vec::new();
    let mut hasher_all = Sha256::new();
    let mut pending: Vec<(String, String, Vec<u8>)> = Vec::new();
    for (table, best) in entries {
        if best.script.len() <= 128 {
            eprintln!("{table}: too short ({} B), skipped", best.script.len());
            continue;
        }
        let payload = &best.script[128..];
        let (decode, bytes) = if validate_fbo(payload).is_ok() {
            ("fbo", payload.to_vec())
        } else if let Ok(json) = aes_decrypt_json(payload) {
            ("aes-json", json)
        } else {
            eprintln!("{table}: unsupported payload ({} B)", payload.len());
            continue;
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let payload_sha256 = hex(&hasher.finalize());
        hasher_all.update(table.as_bytes());
        hasher_all.update(b":");
        hasher_all.update(decode.as_bytes());
        hasher_all.update(b":");
        hasher_all.update(payload_sha256.as_bytes());
        hasher_all.update(b"\n");
        let ext = if decode == "fbo" { "fbo" } else { "json" };
        let payload_bytes = bytes.len();
        pending.push((table.to_string(), ext.to_string(), bytes));
        written.push(PackageTable {
            name: table.to_string(),
            raw_name: best.raw_name,
            source_dat: best.dat,
            cid: best.cid,
            decode: decode.to_string(),
            payload_bytes,
            payload_sha256,
            file: format!("tables/{table}.{ext}"),
        });
    }

    let content_hash = hex(&hasher_all.finalize());
    let pkg_dir = output.join("pkg").join(&content_hash);
    fs::create_dir_all(pkg_dir.join("tables"))?;
    for (table, ext, bytes) in &pending {
        fs::write(pkg_dir.join("tables").join(format!("{table}.{ext}")), bytes)?;
    }

    let manifest = PackageManifest {
        tool: "data-package".to_string(),
        version: "0.1.0-m0".to_string(),
        hot_update: hot_update
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        content_hash: content_hash.clone(),
        expected_tables: TABLE_NAMES.len(),
        table_count: written.len(),
        tables: written,
    };
    fs::write(
        pkg_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;

    let missing: Vec<&str> = TABLE_NAMES
        .iter()
        .filter(|t| !manifest.tables.iter().any(|x| x.name == **t))
        .copied()
        .collect();
    eprintln!(
        "built: tables={}/{} bundles_scanned={} skipped_not_in_hot_update={} content_hash={}",
        manifest.table_count,
        TABLE_NAMES.len(),
        scanned,
        skipped_old,
        content_hash
    );
    if !missing.is_empty() {
        eprintln!("missing: {}", missing.join(", "));
    }
    Ok(())
}

fn load_hot_update(path: &Path) -> Result<std::collections::HashMap<String, u64>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("read hot update list {}", path.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).context("parse hot update list json")?;
    let ab = json
        .get("abInfos")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("hot update list has no abInfos"))?;
    let mut map = std::collections::HashMap::new();
    for item in ab {
        let name = match item.get("name").and_then(|v| v.as_str()) {
            Some(v) => v,
            None => continue,
        };
        let cid = item.get("cid").and_then(|v| v.as_u64());
        if let (Some(cid), Some(md5)) = (cid, md5_from_bundle_name(name)) {
            map.insert(md5.to_string(), cid);
        }
    }
    Ok(map)
}

fn md5_from_bundle_name(name: &str) -> Option<&str> {
    let stem = name.strip_prefix("anon/").unwrap_or(name);
    let stem = stem.strip_suffix(".bin").unwrap_or(stem);
    Some(stem)
}

fn dat_md5(dat: &Path) -> Option<String> {
    let stem = dat.file_stem()?.to_string_lossy().to_string();
    Some(stem.strip_prefix("anon_").unwrap_or(&stem).to_string())
}

fn validate_fbo(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 12 {
        bail!("fbo too small: {}", bytes.len());
    }
    let root = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    if root < 4 || root + 4 > bytes.len() {
        bail!("fbo root offset out of range: {root}");
    }
    let soff = i32::from_le_bytes(bytes[root..root + 4].try_into().unwrap());
    let vt = (root as i64 - soff as i64) as usize;
    if vt + 4 > bytes.len() {
        bail!("fbo vtable out of range");
    }
    let vt_size = u16::from_le_bytes(bytes[vt..vt + 2].try_into().unwrap()) as usize;
    let obj_size = u16::from_le_bytes(bytes[vt + 2..vt + 4].try_into().unwrap()) as usize;
    if vt_size < 4 || vt + vt_size > bytes.len() || obj_size < 4 || root + obj_size > bytes.len() {
        bail!("fbo vtable/object size invalid");
    }
    Ok(())
}

/// AES-128-CBC 解密 AES 表载荷（payload 已去掉 128B 签名头）。
fn aes_decrypt_json(payload: &[u8]) -> Result<Vec<u8>> {
    use aes::Aes128;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    use cbc::Decryptor;

    if payload.len() < 32 {
        bail!("aes payload too short: {}", payload.len());
    }
    let mut iv = [0u8; 16];
    for i in 0..16 {
        iv[i] = payload[i] ^ CRYPT_MASK[16 + i];
    }
    let key = &CRYPT_MASK[..16];
    let mut buf = payload[16..].to_vec();
    if buf.len() % 16 != 0 {
        bail!("aes ciphertext not block aligned: {}", buf.len());
    }
    let plain = Decryptor::<Aes128>::new_from_slices(key, &iv)
        .map_err(|e| anyhow::anyhow!("aes key/iv invalid: {e}"))?
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|e| anyhow::anyhow!("aes decrypt failed: {e}"))?;
    let bytes = plain.to_vec();
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .context("aes plaintext is not valid json")?;
    Ok(bytes)
}

fn list(input: &Path, limit_bundles: usize) -> Result<()> {
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let mut total_assets = 0usize;
    let mut failures = 0usize;
    for dat in dats.iter().take(limit_bundles) {
        match read_dat_entry(dat).and_then(|b| unityfs::extract_text_assets(&b)) {
            Ok(assets) => {
                total_assets += assets.len();
                println!(
                    "{}: {} textasset(s)",
                    dat.file_name().unwrap().to_string_lossy(),
                    assets.len()
                );
                for a in &assets {
                    println!(
                        "  - {:<40} {:>9} B  {}  head={}",
                        a.name,
                        a.script.len(),
                        kind_of(&a.script),
                        hex_prefix(&a.script, 8)
                    );
                }
            }
            Err(err) => {
                failures += 1;
                println!(
                    "{}: ERROR {err:#}",
                    dat.file_name().unwrap().to_string_lossy()
                );
            }
        }
    }
    println!(
        "summary: bundles={} assets={} failures={}",
        dats.len().min(limit_bundles),
        total_assets,
        failures
    );
    Ok(())
}

#[derive(Serialize)]
struct AssetMeta {
    name: String,
    len: usize,
    sha256: String,
    kind: &'static str,
    head_hex: String,
    file: String,
}

#[derive(Serialize)]
struct BundleMeta {
    dat: String,
    entry: String,
    assets: Vec<AssetMeta>,
}

#[derive(Serialize)]
struct ManifestMeta {
    tool: String,
    version: String,
    bundles: Vec<BundleMeta>,
}

fn extract(input: &Path, output: &Path, limit_bundles: Option<usize>) -> Result<()> {
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let take = limit_bundles.unwrap_or(dats.len());
    fs::create_dir_all(output.join("raw"))?;

    let mut bundles = Vec::new();
    let mut failures = 0usize;
    for dat in dats.iter().take(take) {
        let stem = dat
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "bundle".to_string());
        let bundle_bytes = match read_dat_entry(dat) {
            Ok(b) => b,
            Err(err) => {
                failures += 1;
                eprintln!("{}: read error: {err:#}", dat.display());
                continue;
            }
        };
        let assets = match unityfs::extract_text_assets(&bundle_bytes) {
            Ok(a) => a,
            Err(err) => {
                failures += 1;
                eprintln!("{}: parse error: {err:#}", dat.display());
                continue;
            }
        };
        let dir = output.join("raw").join(&stem);
        fs::create_dir_all(&dir)?;
        let mut metas = Vec::with_capacity(assets.len());
        for asset in assets {
            let safe = sanitize(&asset.name);
            let file = dir.join(format!("{safe}.bin"));
            fs::write(&file, &asset.script)?;
            let mut hasher = Sha256::new();
            hasher.update(&asset.script);
            metas.push(AssetMeta {
                name: asset.name,
                len: asset.script.len(),
                sha256: hex(&hasher.finalize()),
                kind: kind_of(&asset.script),
                head_hex: hex_prefix(&asset.script, 16),
                file: format!("raw/{stem}/{safe}.bin").replace('\\', "/"),
            });
        }
        bundles.push(BundleMeta {
            dat: dat.file_name().unwrap().to_string_lossy().to_string(),
            entry: stem,
            assets: metas,
        });
    }

    let manifest = ManifestMeta {
        tool: "data-package".to_string(),
        version: "0.1.0-m0".to_string(),
        bundles,
    };
    let manifest_path = output.join("manifest-partial.json");
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

    let total_assets: usize = manifest.bundles.iter().map(|b| b.assets.len()).sum();
    println!(
        "extracted: bundles={} assets={} failures={} manifest={}",
        manifest.bundles.len(),
        total_assets,
        failures,
        manifest_path.display()
    );
    Ok(())
}

fn index_package(package: &Path, schemas_dir: &Path) -> Result<()> {
    let manifest_path = package.join("manifest.json");
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("read manifest {}", manifest_path.display()))?;
    let mut json: serde_json::Value = serde_json::from_str(&text).context("parse manifest json")?;
    let schemas = indexer::load_schemas(schemas_dir)?;
    fs::create_dir_all(package.join("index"))?;

    let mut tables_indexed = 0usize;
    let mut containers_total = 0usize;
    let mut entries_total = 0usize;
    let mut skipped = 0usize;

    let tables = json
        .get_mut("tables")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| anyhow::anyhow!("manifest has no tables"))?;
    for table in tables.iter_mut() {
        let name = table
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let decode = table
            .get("decode")
            .and_then(|v| v.as_str())
            .unwrap_or("fbo")
            .to_string();
        if decode != "fbo" {
            skipped += 1;
            continue;
        }
        let schema = match schemas.get(&name) {
            Some(s) => s,
            None => {
                eprintln!("{name}: no schema, skipped");
                skipped += 1;
                continue;
            }
        };
        let rel = table
            .get("file")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let fbo = fs::read(package.join(&rel)).with_context(|| format!("read {name} fbo"))?;
        let containers = match indexer::build_containers(&fbo, schema) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("{name}: index build failed: {err:#}");
                skipped += 1;
                continue;
            }
        };
        let mut idx_meta: Vec<serde_json::Value> = Vec::new();
        for container in &containers {
            if container.keys.is_empty() {
                continue;
            }
            let file = format!("index/{}.{}.idx", name, container.field);
            let count = indexer::write_index(container, fbo.len(), &package.join(&file))?;
            containers_total += 1;
            entries_total += count;
            idx_meta.push(serde_json::json!({
                "field": container.field,
                "key_kind": container.key_kind,
                "value_type": container.value_type,
                "count": count,
                "file": file,
            }));
        }
        if !idx_meta.is_empty() {
            if let Some(obj) = table.as_object_mut() {
                obj.insert("indexes".to_string(), serde_json::Value::Array(idx_meta));
            }
            tables_indexed += 1;
        }
    }

    // 运行期解码用的合并 schema（类字段表 + 枚举名表）落到包根目录
    let schema_file = "schema.json";
    let (classes, enums) = indexer::write_schema_json(&schemas, &package.join(schema_file))?;

    if let Some(obj) = json.as_object_mut() {
        obj.insert(
            "index_container_count".into(),
            serde_json::json!(containers_total),
        );
        obj.insert("index_entry_count".into(), serde_json::json!(entries_total));
        obj.insert(
            "schema".into(),
            serde_json::json!({
                "file": schema_file,
                "classes": classes,
                "enums": enums,
            }),
        );
    }
    fs::write(&manifest_path, serde_json::to_vec_pretty(&json)?)?;
    eprintln!(
        "indexed: tables={} containers={} entries={} skipped={} schema_classes={} schema_enums={}",
        tables_indexed, containers_total, entries_total, skipped, classes, enums
    );
    Ok(())
}

fn verify(package: &Path) -> Result<()> {
    let manifest_path = package.join("manifest.json");
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("read manifest {}", manifest_path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&text).context("parse manifest json")?;
    let tables = json
        .get("tables")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("manifest has no tables"))?;
    let expected = json
        .get("expected_tables")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    let mut ok = 0usize;
    let mut bad = 0usize;
    let mut index_ok = 0usize;
    for table in tables {
        let name = table
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("<unnamed>");
        let rel = match table.get("file").and_then(|v| v.as_str()) {
            Some(v) => v,
            None => {
                eprintln!("{name}: missing file field");
                bad += 1;
                continue;
            }
        };
        let want_sha = table
            .get("payload_sha256")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let decode = table
            .get("decode")
            .and_then(|v| v.as_str())
            .unwrap_or("fbo");
        let path = package.join(rel);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("{name}: read {rel} failed: {err}");
                bad += 1;
                continue;
            }
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let actual = hex(&hasher.finalize());
        if actual != want_sha {
            eprintln!("{name}: sha256 mismatch");
            bad += 1;
            continue;
        }
        if decode == "fbo" {
            if let Err(err) = validate_fbo(&bytes) {
                eprintln!("{name}: fbo invalid: {err:#}");
                bad += 1;
                continue;
            }
        } else if serde_json::from_slice::<serde_json::Value>(&bytes).is_err() {
            eprintln!("{name}: aes-json invalid");
            bad += 1;
            continue;
        }
        if let Some(indexes) = table.get("indexes").and_then(|v| v.as_array()) {
            let mut index_failed = false;
            for idx in indexes {
                let rel = idx.get("file").and_then(|v| v.as_str()).unwrap_or("");
                let want_count = idx.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                match fs::read(package.join(rel)) {
                    Ok(index_bytes) => match dtnext_data::index::validate_index(&index_bytes) {
                        Ok((count, _kind)) => {
                            if count != want_count {
                                eprintln!("{name}: index {rel} count {count} != {want_count}");
                                index_failed = true;
                            } else {
                                index_ok += 1;
                            }
                        }
                        Err(err) => {
                            eprintln!("{name}: index {rel} invalid: {err:#}");
                            index_failed = true;
                        }
                    },
                    Err(err) => {
                        eprintln!("{name}: index {rel} read failed: {err}");
                        index_failed = true;
                    }
                }
            }
            if index_failed {
                bad += 1;
                continue;
            }
        }
        ok += 1;
    }

    let missing = expected.saturating_sub(tables.len());
    eprintln!(
        "verify: tables_ok={} tables_bad={} tables_present={} expected={} missing={} indexes_ok={}",
        ok,
        bad,
        tables.len(),
        expected,
        missing,
        index_ok
    );
    if bad > 0 {
        bail!("package verification failed: {bad} table(s) invalid");
    }
    Ok(())
}

fn sanitize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            c => out.push(c),
        }
    }
    if out.is_empty() {
        "unnamed".to_string()
    } else {
        out
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hex_prefix(bytes: &[u8], n: usize) -> String {
    hex(&bytes[..bytes.len().min(n)])
}

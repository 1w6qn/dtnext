//! 从当前发布引用的本地资源提取 LevelData，供离线查看关卡结构。
use anyhow::{Context, Result, ensure};
use clap::Parser;
use dtnext_data::{Record, Schema, fbo, resources};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

const LEVEL: &str = "clz_Torappu_LevelData";
const ACTION: &str = "clz_Torappu_LevelData_WaveData_FragmentData_ActionData";
const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "data/resources")]
    resources: PathBuf,
    #[arg(long, default_value = "data/resource-cache/bundles")]
    bundles: PathBuf,
    /// 可选 PC 游戏根目录。指定后只读同版安装资源，未指定时读取本地缓存。
    #[arg(long)]
    game: Option<PathBuf>,
    #[arg(long)]
    out: PathBuf,
}

// Unity AssetBundle.m_Container 中每个路径指向一个 AssetInfo。
// 同名资源可能分属不同玩法，必须按所在包恢复完整路径。
fn level_paths(file: &[u8]) -> Result<BTreeMap<String, String>> {
    fn count(data: &mut &[u8]) -> Result<usize> {
        let mut n = [0; 4];
        data.read_exact(&mut n)?;
        Ok(u32::from_le_bytes(n) as usize)
    }
    fn string<'a>(data: &mut &'a [u8]) -> Result<&'a str> {
        let size = count(data)?;
        let text = std::str::from_utf8(data.get(..size).context("路径截断")?)?;
        *data = data
            .get(size.next_multiple_of(4)..)
            .context("路径对齐错误")?;
        Ok(text)
    }
    let mut paths = BTreeMap::new();
    for mut data in dtnext_unityfs::objects(file, 142)? {
        let _name = string(&mut data)?;
        let preload = count(&mut data)?;
        data = data
            .get(preload.checked_mul(12).context("预加载表越界")?..)
            .context("预加载表截断")?;
        for _ in 0..count(&mut data)? {
            let path = string(&mut data)?;
            data = data.get(20..).context("AssetInfo 截断")?;
            let Some(id) = path
                .strip_prefix("dyn/gamedata/levels/")
                .and_then(|s| s.strip_suffix(".bytes"))
            else {
                continue;
            };
            ensure!(
                !id.contains(['\\', ':']) && !id.contains("__"),
                "路径无效 {id}"
            );
            let name = id.rsplit('/').next().unwrap().to_ascii_lowercase();
            if !name.starts_with("level_") {
                continue;
            }
            ensure!(
                paths
                    .insert(name, id.to_ascii_lowercase().replace('/', "__"))
                    .is_none(),
                "包内同名关卡，无法匹配 {id}"
            );
        }
    }
    Ok(paths)
}

// 同一资源在不同发布中的下载顺序 cid 可以改变，只有旧清单能证明其余元数据没变。
fn cache_stamps(resources: &Path) -> Result<BTreeMap<String, Value>> {
    let mut entries = BTreeMap::new();
    for dir in fs::read_dir(resources.join("releases"))? {
        let dir = dir?;
        let id = dir.file_name();
        let Ok(manifest) = resources::read_release_manifest(&dir.path(), &id.to_string_lossy())
        else {
            continue;
        };
        let Some(hash) = manifest.files.get("hot_update_list.json") else {
            continue;
        };
        let Ok(raw) = fs::read(dir.path().join("hot_update_list.json")) else {
            continue;
        };
        if resources::sha256(&raw) != *hash {
            continue;
        }
        let hot: Value = dtnext_json::from_slice(&raw)?;
        for row in hot["abInfos"].as_array().into_iter().flatten() {
            if row["name"].as_str().is_some_and(|s| s.starts_with("anon/")) {
                entries.insert(resources::sha256(&serde_json::to_vec(row)?), row.clone());
            }
        }
    }
    Ok(entries)
}

fn cached(path: &Path, entry: &Value, stamps: &BTreeMap<String, Value>) -> Result<Vec<u8>> {
    let sidecar: Value = dtnext_json::from_slice(&fs::read(path.with_extension("json"))?)?;
    let mut old = stamps
        .get(sidecar["metadata"].as_str().context("缺少缓存来源")?)
        .context("缓存来源不在已知发布中")?
        .clone();
    old["cid"] = entry["cid"].clone();
    ensure!(&old == entry, "缓存版本不符");
    let size = fs::metadata(path)?.len();
    ensure!(
        size <= LIMIT && Some(size) == entry["totalSize"].as_u64(),
        "缓存大小不符"
    );
    let dat = fs::read(path)?;
    ensure!(sidecar["sha256"] == resources::sha256(&dat), "缓存摘要不符");
    let mut zip = zip::ZipArchive::new(Cursor::new(dat))?;
    ensure!(zip.len() == 1, "资源包条目数量错误");
    let asset = zip.by_index(0)?;
    ensure!(
        Some(asset.name()) == entry["name"].as_str(),
        "缓存文件名不符"
    );
    ensure!(
        asset.size() <= LIMIT && Some(asset.size()) == entry["abSize"].as_u64(),
        "解压长度不符"
    );
    let mut bytes = Vec::new();
    asset.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        Some(bytes.len() as u64) == entry["abSize"].as_u64(),
        "资源展开不完整"
    );
    Ok(bytes)
}

fn collect(args: &Args, manifest: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let hot: Value = dtnext_json::from_slice(manifest)?;
    let installed = if let Some(game) = &args.game {
        let root = game.join("Arknights_Data").canonicalize()?;
        let updates = root.join("PersistentData/Bundles");
        let base = root.join("StreamingAssets/AB/Windows");
        let factory: Value =
            dtnext_json::from_slice(&fs::read(base.join("hot_update_list.json"))?)?;
        ensure!(
            fs::read(updates.join("hot_update_list.json"))? == manifest,
            "安装目录资源清单与当前发布不符"
        );
        Some((root, updates, base, factory))
    } else {
        None
    };
    let mut levels = BTreeMap::new();
    let mut missing = 0;
    let stamps = if installed.is_none() {
        cache_stamps(&args.resources)?
    } else {
        BTreeMap::new()
    };
    for entry in hot["abInfos"].as_array().context("缺少 abInfos")? {
        let Some(hash) = entry["name"]
            .as_str()
            .and_then(|s| s.strip_prefix("anon/")?.strip_suffix(".bin"))
        else {
            continue;
        };
        ensure!(
            hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "匿名包名无效"
        );
        let bytes = if let Some((root, updates, base, factory)) = &installed {
            let name = format!("anon/{hash}.bin");
            let mut path = updates.join(&name);
            if !path.try_exists()? {
                ensure!(
                    factory["abInfos"]
                        .as_array()
                        .context("缺少出厂资源清单")?
                        .iter()
                        .any(|row| row["name"] == name
                            && row["abSize"] == entry["abSize"]
                            && row["md5"] == entry["md5"]
                            && row["md5"].is_string()),
                    "出厂包不匹配 {name}"
                );
                path = base.join(&name);
            }
            let path = path.canonicalize()?;
            ensure!(path.starts_with(root), "资源路径越界");
            let size = fs::metadata(&path)?.len();
            ensure!(
                size <= LIMIT && Some(size) == entry["abSize"].as_u64(),
                "安装资源大小异常 {name}"
            );
            fs::read(path)?
        } else {
            let path = args.bundles.join(format!("anon_{hash}.dat"));
            if !path.try_exists()? {
                missing += 1;
                continue;
            }
            cached(&path, entry, &stamps).with_context(|| format!("读取 {}", path.display()))?
        };
        let bundle = dtnext_unityfs::open(&bytes)?;
        let file = bundle.serialized_file()?;
        let mut paths = level_paths(file).with_context(|| format!("读取包路径 {hash}"))?;
        if paths.is_empty() {
            continue;
        }
        let before = levels.len();
        for asset in dtnext_unityfs::parse_serialized_file(file)? {
            let Some(key) = paths.remove(&asset.name.to_ascii_lowercase()) else {
                continue;
            };
            let data = asset.script.get(128..).context("缺少 FBO 载荷")?;
            ensure!(fbo::root_table(data).is_some(), "{key} 根表无效");
            ensure!(
                levels.insert(key.clone(), data.to_vec()).is_none(),
                "同名文件冲突 {key}"
            );
        }
        ensure!(paths.is_empty(), "包内缺失 {} 个关卡", paths.len());
        println!(
            "{hash} {} sha256={}",
            levels.len() - before,
            resources::sha256(&bytes)
        );
    }
    if missing != 0 {
        eprintln!("本地缓存缺少 {missing} 个匿名包，仅导出已缓存资源");
    }
    ensure!(!levels.is_empty(), "本地未找到当前发布的关卡资源");
    Ok(levels)
}

// 2.8.01 的序列化顺序与 schema 声明顺序不同，按出兵字段的对齐、布尔宽度和路线边界确定整批布局。
fn level_schema(path: &Path, levels: &BTreeMap<String, Vec<u8>>) -> Result<Schema> {
    let bytes = fs::read(path)?;
    let schema = Schema::from_bytes(&bytes)?;
    let class = schema.class(LEVEL).context("缺少 LevelData")?;
    let action = schema.class(ACTION).context("缺少 ActionData")?;
    let route = action.field("RouteIndex").context("缺少 RouteIndex")?.slot;
    let extra = action
        .field("UseExtraRoute")
        .context("缺少 UseExtraRoute")?
        .slot;
    let mut votes = [0, 0];
    for data in levels.values() {
        let level = Record::new(
            data,
            fbo::root_table(data).context("缺少根表")?,
            class,
            &schema,
        )
        .context("关卡无效")?;
        let caps = ["Routes", "ExtraRoutes"].map(|field| level.list(field).map_or(0, |s| s.len()));
        for a in level
            .records("Waves")
            .flat_map(|w| w.records("Fragments"))
            .flat_map(|f| f.records("Actions"))
        {
            if a.i64("ActionType").unwrap_or_default() != 0 {
                continue;
            }
            let valid = [(route, extra), (extra, route)].map(|(r, e)| {
                let flag =
                    fbo::field_pos(data, a.pos(), e).map_or(Some(0), |p| data.get(p).copied());
                let Some(&cap) = flag.and_then(|f| caps.get(f as usize)) else {
                    return false;
                };
                fbo::field_pos(data, a.pos(), r).map_or(cap > 0, |p| {
                    p % 4 == 0
                        && fbo::read_int(data, p, 4).is_some_and(|i| i >= 0 && (i as usize) < cap)
                })
            });
            match valid {
                [true, false] => votes[0] += 1,
                [false, true] => votes[1] += 1,
                _ => {}
            }
        }
    }
    println!("route layout votes (declared, swapped) {votes:?}");
    ensure!(
        (votes[0] > 0) ^ (votes[1] > 0),
        "无法确定一致的路线字段布局"
    );
    if votes[0] > 0 {
        return Ok(schema);
    }
    let mut raw: Value = dtnext_json::from_slice(&bytes)?;
    for field in raw["classes"][ACTION]
        .as_array_mut()
        .context("缺少 ActionData 字段")?
    {
        match field["name"].as_str() {
            Some("RouteIndex") => field["slot"] = Value::from(extra),
            Some("UseExtraRoute") => field["slot"] = Value::from(route),
            _ => (),
        }
    }
    Schema::from_bytes(&serde_json::to_vec(&raw)?)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let release = resources::load_current(&args.resources)?;
    let dir = release.package_path().context("发布缺少数据包")?;
    let hot = fs::read(release.root.join("hot_update_list.json"))?;
    let levels = collect(&args, &hot)?;
    let schema = level_schema(&dir.join("schema.json"), &levels)?;
    let class = schema.class(LEVEL).context("缺少 LevelData schema")?;
    fs::create_dir_all(&args.out)?;
    let mut written = 0;
    for (key, data) in &levels {
        let record = Record::new(
            data,
            fbo::root_table(data).context("缺少根表")?,
            class,
            &schema,
        )
        .context("LevelData 根表无效")?;
        let level = record.json().with_context(|| format!("解析 {key}"))?;
        if level["mapData"]["map"].is_null() {
            eprintln!("跳过无地图资源 {key}");
            continue;
        }
        ensure!(
            level["mapData"]["map"]["matrixData"].is_array(),
            "地图数据无效 {key}"
        );
        let json = serde_json::to_vec(&level)?;
        let dest = args.out.join(format!("{key}.json"));
        if dest.try_exists()? {
            ensure!(fs::read(&dest)? == json, "同名关卡内容不一致 {key}");
        } else {
            fs::File::create_new(dest)?.write_all(&json)?;
        }
        written += 1;
    }
    println!("{} {written}/{}", release.id, levels.len());
    Ok(())
}

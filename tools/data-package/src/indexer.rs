//! 内容包索引生成：schema 驱动，从 FBO 里找出「容器字段（dict/vec）」并产出主键索引。
//!
//! 索引文件格式（与 docs/data/04-assets.md 提案一致）：
//!   [0..4)   magic "DPI1"
//!   [4..6)   format_version=1 (u16 LE)
//!   [6]      key_kind: 0=u32, 1=utf8
//!   [7]      flags: bit0=已排序
//!   [8..12)  count u32
//!   [12..16) key_bytes u32
//!   [16..24) fbo_bytes u64
//!   [24..32) reserved
//!   [32..32+4c)             record_offset u32[count]
//!   [32+4c..32+8c)          key_offset u32[count]      (utf8: offset into key_pool; u32: 0)
//!   [32+8c..32+8c+key_bytes) key_pool (UTF-8)
//!
//! 记录偏移 = FBO 内「值表/记录表」的绝对字节位置，运行期可直接 flatbuffers::Table::new。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: String,
    pub slot: usize,
}

#[derive(Debug, Clone)]
pub struct Schema {
    pub root: String,
    pub tables: HashMap<String, Vec<Field>>,
    /// 枚举：名字 → (枚举值 → 名字)。构建期落盘，运行期按整数查名字。
    pub enums: HashMap<String, BTreeMap<String, i64>>,
}

pub fn load_schemas(dir: &Path) -> Result<HashMap<String, Schema>> {
    // 目录遍历顺序不稳定：先排序，保证同一 schema 目录每次产出同样的合并结果。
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

    let mut out = HashMap::new();
    for path in paths {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let text = std::fs::read_to_string(&path)?;
        let json: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("parse schema {}", path.display()))?;
        let root = json
            .get("root")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("schema {} has no root", path.display()))?
            .to_string();
        let mut tables = HashMap::new();
        if let Some(obj) = json.get("tables").and_then(|v| v.as_object()) {
            for (name, fields) in obj {
                let mut list = Vec::new();
                if let Some(arr) = fields.as_array() {
                    for f in arr {
                        let fname = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        let slot = f.get("slot").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if !fname.is_empty() && !ftype.is_empty() {
                            list.push(Field {
                                name: fname.to_string(),
                                ty: ftype.to_string(),
                                slot,
                            });
                        }
                    }
                }
                tables.insert(name.clone(), list);
            }
        }
        let mut enums: HashMap<String, BTreeMap<String, i64>> = HashMap::new();
        if let Some(obj) = json.get("enums").and_then(|v| v.as_object()) {
            for (name, members) in obj {
                let mut map = BTreeMap::new();
                if let Some(members) = members.as_object() {
                    for (member, value) in members {
                        if let Some(v) = value.as_i64() {
                            map.insert(member.clone(), v);
                        }
                    }
                }
                if !map.is_empty() {
                    enums.insert(name.clone(), map);
                }
            }
        }
        out.insert(
            name,
            Schema {
                root,
                tables,
                enums,
            },
        );
    }
    Ok(out)
}

/// 把全部 schema 合并成一份运行期可查的 schema.json（类字段表 + 枚举名表）。
///
/// 同一个类出现在多份 schema 里时按文件名排序取第一个（实测只有 3 个 sandbox 相关
/// 类有差异，且 sandbox_table 走 AES-JSON 分支，不进 FBO 索引）。
pub fn write_schema_json(
    schemas: &HashMap<String, Schema>,
    out_path: &Path,
) -> Result<(usize, usize)> {
    let mut names: Vec<&String> = schemas.keys().collect();
    names.sort();

    let mut classes: BTreeMap<&str, &Vec<Field>> = BTreeMap::new();
    let mut enums: BTreeMap<&str, &BTreeMap<String, i64>> = BTreeMap::new();
    for name in names {
        let schema = &schemas[name];
        for (class, fields) in &schema.tables {
            classes.entry(class.as_str()).or_insert(fields);
        }
        for (name, members) in &schema.enums {
            enums.entry(name.as_str()).or_insert(members);
        }
    }

    let class_json: serde_json::Map<String, serde_json::Value> = classes
        .iter()
        .map(|(name, fields)| {
            let list: Vec<serde_json::Value> = fields
                .iter()
                .map(|f| serde_json::json!({"name": f.name, "ty": f.ty, "slot": f.slot}))
                .collect();
            (name.to_string(), serde_json::Value::Array(list))
        })
        .collect();
    let enum_json: serde_json::Map<String, serde_json::Value> = enums
        .iter()
        .map(|(name, members)| {
            let obj: serde_json::Map<String, serde_json::Value> = members
                .iter()
                .map(|(k, v)| (k.clone(), serde_json::json!(v)))
                .collect();
            (name.to_string(), serde_json::Value::Object(obj))
        })
        .collect();

    let doc = serde_json::json!({
        "version": 1,
        "classes": serde_json::Value::Object(class_json),
        "enums": serde_json::Value::Object(enum_json),
    });
    std::fs::write(out_path, serde_json::to_vec(&doc)?)
        .with_context(|| format!("write schema json {}", out_path.display()))?;
    Ok((classes.len(), enums.len()))
}

fn u16le(buf: &[u8], off: usize) -> Option<u16> {
    if off + 2 > buf.len() {
        return None;
    }
    Some(u16::from_le_bytes([buf[off], buf[off + 1]]))
}

fn u32le(buf: &[u8], off: usize) -> Option<u32> {
    if off + 4 > buf.len() {
        return None;
    }
    Some(u32::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
    ]))
}

fn i32le(buf: &[u8], off: usize) -> Option<i32> {
    u32le(buf, off).map(|v| v as i32)
}

/// flatbuffers 字段偏移：vtable 语义，slot 是 vtable 字节偏移（4/6/8...）。
fn field_offset(buf: &[u8], pos: usize, slot: usize) -> Option<usize> {
    if pos < 4 || pos + 4 > buf.len() {
        return None;
    }
    let soff = i32le(buf, pos)?;
    if soff == 0 {
        return None;
    }
    let vt = (pos as i64 - soff as i64) as usize;
    if vt + 2 > buf.len() {
        return None;
    }
    let vtable_size = u16le(buf, vt)? as usize;
    if vtable_size < 4 || slot + 2 > vtable_size || vt + slot + 2 > buf.len() {
        return None;
    }
    let entry = u16le(buf, vt + slot)?;
    if entry == 0 {
        return None;
    }
    Some(pos + entry as usize)
}

fn read_string(buf: &[u8], off: usize) -> Option<String> {
    let rel = u32le(buf, off)? as usize;
    let str_pos = off.checked_add(rel)?;
    let len = u32le(buf, str_pos)? as usize;
    let start = str_pos.checked_add(4)?;
    if start + len > buf.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[start..start + len]).to_string())
}

/// 容器（顶层 dict/vec 字段）解析结果。
pub struct Container {
    pub field: String,
    pub key_kind: &'static str, // "utf8" | "u32"
    pub value_type: String,
    pub record_offsets: Vec<u32>,
    pub keys: Vec<Vec<u8>>,
}

fn key_from_record(buf: &[u8], record_pos: usize, fields: &[Field]) -> Option<(String, String)> {
    // 字符串键：优先 *Id/id 字段，其次第一个 string 字段。
    let mut candidates: Vec<&Field> = fields.iter().filter(|f| f.ty == "string").collect();
    candidates.sort_by_key(|f| {
        let lower = f.name.to_ascii_lowercase();
        if lower == "id" || lower.ends_with("id") {
            0
        } else {
            1
        }
    });
    for f in candidates {
        if let Some(off) = field_offset(buf, record_pos, f.slot) {
            if let Some(key) = read_string(buf, off) {
                if !key.is_empty() {
                    return Some((key, f.name.clone()));
                }
            }
        }
    }
    None
}

pub fn build_containers(fbo: &[u8], schema: &Schema) -> Result<Vec<Container>> {
    let root_pos = u32le(fbo, 0).ok_or_else(|| anyhow::anyhow!("fbo too small"))? as usize;
    let root_fields = schema
        .tables
        .get(&schema.root)
        .ok_or_else(|| anyhow::anyhow!("schema root {} not found", schema.root))?;

    let mut out = Vec::new();
    for field in root_fields {
        let Some(ty) = field.ty.strip_prefix("vec:") else {
            continue;
        };
        // 只处理 dict 容器（string/int/enum 键）与 vec:clz_ 记录容器。
        let is_dict = ty.starts_with("dict__") || ty.starts_with("kvp__");
        let is_record_vec = ty.starts_with("clz_");
        if !is_dict && !is_record_vec {
            continue;
        }
        let Some(field_off) = field_offset(fbo, root_pos, field.slot) else {
            continue;
        };
        let Some(vec_rel) = u32le(fbo, field_off) else {
            continue;
        };
        let vec_pos = field_off + vec_rel as usize;
        let Some(len) = u32le(fbo, vec_pos) else {
            continue;
        };
        let base = vec_pos + 4;
        if len as usize > fbo.len() / 4 {
            continue;
        }

        let mut record_offsets: Vec<u32> = Vec::new();
        let mut keys: Vec<Vec<u8>> = Vec::new();
        let mut key_kind = "utf8";

        for i in 0..len as usize {
            let child_pos = base + 4 * i;
            let Some(child_rel) = u32le(fbo, child_pos) else {
                continue;
            };
            let elem_pos = child_pos + child_rel as usize;
            if elem_pos >= fbo.len() {
                continue;
            }
            if is_dict {
                let dict_name = ty;
                let dict_fields = match schema.tables.get(dict_name) {
                    Some(f) => f,
                    None => continue,
                };
                let key_field = dict_fields.iter().find(|f| f.name == "Key");
                let value_field = dict_fields.iter().find(|f| f.name == "Value");
                let (Some(kf), Some(vf)) = (key_field, value_field) else {
                    continue;
                };
                let Some(key_off) = field_offset(fbo, elem_pos, kf.slot) else {
                    continue;
                };
                let key_bytes = match kf.ty.as_str() {
                    "string" => match read_string(fbo, key_off) {
                        Some(s) => s.into_bytes(),
                        None => continue,
                    },
                    "int" | "enum" => {
                        key_kind = "u32";
                        match i32le(fbo, key_off) {
                            Some(v) => v.to_string().into_bytes(),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                let Some(value_off) = field_offset(fbo, elem_pos, vf.slot) else {
                    continue;
                };
                let Some(value_rel) = u32le(fbo, value_off) else {
                    continue;
                };
                let record_pos = value_off + value_rel as usize;
                if record_pos >= fbo.len() {
                    continue;
                }
                keys.push(key_bytes);
                record_offsets.push(record_pos as u32);
            } else {
                // vec:clz_X：键来自记录自身字段（记录内字符串记录 id）
                let record_type = ty;
                let Some(fields) = schema.tables.get(record_type) else {
                    continue;
                };
                let Some((key, _)) = key_from_record(fbo, elem_pos, fields) else {
                    continue;
                };
                keys.push(key.into_bytes());
                record_offsets.push(elem_pos as u32);
            }
        }

        // 排序（按 key 字节序），并同步 record_offsets。
        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
        let keys: Vec<Vec<u8>> = order.iter().map(|&i| keys[i].clone()).collect();
        let record_offsets: Vec<u32> = order.iter().map(|&i| record_offsets[i]).collect();

        out.push(Container {
            field: field.name.clone(),
            key_kind,
            value_type: ty.to_string(),
            record_offsets,
            keys,
        });
    }
    Ok(out)
}

/// 写索引文件，返回 (路径, count, key_kind)。
pub fn write_index(container: &Container, fbo_len: usize, out_path: &Path) -> Result<usize> {
    let count = container.keys.len();
    let key_bytes: usize = container.keys.iter().map(|k| k.len()).sum();
    let mut buf: Vec<u8> = Vec::with_capacity(32 + count * 8 + key_bytes);
    buf.extend_from_slice(b"DPI1");
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.push(if container.key_kind == "u32" { 0 } else { 1 });
    buf.push(1); // sorted
    buf.extend_from_slice(&(count as u32).to_le_bytes());
    buf.extend_from_slice(&(key_bytes as u32).to_le_bytes());
    buf.extend_from_slice(&(fbo_len as u64).to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // reserved

    let record_off_start = buf.len();
    buf.resize(record_off_start + count * 4, 0);
    let key_off_start = buf.len();
    buf.resize(key_off_start + count * 4, 0);
    let pool_start = buf.len();
    let mut pool: Vec<u8> = Vec::with_capacity(key_bytes);
    for (i, key) in container.keys.iter().enumerate() {
        let rec = container.record_offsets[i];
        buf[record_off_start + i * 4..record_off_start + i * 4 + 4]
            .copy_from_slice(&rec.to_le_bytes());
        let off = pool.len() as u32;
        buf[key_off_start + i * 4..key_off_start + i * 4 + 4].copy_from_slice(&off.to_le_bytes());
        pool.extend_from_slice(key);
    }
    buf.extend_from_slice(&pool);
    debug_assert_eq!(pool_start + key_bytes, buf.len());
    std::fs::write(out_path, &buf)?;
    Ok(count)
}

/// 校验索引文件结构，返回 (count, key_kind)。
pub fn validate_index_file(bytes: &[u8]) -> Result<(usize, u8)> {
    if bytes.len() < 32 || &bytes[0..4] != b"DPI1" {
        bail!("bad index magic");
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != 1 {
        bail!("unsupported index version {version}");
    }
    let key_kind = bytes[6];
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let key_bytes = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let fbo_bytes = u64::from_le_bytes(bytes[16..24].try_into().unwrap()) as usize;
    let need = 32 + count * 8 + key_bytes;
    if need != bytes.len() {
        bail!("index size mismatch: need {need}, got {}", bytes.len());
    }
    // 记录偏移必须落在 FBO 内
    for i in 0..count {
        let off =
            u32::from_le_bytes(bytes[32 + i * 4..32 + i * 4 + 4].try_into().unwrap()) as usize;
        if off >= fbo_bytes {
            bail!("record offset {off} out of fbo range {fbo_bytes}");
        }
    }
    Ok((count, key_kind))
}

use super::read_json;
use anyhow::{Context, Result, ensure};
use clap::Parser;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

/// 从匹配客户端版本的 C# 类型声明更新卫戍协议的活动表结构。
#[derive(Parser)]
#[command(bin_name = "cargo xtask autochess-schema", no_binary_name = true)]
struct AutoChessSchema {
    #[arg(long)]
    reference: PathBuf,
    #[arg(long, default_value = "data/schemas/activity_table.json")]
    schema: PathBuf,
}

enum Declaration {
    Enum(Map<String, Value>),
    Class {
        base: String,
        fields: Vec<(String, String)>,
    },
}

fn declarations(path: &Path) -> Result<HashMap<String, Declaration>> {
    let header = Regex::new(
        r"^public (?:sealed |abstract |static )?(class|struct|enum) ([\w.]+)(?: : (.*))?",
    )?;
    let constant = Regex::new(r"^\s+public const \S+ (\w+) = (-?\d+);")?;
    let field = Regex::new(r"^\s+public (.+?) (\w+);")?;
    let mut types = HashMap::new();
    let mut current = None;
    for line in
        BufReader::new(File::open(path).with_context(|| path.display().to_string())?).lines()
    {
        let line = line?;
        let line = line.trim_start_matches('\u{feff}');
        if let Some(m) = header.captures(line) {
            let decl = if &m[1] == "enum" {
                Declaration::Enum(Map::new())
            } else {
                Declaration::Class {
                    base: m.get(3).map_or("", |s| s.as_str()).to_owned(),
                    fields: Vec::new(),
                }
            };
            current = Some(m[2].to_owned());
            types.insert(m[2].to_owned(), decl);
        } else if line == "}" || line.trim_start().starts_with("// Methods") {
            current = None;
        } else if let Some(decl) = current.as_ref().and_then(|name| types.get_mut(name)) {
            match decl {
                Declaration::Enum(items) => {
                    if let Some(m) = constant.captures(line) {
                        items.insert(m[1].to_owned(), m[2].parse::<i64>()?.into());
                    }
                }
                Declaration::Class { fields, .. } => {
                    if let Some(m) = field.captures(line) {
                        if !["static ", "const ", "readonly "]
                            .iter()
                            .any(|p| m[1].starts_with(*p))
                        {
                            fields.push((m[2].to_owned(), m[1].to_owned()));
                        }
                    }
                }
            }
        }
    }
    Ok(types)
}

fn split_at_top_level_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return (s[..i].trim(), Some(s[i + 1..].trim())),
            _ => {}
        }
    }
    (s.trim(), None)
}

struct Schema<'a> {
    types: &'a HashMap<String, Declaration>,
    data: &'a mut Value,
    generated: Map<String, Value>,
}

impl Schema<'_> {
    fn vector(&mut self, item: String, element: bool) -> String {
        let vector = format!("vec:{item}");
        if !element {
            return vector;
        }
        let wrapper = format!("list_{item}");
        self.generated.insert(
            wrapper.clone(),
            json!([{"name":"Items", "type":vector, "slot":4}]),
        );
        wrapper
    }

    fn convert(&mut self, ty: &str, element: bool) -> Result<String> {
        let scalar = match ty {
            "System.String" => "string",
            "System.Boolean" => "bool",
            "System.Int32" => "int",
            "System.UInt32" => "uint",
            "System.Int64" => "long",
            "System.UInt64" => "ulong",
            "System.Byte" => "ubyte",
            "System.SByte" => "byte",
            "System.Int16" => "short",
            "System.UInt16" => "ushort",
            "System.Single" => "float",
            "System.Double" => "double",
            _ => "",
        };
        if !scalar.is_empty() {
            return Ok(scalar.to_owned());
        }
        let generic = |prefix| ty.strip_prefix(prefix).and_then(|s| s.strip_suffix('>'));
        if let Some(item) =
            generic("System.Collections.Generic.List<").or_else(|| ty.strip_suffix("[]"))
        {
            let item = self.convert(item.trim(), true)?;
            return Ok(self.vector(item, element));
        }
        // VersionPatchData<T> 按基类 Dictionary<string, T> 序列化。
        if let Some(item) = generic("Torappu.VersionPatchData<") {
            return self.convert(
                &format!("System.Collections.Generic.Dictionary<System.String,{item}>"),
                element,
            );
        }
        if let Some(args) = generic("System.Collections.Generic.Dictionary<")
            .or_else(|| generic("Torappu.ListDict<"))
        {
            return self.dictionary(ty, args, element);
        }
        self.named_type(ty, element)
    }

    fn dictionary(&mut self, ty: &str, args: &str, element: bool) -> Result<String> {
        let (key, value) = split_at_top_level_comma(args);
        let value = value
            .filter(|s| split_at_top_level_comma(s).1.is_none())
            .with_context(|| format!("字典类型无效 {ty}"))?;
        let key = self.convert(key, true)?;
        let value = self.convert(value, false)?;
        let pair = format!("dict__{key}__{value}");
        self.generated.insert(
            pair.clone(),
            json!([
                {"name":"Key", "type":key, "slot":4},
                {"name":"Value", "type":value, "slot":6}
            ]),
        );
        Ok(self.vector(pair, element))
    }

    fn named_type(&mut self, ty: &str, element: bool) -> Result<String> {
        let id = ty.replace('.', "_");
        let (base, fields) = match self
            .types
            .get(ty)
            .with_context(|| format!("不支持的卫戍协议字段类型 {ty}"))?
        {
            Declaration::Enum(items) => {
                self.data["enums"][format!("enum__{id}")] = Value::Object(items.clone());
                return Ok("enum".to_owned());
            }
            Declaration::Class { base, fields } => (split_at_top_level_comma(base).0, fields),
        };
        if fields.is_empty()
            && (base.starts_with("System.Collections.Generic.List<")
                || base.starts_with("System.Collections.Generic.Dictionary<"))
        {
            return self.convert(base, element);
        }
        let name = format!("clz_{id}");
        if self.generated.contains_key(&name)
            || (!ty.starts_with("Torappu.ActAutoChess")
                && !ty.starts_with("Torappu.AutoChess")
                && self.data["tables"].get(&name).is_some())
        {
            return Ok(name);
        }
        // 先占位，允许字段递归引用本表。
        self.generated.insert(name.clone(), Value::Null);
        let mut result = Vec::with_capacity(fields.len());
        for (i, (field, field_type)) in fields.iter().enumerate() {
            let mut chars = field.chars();
            let first = chars.next().context("字段名为空")?.to_uppercase();
            let field = format!("{first}{}", chars.as_str());
            let field_type = self.convert(field_type, false)?;
            result.push(json!({"name":field, "type":field_type, "slot":4 + 2 * i}));
        }
        self.generated.insert(name.clone(), Value::Array(result));
        Ok(name)
    }
}

pub(crate) fn autochess_schema(args: &[String]) -> Result<()> {
    let opts = AutoChessSchema::parse_from(args);
    let mut data = read_json(&opts.schema)?;
    ensure!(
        data["tables"].is_object() && data["enums"].is_object(),
        "活动表 schema 缺少 tables 或 enums"
    );
    let types = declarations(&opts.reference)?;
    // 按本版字段重新收集卫戍协议专属枚举，避免已删除的字段留下孤立定义。
    data["enums"]
        .as_object_mut()
        .context("缺少活动表枚举")?
        .retain(|name, _| {
            !name.starts_with("enum__Torappu_AutoChess")
                && !name.starts_with("enum__Torappu_ActAutoChess")
        });
    let mut schema = Schema {
        types: &types,
        data: &mut data,
        generated: Map::new(),
    };
    schema.convert("Torappu.ActAutoChessData", false)?;
    schema.convert("Torappu.AutoChessData", false)?;
    let version = schema.convert("Torappu.VersionPatchData<Torappu.ActAutoChessData>", false)?;
    let generated = schema.generated;
    let count = generated.len();
    let tables = data["tables"].as_object_mut().context("缺少活动表结构")?;
    let pair = "dict__string__clz_Torappu_VersionPatchData_1_Torappu_ActAutoChessData_";
    let value = tables
        .get_mut(pair)
        .and_then(Value::as_array_mut)
        .and_then(|fields| fields.iter_mut().find(|field| field["name"] == "Value"))
        .context("活动表缺少卫戍协议版本映射")?;
    value["type"] = Value::String(version);
    tables.extend(generated);
    // 2.7.91 声明中的两个枚举偏移一位。V3_1 FBO 槽位与 2.7.92 原生元数据一致。
    data["enums"]["enum__Torappu_ActAutoChessModeType"] = json!({
        "NONE":-1, "LOCAL":0, "SINGLE":1, "MULTI":2
    });
    data["enums"]["enum__Torappu_ActAutoChessModeDifficultyType"] = json!({
        "NONE":-1, "TRAINING":0, "FUNNY":1, "NORMAL":2, "HARD":3, "ABYSS":4, "FAST":5
    });
    let mut output =
        tempfile::NamedTempFile::new_in(opts.schema.parent().context("schema 路径无效")?)?;
    writeln!(output, "{data}")?;
    output.persist(&opts.schema)?;
    println!(
        "已根据 {} 更新卫戍协议的 {count} 张表",
        opts.reference.display()
    );
    Ok(())
}

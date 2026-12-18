//! 运行期 schema：内容包 schema.json 的只读视图（类字段表 + 枚举名表）。
//!
//! 由 tools/data-package 的 index 子命令从官方 fbs-schemas 合并落盘，运行期只读、
//! 不解析 FlatBuffers 描述文件。字段的 slot 是 vtable 字节偏移（4/6/8...）。

use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::fbo;

/// 字段的读取形态（决定读几个字节 / 怎么跳）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Str,
    Bool,
    F32,
    F64,
    /// 整数，参数为字节宽度（1/2/4/8）。
    Int(u8),
    /// 子表（uoffset）。
    Table,
    /// 子表数组（uoffset 数组）。
    VecTable,
    VecStr,
    VecF32,
    VecF64,
    VecBool,
    /// 整数数组，参数为元素字节宽度。
    VecInt(u8),
    Unknown,
}

#[derive(Debug, Clone)]
pub struct SchemaField {
    pub name: String,
    pub ty: String,
    pub slot: usize,
    pub kind: Kind,
    /// kind = Table / VecTable 时的类名。
    pub class: Option<String>,
}

#[derive(Debug)]
pub struct ClassDef {
    pub name: String,
    pub fields: Vec<SchemaField>,
    by_name: HashMap<String, usize>,
}

impl ClassDef {
    fn new(name: &str, mut fields: Vec<SchemaField>) -> Self {
        fields.sort_by_key(|field| field.slot);
        let by_name = fields
            .iter()
            .enumerate()
            .map(|(index, field)| (field.name.clone(), index))
            .collect();
        Self {
            name: name.into(),
            fields,
            by_name,
        }
    }

    pub fn field(&self, name: &str) -> Option<&SchemaField> {
        self.by_name.get(name).map(|&i| &self.fields[i])
    }
}

#[derive(Debug, Default)]
pub struct EnumDef {
    by_value: HashMap<i64, String>,
}

impl EnumDef {
    pub fn name(&self, value: i64) -> Option<&str> {
        self.by_value.get(&value).map(String::as_str)
    }
}

#[derive(Debug, Default)]
pub struct Schema {
    classes: HashMap<String, ClassDef>,
    enums: HashMap<String, EnumDef>,
}

/// Embedded overlay for medal tables with the expanded 2.8.01 layout.
const MEDAL_LAYOUT_OVERLAY: &[(&str, &[(&str, &str, usize)])] = &[
    ("clz_Torappu_MedalData", &[
        ("MedalList", "vec:clz_Torappu_MedalPerData", 4),
        ("MedalTypeData", "vec:dict__string__clz_Torappu_MedalTypeData", 6),
        ("MedalLinkData", "vec:dict__string__clz_Torappu_MedalLinkData", 8),
        ("MedalGroupTypeData", "vec:dict__int__clz_Torappu_MedalGroupTypeData", 10),
        ("ConstData", "clz_Torappu_MedalConstData", 12),
    ]),
    ("clz_Torappu_MedalTypeData", &[
        ("TypeId", "string", 4),
        ("SortId", "enum", 6),
        ("MedalName", "string", 8),
        ("SubTypeDatas", "vec:clz_Torappu_MedalSubTypeData", 10),
        ("GroupData", "vec:clz_Torappu_MedalGroupData", 12),
    ]),
    ("clz_Torappu_MedalGroupData", &[
        ("GroupId", "string", 4),
        ("GroupName", "string", 6),
        ("GroupDesc", "string", 8),
        ("GroupType", "enum", 10),
        ("MedalId", "vec:string", 12),
        ("SortId", "enum", 14),
        ("GroupBackColor", "string", 16),
        ("GroupGetTime", "long", 18),
        ("SharedExpireTimes", "vec:clz_Torappu_MedalExpireTime", 20),
        ("LinkedActIds", "vec:string", 22),
    ]),
    ("clz_Torappu_MedalPerData", &[
        ("MedalId", "string", 4),
        ("MedalName", "string", 6),
        ("MedalType", "string", 8),
        ("MedalSubType", "string", 10),
        ("LinkId", "string", 12),
        ("SlotId", "enum", 14),
        ("PreMedalIdList", "vec:string", 16),
        ("Rarity", "enum", 18),
        ("Template", "string", 20),
        ("UnlockParam", "vec:string", 22),
        ("GetMethod", "string", 24),
        ("Description", "string", 26),
        ("AdvancedMedal", "string", 28),
        ("OriginMedal", "string", 30),
        ("DisplayTime", "long", 32),
        ("ExpireTimes", "vec:clz_Torappu_MedalExpireTime", 34),
        ("MedalRewardGroup", "vec:clz_Torappu_MedalRewardGroupData", 36),
        ("IsHidden", "bool", 38),
    ]),
    ("clz_Torappu_MedalSubTypeData", &[
        ("MedalSubType", "string", 4),
        ("SortId", "int", 6),
        ("MedalSubTypeName", "string", 8),
        ("MedalParentType", "string", 10),
        ("MedalIds", "vec:string", 12),
    ]),
    ("clz_Torappu_MedalLinkData", &[
        ("LinkId", "string", 4),
        ("MedalIds", "vec:string", 6),
    ]),
    ("clz_Torappu_MedalGroupTypeData", &[
        ("GroupType", "enum", 4),
        ("GroupTypeName", "string", 6),
        ("SortId", "int", 8),
    ]),
    ("clz_Torappu_MedalConstData", &[
        ("MedalRemakeCountDownTime", "int", 4),
    ]),
    ("dict__string__clz_Torappu_MedalLinkData", &[
        ("Key", "string", 4),
        ("Value", "clz_Torappu_MedalLinkData", 6),
    ]),
    ("dict__int__clz_Torappu_MedalGroupTypeData", &[
        ("Key", "int", 4),
        ("Value", "clz_Torappu_MedalGroupTypeData", 6),
    ]),
    ("dict__string__clz_Torappu_MedalTypeData", &[
        ("Key", "string", 4),
        ("Value", "clz_Torappu_MedalTypeData", 6),
    ]),
];

pub const GAME_DATA_CONSTS_CLASS: &str = "clz_Torappu_GameDataConsts";

/// 该字典的 Value 是内联枚举，不是 DPI1 记录偏移索引支持的子表。
pub fn is_inline_damage_type_dictionary(field: &str, value_type: &str) -> bool {
    field == "SubProfessionDamageTypePairs" && value_type == "dict__string__enum"
}

const GAME_DATA_CONSTS_OLD_TAIL: &[(&str, &str)] = &[
    ("DefaultMinMultipleBattleTimes", "enum"),
    ("DefaultMaxMultipleBattleTimes", "enum"),
    ("MultipleActionOpen", "bool"),
    ("SubProfessionDamageTypePairs", "vec:dict__string__enum"),
    ("ClassicProtectChar", "vec:string"),
    ("FeverGameData", "clz_Torappu_GameDataConsts_FeverGameData"),
    ("BirthdaySettingDesc", "string"),
    ("BirthdaySettingConfirmDesc", "string"),
    ("BirthdaySettingLeapConfirmDesc", "string"),
    ("LeapBirthdayRewardMonth", "enum"),
    ("LeapBirthdayRewardDay", "enum"),
    ("BirthdaySettingShowStageId", "string"),
    ("IsBirthdayFuncEnabled", "bool"),
    ("IsSoCharEnabled", "bool"),
    ("AvgReaderModeDefaultSetting", "clz_Torappu_GameDataConsts_AVGReaderModeDefaultSetting"),
    ("FriendAddUidLimit", "int"),
    ("FriendUrlFormat", "string"),
];

/// 已发行的国服 2.8.01 表在抽卡日志通道和连战字段之间插入一个字符串，
/// 但旧版内容包的 schema 可能未更新。运行期读取和生成索引必须用同一布局判定。
pub fn game_data_consts_slot_shift<'a>(
    bytes: &[u8],
    fields: impl Iterator<Item = (&'a str, &'a str, usize)> + Clone,
) -> Option<std::ops::RangeInclusive<usize>> {
    let insertion = 224;
    let tail = insertion..=insertion + (GAME_DATA_CONSTS_OLD_TAIL.len() - 1) * 2;
    // 既不二次移动新版 schema，也不覆盖有自己的变体或超出校验边界的字段。
    if !fields.clone().any(|field| field == ("GachaLogBusType", "string", insertion - 2))
        || fields.clone().filter(|field| (insertion..=*tail.end() + 2).contains(&field.2)).count()
            != GAME_DATA_CONSTS_OLD_TAIL.len()
        || !GAME_DATA_CONSTS_OLD_TAIL.iter().enumerate().all(|(i, &(name, ty))| {
            fields.clone().any(|field| field == (name, ty, insertion + 2 * i))
        })
    {
        return None;
    }

    let root = fbo::root_table(bytes)?;
    if fbo::vtable(bytes, root)?.len() != 264 {
        return None;
    }
    let string = |slot| fbo::string_bytes(bytes, fbo::field_pos(bytes, root, slot)?);
    if string(insertion - 2)? != b"ak_gacha_log" || string(insertion)? != b"communication_channel" {
        return None;
    }

    // 逐字段检查已核对尾段的编码。bool 的零值可按 FlatBuffers 规则省略；
    // 不通过则保留原布局/失败关闭，而非猜测一个可用的连战区间。
    for (i, &(_, ty)) in GAME_DATA_CONSTS_OLD_TAIL.iter().enumerate() {
        let pos = fbo::field_pos(bytes, root, insertion + 2 * (i + 1));
        if ty == "bool" {
            if pos.is_some_and(|pos| !matches!(bytes.get(pos), Some(0 | 1))) {
                return None;
            }
            continue;
        }
        let pos = pos?;
        match ty {
            "enum" | "int" => { fbo::read_int(bytes, pos, 4)?; }
            "string" => { std::str::from_utf8(fbo::string_bytes(bytes, pos)?).ok()?; }
            ty if ty.starts_with("vec:") => {
                let (count, start) = fbo::read_vec(bytes, pos)?;
                bytes.get(start..start.checked_add(count.checked_mul(4)?)?)?;
            }
            _ => { fbo::vtable(bytes, fbo::read_table(bytes, pos)?)?; }
        }
    }
    Some(tail)
}

impl Schema {
    pub(crate) fn resolve_game_data_consts_layout(&mut self, fbo: &[u8]) {
        let Some(class) = self.classes.get_mut(GAME_DATA_CONSTS_CLASS) else { return; };
        let Some(tail) = game_data_consts_slot_shift(fbo,
            class.fields.iter().map(|field| (field.name.as_str(), field.ty.as_str(), field.slot)),
        ) else { return; };
        for field in &mut class.fields {
            if tail.contains(&field.slot) {
                field.slot += 2;
            }
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("read schema {}", path.display()))?;
        Self::from_bytes(&bytes).with_context(|| format!("parse schema {}", path.display()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let json: serde_json::Value = dtnext_json::from_slice(bytes).context("schema json")?;
        let version = json.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
        if version != 1 {
            bail!("unsupported schema version {version}");
        }

        let mut classes = HashMap::new();
        if let Some(obj) = json.get("classes").and_then(|v| v.as_object()) {
            for (name, fields) in obj {
                let mut list = Vec::new();
                if let Some(arr) = fields.as_array() {
                    for f in arr {
                        let fname = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let fty = f.get("ty").and_then(|v| v.as_str()).unwrap_or("");
                        let slot = f.get("slot").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        if fname.is_empty() || fty.is_empty() {
                            continue;
                        }
                        let (kind, class) = parse_kind(fty);
                        list.push(SchemaField {
                            name: fname.to_string(),
                            ty: fty.to_string(),
                            slot,
                            kind,
                            class,
                        });
                    }
                }
                classes.insert(name.clone(), ClassDef::new(name, list));
            }
        }

        let mut enums = HashMap::new();
        if let Some(obj) = json.get("enums").and_then(|v| v.as_object()) {
            for (name, members) in obj {
                let mut by_value = HashMap::new();
                if let Some(members) = members.as_object() {
                    for (member, value) in members {
                        if let Some(v) = value.as_i64() {
                            by_value.insert(v, member.clone());
                        }
                    }
                }
                enums.insert(name.clone(), EnumDef { by_value });
            }
        }

        Ok(Schema { classes, enums })
    }

    /// 2.8.01 medal_table has three additional root fields; early V080 packages
    /// may still carry the V079 nested layout. Their MedalList key index is unchanged.
    pub(crate) fn resolve_medal_layout(&mut self, fbo: &[u8]) {
        const ROOT: &str = "clz_Torappu_MedalData";
        if !self.class(ROOT).is_some_and(|root| root.field("MedalTypeData").is_some()
            && root.field("MedalLinkData").is_none()) {
            return;
        }
        let Some(head) = fbo.get(..4) else {
            return;
        };
        let pos = u32::from_le_bytes(head.try_into().expect("four byte slice")) as usize;
        let mut updated = Self::default();
        for &(name, entries) in MEDAL_LAYOUT_OVERLAY {
            let fields = entries
                .iter()
                .map(|&(name, ty, slot)| {
                    let (kind, class) = parse_kind(ty);
                    SchemaField {
                        name: name.into(),
                        ty: ty.into(),
                        slot,
                        kind,
                        class,
                    }
                })
                .collect();
            updated.classes.insert(name.into(), ClassDef::new(name, fields));
        }
        let class = updated.class(ROOT).expect("compiled medal schema root");
        if crate::Record::new(fbo, pos, class, &updated).is_some_and(|root| {
            root.has("MedalLinkData") && root.has("MedalGroupTypeData") && root.has("ConstData")
                && root.list("MedalTypeData").is_some()
        }) {
            self.classes.extend(updated.classes);
        }
    }

    pub fn class(&self, name: &str) -> Option<&ClassDef> {
        self.classes.get(name)
    }

    pub fn class_count(&self) -> usize {
        self.classes.len()
    }

    pub fn enum_count(&self) -> usize {
        self.enums.len()
    }

    /// 按枚举类名 + 整数值取成员名（如 Torappu_ItemType 的 23 → AP_SUPPLY）。
    pub fn enum_name(&self, enum_name: &str, value: i64) -> Option<&str> {
        self.enums.get(enum_name)?.name(value)
    }
}

/// 把 schema 里的类型串转成读取形态。
///
/// 官方抽取器把 int / enum / uint 统一写成 "enum"，把 long 写成 "long"；
/// 其余保持 FlatBuffers 原生写法。
pub fn parse_kind(ty: &str) -> (Kind, Option<String>) {
    if let Some(rest) = ty.strip_prefix("vec:") {
        let (elem, class) = parse_kind(rest);
        return match elem {
            Kind::Str => (Kind::VecStr, None),
            Kind::Bool => (Kind::VecBool, None),
            Kind::F32 => (Kind::VecF32, None),
            Kind::F64 => (Kind::VecF64, None),
            Kind::Int(w) => (Kind::VecInt(w), None),
            Kind::Table => (Kind::VecTable, class),
            _ => (Kind::Unknown, None),
        };
    }
    match ty {
        "string" => (Kind::Str, None),
        "bool" => (Kind::Bool, None),
        "float" => (Kind::F32, None),
        "double" => (Kind::F64, None),
        "byte" | "int8" | "ubyte" | "uint8" => (Kind::Int(1), None),
        "short" | "int16" | "ushort" | "uint16" => (Kind::Int(2), None),
        "int" | "enum" | "uint" | "int32" | "uint32" => (Kind::Int(4), None),
        "long" | "ulong" | "int64" | "uint64" => (Kind::Int(8), None),
        other => {
            if other.starts_with("clz_") || other.contains("__") {
                (Kind::Table, Some(other.to_string()))
            } else {
                (Kind::Unknown, None)
            }
        }
    }
}

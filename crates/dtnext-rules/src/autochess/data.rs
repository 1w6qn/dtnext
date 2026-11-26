use dtnext_data::schema::SchemaField;
use dtnext_data::{Kind, Package, Record};
use serde_json::{Map, Value};

pub const ACTIVITY_ID: &str = "act3autochess";
pub const VERSION_ID: &str = "V3_1";

#[derive(Debug)]
pub struct AutoChessData {
    pub content_hash: String,
    pub shared: Value,
    pub versions: Value,
    pub seasons: Value,
    pub hidden_boss_gate: super::hidden_boss::HiddenBossGate,
}

impl AutoChessData {
    /// Dictionary keys and field names follow the official JSON layout. Enum values
    /// remain integers because the package schema does not retain their enum types.
    pub fn load(package: &Package) -> Option<Self> {
        let root = package.root_record("activity_table", "clz_Torappu_ActivityTable")?;
        let shared = record_value(package, root.table("AutoChessData")?, 0)?;
        let versions = shared.get("versionInfoDict")?.clone();
        let activity = root.table("Activity")?;
        let field = package
            .class(activity.class_name())?
            .field("DefaultAutoChessData")?;
        let seasons = field_value(package, activity, field, 0)?;
        let data = Self {
            content_hash: package.content_hash.clone(),
            shared,
            versions,
            seasons,
            hidden_boss_gate: super::hidden_boss::HiddenBossGate::default(),
        };
        let version = data.version(VERSION_ID)?;
        if version.get("activityId")?.as_str()? != ACTIVITY_ID {
            return None;
        }
        let season = data.season(ACTIVITY_ID, VERSION_ID)?;
        for name in [
            "modeDataDict",
            "chessNormalIdLookupDict",
            "diyChessDict",
            "charChessDataDict",
            "charShopChessDatas",
            "trapChessDataDict",
            "trapShopChessDatas",
            "bandDataListDict",
            "bondInfoDict",
            "garrisonDataDict",
            "effectInfoDataDict",
            "effectBuffInfoDataDict",
            "shopLevelDataDict",
            "periodicalRewards",
            "constData",
            "seasonShop",
        ] {
            season.get(name)?.as_object()?;
        }
        Some(data)
    }

    pub fn version(&self, version_id: &str) -> Option<&Value> {
        self.versions.get(version_id)
    }

    pub fn season(&self, activity_id: &str, version_id: &str) -> Option<&Value> {
        self.seasons.get(activity_id)?.get(version_id)
    }

    pub fn latest_version(&self) -> Option<&str> {
        self.versions
            .as_object()?
            .iter()
            .filter(|(id, version)| {
                version
                    .get("activityId")
                    .and_then(Value::as_str)
                    .and_then(|activity| self.season(activity, id))
                    .is_some()
            })
            .max_by_key(|(id, version)| {
                (
                    version.get("startTime").and_then(Value::as_i64).unwrap_or(0),
                    version.get("sortId").and_then(Value::as_i64).unwrap_or(0),
                    id.as_str(),
                )
            })
            .map(|(id, _)| id.as_str())
    }

    pub fn current_season(&self) -> Option<&Value> {
        let version_id = self.latest_version()?;
        let activity_id = self.version(version_id)?.get("activityId")?.as_str()?;
        self.season(activity_id, version_id)
    }
}

fn record_value(package: &Package, record: Record<'_>, depth: usize) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    let class = package.class(record.class_name())?;
    let mut value = Map::new();
    for field in &class.fields {
        value.insert(
            camel_case(&field.name),
            field_value(package, record, field, depth + 1)?,
        );
    }
    Some(Value::Object(value))
}

fn field_value(
    package: &Package,
    record: Record<'_>,
    field: &SchemaField,
    depth: usize,
) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    let name = field.name.as_str();
    match field.kind {
        Kind::Str => Some(record.str(name).map(Value::from).unwrap_or(Value::Null)),
        Kind::Bool => Some(Value::from(record.bool(name).unwrap_or(false))),
        Kind::Int(_) => Some(Value::from(record.i64(name).unwrap_or(0))),
        Kind::F32 => Some(Value::from(record.f32(name).unwrap_or(0.0))),
        Kind::Table => match record.table(name) {
            Some(child) => record_value(package, child, depth + 1),
            None if !record.has(name) => Some(Value::Null),
            None => None,
        },
        Kind::VecTable => {
            let is_dict = field.class.as_deref()?.starts_with("dict__");
            let Some(list) = record.list(name) else {
                return (!record.has(name)).then(|| {
                    if is_dict {
                        Value::Object(Map::new())
                    } else {
                        Value::Null
                    }
                });
            };
            if is_dict {
                let mut values = Map::new();
                for index in 0..list.len() {
                    let pair = list.table(index)?;
                    let class = package.class(pair.class_name())?;
                    let key = match class.field("Key")?.kind {
                        Kind::Str => pair.str("Key")?.to_owned(),
                        Kind::Int(_) => pair.i64("Key").unwrap_or(0).to_string(),
                        _ => return None,
                    };
                    let value = field_value(package, pair, class.field("Value")?, depth + 1)?;
                    if values.insert(key, value).is_some() {
                        return None;
                    }
                }
                Some(Value::Object(values))
            } else {
                let values = (0..list.len())
                    .map(|index| record_value(package, list.table(index)?, depth + 1))
                    .collect::<Option<Vec<_>>>()?;
                Some(Value::Array(values))
            }
        }
        Kind::VecStr | Kind::VecBool | Kind::VecInt(_) | Kind::VecF32 => {
            let Some(list) = record.list(name) else {
                return (!record.has(name)).then_some(Value::Null);
            };
            let values = (0..list.len())
                .map(|index| match field.kind {
                    Kind::VecStr => list.str(index).map(Value::from),
                    Kind::VecBool => list.bool(index).map(Value::from),
                    Kind::VecInt(_) => list.i64(index).map(Value::from),
                    Kind::VecF32 => list.f32(index).map(Value::from),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Array(values))
        }
        Kind::Unknown if field.ty.starts_with("vec:list_") => {
            if !record.has(name) {
                return Some(Value::Null);
            }
            Some(Value::from(record.int_lists(name)?))
        }
        Kind::F64 | Kind::Unknown => None,
    }
}

fn camel_case(name: &str) -> String {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    first.to_lowercase().chain(characters).collect()
}

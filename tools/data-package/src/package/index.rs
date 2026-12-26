mod containers {
    use dtnext_data::fbo::{field_pos, read_int, read_table, read_vec, root_table, string_bytes};
    use dtnext_data::index::{encode_index, KeyKind, Pair};
    use dtnext_data::schema::{is_key_value, parse_kind, FieldSpec as Field};
    use dtnext_data::tables::root_class;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use anyhow::{ensure, Context, Result};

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
        crate::update::write_atomic(out_path, &serde_json::to_vec(&doc)?)
            .with_context(|| format!("write schema json {}", out_path.display()))?;
        Ok((doc.classes.len(), doc.enums.len()))
    }

    // 普通数组没有字典的 Key 槽。每个容器固定一个字段，避免逐行落到其他标识或展示文本。
    fn record_key(field: &str) -> Result<Option<&'static str>> {
        let key = match field {
            "MissionData" | "MissionGroup" | "ActThemes" | "Musics" | "CharmList"
            | "LegacyItemList" | "Schedule" => "Id",
            "HiddenStageData" => "StageId",
            "BgmBanks" | "SoundFXBanks" | "SoundFXCtrlBanks" | "SnapshotBanks" => "Name",
            "Duckings" => "Bank",
            "FadeStyles" => "StyleName",
            "WorkshopRarities" => "Order",
            "CampaignRotateStageOpenTimes"
            | "CampaignTrainingStageOpenTimes"
            | "CampaignTrainingAllOpenTimes"
            | "NewbieCheckInPackageList" => "GroupId",
            "RewardInfoList" | "RewardInfoListHardMode" => "StageSort",
            "Clues" => "ClueId",
            "ClueTypes" => "ClueType",
            "ReceiveTimeBonus" => "ReceiveTimes",
            "FootballAheadGoalCntFactor" => "AheadCnt",
            "FootballTeamWeights" => "TeamName",
            "FootballStadiumWeights" => "StadiumType",
            "SeasonInfo" => "SeasonId",
            "ResolutionSettingList" => "SortId",
            "LevelInfoList" => "ClassLevel",
            "FavorFrames" => "Level",
            "GachaPoolClient" | "NewbeeGachaPoolClient" | "LimitedShopSchedule" => "GachaPoolId",
            "SpecialRecruitPool" => "RecruitId",
            "GachaTags" => "TagId",
            "Carousel" | "FreeGacha" => "PoolId",
            "LimitTenGachaItem" | "LinkageGachaItem" | "NormalGachaItem" => "ItemId",
            "CharAssistRefreshTime" => "Hour",
            "HandbookStageTime" => "Timestamp",
            "PicList" => "PicId",
            "MedalList" => "MedalId",
            "TipsMetaList" => "TipsId",
            "FlashAlertAfterStageItemList" => "FlashAlertId",
            "MapPreviewDisplayMetaItemList" => "MapPreviewPicId",
            "BattleFinishDisplayMetaItemList" => "BattleFinishDisplayKey",
            "BattleLoadingDisplayMetaItemList" => "BattleLoadingPicId",
            "BattleAutoBattleMetaItemList" => "BattleAutoBattleDisplayKey",
            "DailyMissionPeriodInfo" => "StartTime",
            "MainlineMissionEndImageDataList" => "ImageId",
            "RecommendList" => "TagId",
            "ChooseShopRelations" => "GoodId",
            "SpecialSkinInfoList" => "SkinId",
            "ModeData" => "Type",
            "Tips" => "Tip",
            "WorldViewTips" => "BackgroundPicId",
            "EquipTypeInfos" => "UniEquipTypeName",
            "EquipTrackDict" => "TimeStamp",
            // 商店轮播仅有 Items，叠加日程没有单一主键，保留从零开始的原始序号。
            "Carousels" | "OverlaySchedule" => return Ok(None),
            _ => anyhow::bail!("no record key declared for {field}"),
        };
        Ok(Some(key))
    }

    pub struct Container {
        pub field: String,
        pub key_kind: KeyKind,
        pub value_type: String,
        pub entries: Vec<(Vec<u8>, u32)>,
    }

    enum Key {
        String(usize),
        Int(usize),
        Timestamp(usize),
        Position,
    }

    impl Key {
        fn kind(&self) -> KeyKind {
            match self {
                // DPI1 数值键只有 32 位。long 时间戳用完整的十进制文本。
                Self::String(_) | Self::Timestamp(_) => KeyKind::Utf8,
                Self::Int(_) | Self::Position => KeyKind::U32,
            }
        }

        fn read(&self, buf: &[u8], pos: usize, ordinal: usize) -> Option<Vec<u8>> {
            let number = |slot, width| match field_pos(buf, pos, slot) {
                Some(offset) => read_int(buf, offset, width),
                None => Some(0),
            };
            Some(match *self {
                Self::String(slot) => {
                    let bytes = string_bytes(buf, field_pos(buf, pos, slot)?)?;
                    std::str::from_utf8(bytes).ok()?.as_bytes().to_vec()
                }
                Self::Int(slot) => number(slot, 4)?.to_string().into_bytes(),
                Self::Timestamp(slot) => number(slot, 8)?.to_string().into_bytes(),
                Self::Position => ordinal.to_string().into_bytes(),
            })
        }
    }

    struct IndexSource {
        key: Key,
        indirect_value_slot: Option<usize>,
    }

    impl IndexSource {
        fn for_class(field: &str, ty: &str, fields: &[Field]) -> Result<Self> {
            if is_key_value(ty) {
                let pair = Pair::from_fields(ty, fields)?.context("unsupported dictionary key")?;
                let key = match pair.key_kind {
                    KeyKind::Utf8 => Key::String(pair.key_slot),
                    KeyKind::U32 => Key::Int(pair.key_slot),
                };
                // 内联零值可省略整个 Value 槽，索引统一指向键值对表。
                let indirect_value_slot =
                    (!parse_kind(&pair.value.ty).0.is_inline()).then_some(pair.value.slot);
                return Ok(Self {
                    key,
                    indirect_value_slot,
                });
            }
            let key = if let Some(name) = record_key(field)? {
                let f = fields
                    .iter()
                    .find(|f| f.name == name)
                    .with_context(|| format!("missing index field {ty}.{name}"))?;
                match f.ty.as_str() {
                    "string" => Key::String(f.slot),
                    "int" | "enum" => Key::Int(f.slot),
                    "long" => Key::Timestamp(f.slot),
                    other => anyhow::bail!("unsupported index field {ty}.{name}: {other}"),
                }
            } else {
                Key::Position
            };
            Ok(Self {
                key,
                indirect_value_slot: None,
            })
        }

        fn entry(&self, buf: &[u8], base: usize, i: usize) -> Option<(Vec<u8>, u32)> {
            let pos = read_table(buf, base + 4 * i)?;
            let key = self.key.read(buf, pos, i)?;
            let offset = match self.indirect_value_slot {
                Some(slot) => read_table(buf, field_pos(buf, pos, slot)?)?,
                None => pos,
            };
            Some((key, u32::try_from(offset).ok()?))
        }
    }

    pub fn build_containers(
        fbo: &[u8],
        root: &str,
        classes: &dtnext_data::schema::ClassSpecs,
    ) -> Result<Vec<Container>> {
        let root_pos = root_table(fbo).context("invalid FBO root table")?;
        let root_fields = classes
            .get(root)
            .with_context(|| format!("schema root {root} not found"))?;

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

            if len == 0 {
                continue;
            }
            let fields = classes
                .get(ty)
                .with_context(|| format!("{} references missing schema class {ty}", field.name))?;
            let source = IndexSource::for_class(&field.name, ty, fields)?;
            let mut entries = Vec::with_capacity(len);
            for i in 0..len {
                entries.push(
                    source
                        .entry(fbo, base, i)
                        .with_context(|| format!("invalid key or value at {}[{i}]", field.name))?,
                );
            }
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            if !ty.starts_with("kvp__") {
                if let Some(pair) = entries.windows(2).find(|w| w[0].0 == w[1].0) {
                    anyhow::bail!(
                        "duplicate key in {}: {:?}",
                        field.name,
                        std::str::from_utf8(&pair[0].0)?
                    );
                }
            }
            out.push(Container {
                field: field.name.clone(),
                key_kind: source.key.kind(),
                value_type: ty.to_string(),
                entries,
            });
        }
        Ok(out)
    }

    pub fn write_index(container: &Container, fbo_len: usize, out_path: &Path) -> Result<()> {
        let bytes = encode_index(&container.entries, container.key_kind, fbo_len as u64)?;
        crate::update::write_atomic(out_path, &bytes)
    }
}

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{ensure, Context, Result};
use dtnext_data::manifest::{PackageIndex, PackageManifest, PackageTable};
use dtnext_data::schema::{resolve_table_layout, ClassSpecs};

use crate::{tables::TableSchema, update};

enum Schemas<'a> {
    PerTable(&'a mut BTreeMap<String, TableSchema>),
    Release(&'a mut ClassSpecs),
}

fn index_table(
    package: &Path,
    table: &mut PackageTable,
    root: &str,
    classes: &mut ClassSpecs,
) -> Result<()> {
    let name = &table.name;
    let fbo = fs::read(package.join(&table.file)).with_context(|| format!("read {name} fbo"))?;
    resolve_table_layout(name, &fbo, classes);
    let containers = containers::build_containers(&fbo, root, classes)?;
    let fbo_len = fbo.len();
    drop(fbo);
    let mut indexes = Vec::with_capacity(containers.len());
    for container in containers {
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
    table.indexes = (!indexes.is_empty()).then_some(indexes);
    Ok(())
}

fn write_indexes(
    package: &Path,
    manifest: &mut PackageManifest,
    mut schemas: Schemas<'_>,
) -> Result<()> {
    fs::create_dir_all(package.join("index"))?;
    for table in manifest.tables.iter_mut().filter(|t| t.encoding() == "fbo") {
        let name = &table.name;
        let (root, classes) = match &mut schemas {
            Schemas::PerTable(all) => {
                let schema = all
                    .get_mut(name)
                    .with_context(|| format!("missing schema for {name}"))?;
                (schema.root.as_str(), &mut schema.tables)
            }
            Schemas::Release(classes) => {
                let root = dtnext_data::tables::root_class(name)
                    .with_context(|| format!("unknown FBO root for {name}"))?;
                (root, &mut **classes)
            }
        };
        index_table(package, table, root, classes)
            .with_context(|| format!("rebuild indexes for {}", table.name))?;
    }

    let (containers_total, entries_total) = manifest
        .tables
        .iter()
        .flat_map(|table| table.indexes.iter().flatten())
        .fold((0, 0), |(containers, entries), index| {
            (containers + 1, entries + index.count.unwrap_or(0))
        });
    ensure!(containers_total > 0, "no package indexes generated");
    manifest.index_container_count = Some(containers_total);
    manifest.index_entry_count = Some(entries_total);
    dtnext_log::diagnostic!("indexed: containers={containers_total} entries={entries_total}");
    Ok(())
}

pub(crate) fn rebuild_indexes(
    package: &Path,
    manifest: &mut PackageManifest,
    classes: &mut ClassSpecs,
) -> Result<()> {
    write_indexes(package, manifest, Schemas::Release(classes))
}

pub(crate) fn index_package(package: &Path, schemas_dir: &Path) -> Result<()> {
    let mut manifest = PackageManifest::load(package)?;
    let mut schemas = containers::load_schemas(schemas_dir)?;
    write_indexes(package, &mut manifest, Schemas::PerTable(&mut schemas))?;

    let schema_file = "schema.json";
    let (classes, enums) = containers::write_schema_json(&schemas, &package.join(schema_file))?;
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
    Ok(())
}

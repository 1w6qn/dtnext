use super::*;

impl Metadata {
    pub fn open(path: impl AsRef<Path>) -> Result<Metadata> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Metadata> {
        let header = Header::parse(&data)?;

        let images = parse_records(
            "images",
            header.bytes(&data, "images").unwrap_or(&[]),
            IMAGE_SIZE,
            |b| Image {
                name_index: u32_at(b, 0),
                assembly_index: i32_at(b, 4),
                type_start: i32_at(b, 8),
                type_count: u32_at(b, 12),
                exported_type_start: i32_at(b, 16),
                exported_type_count: u32_at(b, 20),
                entry_point_index: i32_at(b, 24),
                token: u32_at(b, 28),
                custom_attribute_start: i32_at(b, 32),
                custom_attribute_count: u32_at(b, 36),
            },
        )?;

        let assemblies = parse_records(
            "assemblies",
            header.bytes(&data, "assemblies").unwrap_or(&[]),
            ASSEMBLY_SIZE,
            |b| Assembly {
                image_index: i32_at(b, 0),
                token: u32_at(b, 4),
                referenced_assembly_start: i32_at(b, 8),
                referenced_assembly_count: i32_at(b, 12),
                name: AssemblyName {
                    name_index: u32_at(b, 16),
                    culture_index: u32_at(b, 20),
                    public_key_index: u32_at(b, 24),
                    hash_alg: u32_at(b, 28),
                    hash_len: i32_at(b, 32),
                    flags: u32_at(b, 36),
                    major: i32_at(b, 40),
                    minor: i32_at(b, 44),
                    build: i32_at(b, 48),
                    revision: i32_at(b, 52),
                    public_key_token: b[56..64].try_into().expect("8 bytes"),
                },
            },
        )?;

        // 标准 v29/v31 定义宽 88 字节。PC v29 样本在计数前额外存放一个字。
        // 以镜像声明的类型总数消歧，不对能被两个宽度整除的表猜测布局。
        let type_table = header.bytes(&data, "typeDefinitions").unwrap_or_default();
        let declared = images
            .iter()
            .try_fold(0usize, |n, img| n.checked_add(img.type_count as usize))
            .unwrap_or(usize::MAX);
        let type_size = if declared.checked_mul(88) == Some(type_table.len()) {
            88
        } else if header.version == 29
            && declared.checked_mul(TYPE_DEF_SIZE) == Some(type_table.len())
        {
            TYPE_DEF_SIZE
        } else {
            return Err(Error::TypeTableSize {
                version: header.version,
                bytes: type_table.len(),
                types: declared,
            });
        };
        let extra = type_size - 88;
        let types = parse_records("typeDefinitions", type_table, type_size, |b| TypeDef {
            name_index: u32_at(b, 0),
            namespace_index: u32_at(b, 4),
            byval_type_index: i32_at(b, 8),
            declaring_type_index: i32_at(b, 12),
            parent_type_index: i32_at(b, 16),
            element_type_index: i32_at(b, 20),
            generic_container_index: i32_at(b, 24),
            flags: u32_at(b, 28),
            field_start: i32_at(b, 32),
            method_start: i32_at(b, 36),
            event_start: i32_at(b, 40),
            property_start: i32_at(b, 44),
            nested_types_start: i32_at(b, 48),
            interfaces_start: i32_at(b, 52),
            vtable_start: i32_at(b, 56),
            interface_offsets_start: i32_at(b, 60),
            reserved: if extra == 0 { 0 } else { u32_at(b, 64) },
            method_count: u16_at(b, 64 + extra),
            property_count: u16_at(b, 66 + extra),
            field_count: u16_at(b, 68 + extra),
            event_count: u16_at(b, 70 + extra),
            nested_type_count: u16_at(b, 72 + extra),
            vtable_count: u16_at(b, 74 + extra),
            interfaces_count: u16_at(b, 76 + extra),
            interface_offsets_count: u16_at(b, 78 + extra),
            bitfield: u32_at(b, 80 + extra),
            token: u32_at(b, 84 + extra),
        })?;

        let token_size = if header.version == 31 { 4 } else { 0 };
        let methods = parse_records(
            "methods",
            header.bytes(&data, "methods").unwrap_or(&[]),
            METHOD_DEF_SIZE + token_size,
            |b| MethodDef {
                name_index: u32_at(b, 0),
                declaring_type: i32_at(b, 4),
                return_type: i32_at(b, 8),
                return_parameter_token: (token_size != 0).then(|| u32_at(b, 12)),
                parameter_start: i32_at(b, 12 + token_size),
                generic_container: i32_at(b, 16 + token_size),
                token: u32_at(b, 20 + token_size),
                flags: u16_at(b, 24 + token_size),
                iflags: u16_at(b, 26 + token_size),
                slot: u16_at(b, 28 + token_size),
                parameter_count: u16_at(b, 30 + token_size),
            },
        )?;

        let fields = parse_records(
            "fields",
            header.bytes(&data, "fields").unwrap_or(&[]),
            FIELD_DEF_SIZE,
            |b| FieldDef {
                name_index: u32_at(b, 0),
                type_index: i32_at(b, 4),
                token: u32_at(b, 8),
            },
        )?;

        let parameters = parse_records(
            "parameters",
            header.bytes(&data, "parameters").unwrap_or(&[]),
            PARAMETER_DEF_SIZE,
            |b| ParameterDef {
                name_index: u32_at(b, 0),
                token: u32_at(b, 4),
                type_index: i32_at(b, 8),
            },
        )?;

        let properties = parse_records(
            "properties",
            header.bytes(&data, "properties").unwrap_or(&[]),
            PROPERTY_DEF_SIZE,
            |b| PropertyDef {
                name_index: u32_at(b, 0),
                get: i32_at(b, 4),
                set: i32_at(b, 8),
                attrs: u32_at(b, 12),
                token: u32_at(b, 16),
            },
        )?;

        let events = parse_records(
            "events",
            header.bytes(&data, "events").unwrap_or(&[]),
            EVENT_DEF_SIZE,
            |b| EventDef {
                name_index: u32_at(b, 0),
                type_index: i32_at(b, 4),
                add: i32_at(b, 8),
                remove: i32_at(b, 12),
                raise: i32_at(b, 16),
                token: u32_at(b, 20),
            },
        )?;

        let generic_containers = parse_records(
            "genericContainers",
            header.bytes(&data, "genericContainers").unwrap_or(&[]),
            GENERIC_CONTAINER_SIZE,
            |b| GenericContainer {
                owner_index: i32_at(b, 0),
                type_argc: i32_at(b, 4),
                is_method: i32_at(b, 8),
                generic_parameter_start: i32_at(b, 12),
            },
        )?;

        let generic_parameters = parse_records(
            "genericParameters",
            header.bytes(&data, "genericParameters").unwrap_or(&[]),
            GENERIC_PARAMETER_SIZE,
            |b| GenericParameter {
                owner_index: i32_at(b, 0),
                name_index: u32_at(b, 4),
                constraints_start: i16_at(b, 8),
                constraints_count: i16_at(b, 10),
                num: u16_at(b, 12),
                flags: u16_at(b, 14),
            },
        )?;

        let string_literals = parse_records(
            "stringLiteral",
            header.bytes(&data, "stringLiteral").unwrap_or(&[]),
            STRING_LITERAL_SIZE,
            |b| StringLiteral {
                length: u32_at(b, 0),
                data_index: i32_at(b, 4),
            },
        )?;
        let literal_section = header.section("stringLiteralData");
        let literal_data_range = literal_section
            .map(|s| (s.offset, s.end()))
            .unwrap_or((0, 0));

        for (i, t) in types.iter().enumerate() {
            if t.method_count > 0 {
                let start = t.method_start;
                if start < 0 || start as usize + t.method_count as usize > methods.len() {
                    return Err(Error::BadMethodRange {
                        index: i,
                        start,
                        count: t.method_count as usize,
                        methods: methods.len(),
                    });
                }
            }
            if t.field_count > 0 {
                let start = t.field_start;
                if start < 0 || start as usize + t.field_count as usize > fields.len() {
                    return Err(Error::BadFieldRange {
                        index: i,
                        start,
                        count: t.field_count as usize,
                        fields: fields.len(),
                    });
                }
            }
        }

        Ok(Metadata {
            data,
            header,
            images,
            assemblies,
            types,
            methods,
            fields,
            parameters,
            properties,
            events,
            generic_containers,
            generic_parameters,
            string_literals,
            literal_data_range,
            by_full_name: OnceLock::new(),
            persistent: None,
        })
    }
}

fn parse_records<T>(
    name: &'static str,
    bytes: &[u8],
    elem_size: usize,
    mut parse: impl FnMut(&[u8]) -> T,
) -> Result<Vec<T>> {
    if bytes.len() % elem_size != 0 {
        return Err(Error::MisalignedSection {
            name,
            size: bytes.len(),
            elem: elem_size,
        });
    }
    Ok(bytes.chunks_exact(elem_size).map(&mut parse).collect())
}

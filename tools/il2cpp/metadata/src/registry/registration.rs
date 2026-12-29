use super::*;

pub fn find_metadata_registration(
    pe: &PeFile,
    metadata: &Metadata,
) -> Result<MetadataRegistration> {
    let type_count = metadata.types().len() as u32;
    let min_types = metadata.max_type_index_plus_one() as u32;
    let data = pe.data();

    let mut scanned = 0usize;
    let mut reason = String::new();
    // 两个计数都在 8 字节对齐的结构内，偏移分别为 80 和 96。
    for (word_index, chunk) in data.chunks_exact(8).enumerate() {
        if chunk[..4] != type_count.to_le_bytes() {
            continue;
        }
        let offset = word_index * 8;
        scanned += 1;
        // 这个 u32 可能是 fieldOffsetsCount（结构 +80），也可能是
        // typeDefinitionsSizesCount（结构 +96）或其它无关数字。
        for count_offset in [80usize, 96] {
            let Some(start) = offset.checked_sub(count_offset) else {
                continue;
            };
            if start + METADATA_REGISTRATION_SIZE > data.len() {
                continue;
            }
            let Some(rva) = pe.file_offset_to_rva(start) else {
                continue;
            };
            match inspect_candidate(pe, rva, min_types, type_count) {
                Ok(reg) => return Ok(reg),
                Err(err) => {
                    if reason.is_empty() {
                        reason = err.to_string();
                    }
                }
            }
        }
    }
    Err(Error::MetadataRegistrationNotFound {
        scanned: scanned.max(1),
        expected: type_count,
    })
    .map_err(|err| {
        if reason.is_empty() {
            err
        } else {
            Error::InvalidMetadataRegistration {
                offset: 0,
                reason: format!("{reason}（扫描 {scanned} 个计数候选）"),
            }
        }
    })
}

fn inspect_candidate(
    pe: &PeFile,
    rva: u32,
    min_types: u32,
    field_offsets_count: u32,
) -> Result<MetadataRegistration> {
    let read_u32 = |off: u32| -> Result<u32> { pe.read_u32_at_rva(rva + off) };
    let read_ptr = |off: u32| -> Result<u64> { pe.read_pointer_at_rva(rva + off) };
    let ptr_rva = |value: u64| -> Result<u32> {
        pe.pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: rva as usize,
                reason: format!("指针 {value:#x} 不在镜像内"),
            })
    };

    let generic_classes_count = read_u32(0)?;
    let generic_insts_count = read_u32(16)?;
    let generic_method_table_count = read_u32(32)?;
    let types_count = read_u32(48)?;
    let method_specs_count = read_u32(64)?;
    let fld_count = read_u32(80)?;
    let sizes_count = read_u32(96)?;
    let metadata_usages_count = read_ptr(112)?;

    if fld_count != field_offsets_count || sizes_count != field_offsets_count {
        return Err(Error::InvalidMetadataRegistration {
            offset: rva as usize,
            reason: format!(
                "计数不匹配：fieldOffsets={fld_count} sizes={sizes_count} 期望 {field_offsets_count}"
            ),
        });
    }
    if types_count < min_types || types_count as usize > field_offsets_count as usize * 8 {
        return Err(Error::InvalidMetadataRegistration {
            offset: rva as usize,
            reason: format!("typesCount={types_count} 不在 [{min_types}, {field_offsets_count}*8]"),
        });
    }

    // 指针字段：计数为 0 时允许为 NULL，否则必须落在镜像内。
    let opt_ptr = |off: u32, count: u64| -> Result<Option<u32>> {
        let value = read_ptr(off)?;
        if value == 0 {
            if count == 0 {
                Ok(None)
            } else {
                Err(Error::InvalidMetadataRegistration {
                    offset: rva as usize,
                    reason: format!("+{off} 计数为 {count} 但指针为 NULL"),
                })
            }
        } else {
            ptr_rva(value).map(Some)
        }
    };

    let generic_classes_rva = opt_ptr(8, generic_classes_count as u64)?;
    let generic_insts_rva = opt_ptr(24, generic_insts_count as u64)?;
    let generic_method_table_rva = opt_ptr(40, generic_method_table_count as u64)?;
    let types_rva = ptr_rva(read_ptr(56)?)?;
    let method_specs_rva = opt_ptr(72, method_specs_count as u64)?;
    let field_offsets_rva = ptr_rva(read_ptr(88)?)?;
    let type_definition_sizes_rva = ptr_rva(read_ptr(104)?)?;
    let metadata_usages_rva = opt_ptr(120, metadata_usages_count)?;

    // types 数组：判定「指针数组」还是「内联结构」，并抽样验证 Il2CppType。
    let types_are_pointers = probe_types_are_pointers(pe, types_rva, types_count)?;
    validate_types_sample(pe, types_rva, types_count, types_are_pointers)?;

    // fieldOffsets：抽样验证偏移数组。
    validate_field_offsets_sample(pe, field_offsets_rva, field_offsets_count)?;

    // typeDefinitionsSizes：抽样验证 16 字节结构。
    validate_sizes_sample(pe, type_definition_sizes_rva, sizes_count)?;

    Ok(MetadataRegistration {
        file_offset: pe.rva_to_offset(rva).unwrap_or(0),
        rva,
        generic_classes_count,
        generic_classes_rva,
        generic_insts_count,
        generic_insts_rva,
        generic_method_table_count,
        generic_method_table_rva,
        types_count,
        types_rva,
        types_are_pointers,
        method_specs_count,
        method_specs_rva,
        field_offsets_count: fld_count,
        field_offsets_rva,
        type_definition_sizes_count: sizes_count,
        type_definition_sizes_rva,
        metadata_usages_count,
        metadata_usages_rva,
    })
}

fn probe_types_are_pointers(pe: &PeFile, types_rva: u32, count: u32) -> Result<bool> {
    let mut pointer_like = 0;
    let mut inline_like = 0;
    for index in sample_indices(count, 16) {
        let slot = types_rva + index * 8;
        if let Ok(value) = pe.read_pointer_at_rva(slot) {
            match pe.pointer_to_rva(value) {
                Some(target_rva) => {
                    if let Ok(bytes) = pe.read_at_rva(target_rva, 12) {
                        let kind = bytes[10];
                        if type_kind::name(kind).is_some() && bytes[8] < 0x02 {
                            pointer_like += 1;
                            continue;
                        }
                    }
                    pointer_like += 1;
                }
                None => inline_like += 1,
            }
        }
    }
    if pointer_like == 0 && inline_like > 0 {
        Ok(false)
    } else {
        Ok(true)
    }
}

fn validate_types_sample(pe: &PeFile, types_rva: u32, count: u32, pointers: bool) -> Result<()> {
    for index in sample_indices(count, 32) {
        let type_rva = if pointers {
            let slot = types_rva + index * 8;
            let value = pe.read_pointer_at_rva(slot)?;
            pe.pointer_to_rva(value)
                .ok_or(Error::InvalidMetadataRegistration {
                    offset: types_rva as usize,
                    reason: format!("types[{index}] 指针 {value:#x} 不在镜像内"),
                })?
        } else {
            types_rva + index * IL2CPP_TYPE_SIZE as u32
        };
        let bytes = pe.read_at_rva(type_rva, IL2CPP_TYPE_SIZE)?;
        let kind = bytes[10];
        let attrs = u16::from_le_bytes(bytes[8..10].try_into().expect("2 bytes"));
        if type_kind::name(kind).is_none() {
            return Err(Error::InvalidMetadataRegistration {
                offset: types_rva as usize,
                reason: format!("types[{index}] 的类型种类 {kind:#x} 非法"),
            });
        }
        if attrs > 0x7ff {
            return Err(Error::InvalidMetadataRegistration {
                offset: types_rva as usize,
                reason: format!("types[{index}] attrs={attrs:#x} 过大"),
            });
        }
    }
    Ok(())
}

fn validate_field_offsets_sample(pe: &PeFile, field_offsets_rva: u32, count: u32) -> Result<()> {
    for index in sample_indices(count, 32) {
        let slot = field_offsets_rva + index * 8;
        let value = pe.read_pointer_at_rva(slot)?;
        if value == 0 {
            // 零字段类型允许 NULL。
            continue;
        }
        let array_rva = pe
            .pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: field_offsets_rva as usize,
                reason: format!("fieldOffsets[{index}] 指针 {value:#x} 不在镜像内"),
            })?;
        let offset = pe.read_i32_at_rva(array_rva)?;
        if offset != -1 && (offset as u32 & 0x7fff_ffff) > 0x10_0000 {
            return Err(Error::InvalidMetadataRegistration {
                offset: field_offsets_rva as usize,
                reason: format!("fieldOffsets[{index}][0] = {offset} 不合理"),
            });
        }
    }
    Ok(())
}

fn validate_sizes_sample(pe: &PeFile, sizes_rva: u32, count: u32) -> Result<()> {
    for index in sample_indices(count, 32) {
        let slot = sizes_rva + index * 8;
        let value = pe.read_pointer_at_rva(slot)?;
        let struct_rva = pe
            .pointer_to_rva(value)
            .ok_or(Error::InvalidMetadataRegistration {
                offset: sizes_rva as usize,
                reason: format!("typeDefinitionsSizes[{index}] 指针 {value:#x} 不在镜像内"),
            })?;
        let instance_size = pe.read_u32_at_rva(struct_rva)?;
        if instance_size > 0x0100_0000 {
            return Err(Error::InvalidMetadataRegistration {
                offset: sizes_rva as usize,
                reason: format!("typeDefinitionsSizes[{index}].instance_size={instance_size} 过大"),
            });
        }
    }
    Ok(())
}

fn sample_indices(count: u32, take: usize) -> Vec<u32> {
    if count == 0 {
        return Vec::new();
    }
    let mut indices: Vec<u32> = (0..count.min(take as u32)).collect();
    for extra in [count / 2, count.saturating_sub(1)] {
        if extra < count && !indices.contains(&extra) {
            indices.push(extra);
        }
    }
    indices
}

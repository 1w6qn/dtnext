use super::*;

pub(super) fn add_to_package(
    package: &[u8],
    type_name: &str,
    key_name: &str,
    file_index: u32,
) -> Result<(Vec<u8>, u32)> {
    let package_id = package_id(package)?;
    if package.len() < PACKAGE_HEADER_SIZE {
        bail!(
            "package chunk is {} bytes, smaller than the {PACKAGE_HEADER_SIZE}-byte header",
            package.len()
        );
    }
    let package_header = u16_at(package, 2)? as usize;
    if package_header < PACKAGE_HEADER_SIZE || package_header > package.len() {
        bail!(
            "package header size {package_header} is unsupported (expected >= \
             {PACKAGE_HEADER_SIZE}, chunk {} bytes)",
            package.len()
        );
    }
    let type_offset = u32_at(package, 268)? as usize;
    let key_offset = u32_at(package, 276)? as usize;
    if type_offset >= key_offset {
        bail!(
            "package header typeStrings offset {type_offset} must be below keyStrings offset \
             {key_offset} (reference layout assumption)"
        );
    }
    let type_pool_size = u32_at(package, type_offset + 4)? as usize;
    let type_pool_bytes = package
        .get(type_offset..type_offset + type_pool_size)
        .context("package typeStrings chunk lies outside the package")?;
    let type_pool = Pool::parse(type_pool_bytes)?;

    let mut found_type = None;
    for index in 0..type_pool.count {
        if type_pool.string(index)? == type_name {
            found_type = Some(index);
            break;
        }
    }
    let Some(type_index) = found_type else {
        let mut available = Vec::new();
        for index in 0..type_pool.count.min(16) {
            available.push(type_pool.string(index)?);
        }
        bail!(
            "resource type {type_name:?} is not present in package {package_id:#04x}; cannot \
             append a file resource of that type (available: {})",
            available.join(", ")
        );
    };
    let type_id = u8::try_from(type_index + 1)
        .ok()
        .filter(|id| *id != 0)
        .context("resource type index does not fit in a type id")?;

    let mut sub: Vec<(usize, u16, Vec<u8>)> = subchunks(package)?
        .into_iter()
        .map(|(pos, typ, size)| (pos, typ, package[pos..pos + size].to_vec()))
        .collect();

    let mut specs = 0usize;
    let mut count = None;
    for (_, typ, bytes) in &sub {
        if *typ == RES_TABLE_TYPE_SPEC_TYPE && bytes.get(8) == Some(&type_id) {
            specs += 1;
            count = Some(u32_at(bytes, 12)?);
        }
    }
    if specs != 1 {
        bail!(
            "expected exactly one typeSpec for resource type {type_name:?} (id {type_id}), \
             found {specs}"
        );
    }
    let count = count.context("internal error: typeSpec count not recorded")?;
    if count >= 65_535 {
        bail!(
            "resource type {type_name:?} already has {count} entries; ids would overflow the \
             16-bit entry index"
        );
    }
    let resource_id = (package_id << 24) | ((type_id as u32) << 16) | count;

    let mut key_index = None;
    for (pos, _, bytes) in &mut sub {
        if *pos == key_offset {
            let (new_pool, index) = append_pool_string(bytes, key_name)?;
            *bytes = new_pool;
            key_index = Some(index);
        }
    }
    let key_index = key_index.with_context(|| {
        format!("package header keyStrings offset {key_offset} does not point at a sub-chunk")
    })?;

    let mut default_configs = 0u32;
    for (_, typ, bytes) in &mut sub {
        if *typ == RES_TABLE_TYPE_SPEC_TYPE && bytes.get(8) == Some(&type_id) {
            write_u32_at(bytes, 12, count + 1)?;
            bytes.extend_from_slice(&0u32.to_le_bytes());
            let size = bytes.len();
            write_u32_at(
                bytes,
                4,
                u32::try_from(size).context("typeSpec chunk too large")?,
            )?;
        } else if *typ == RES_TABLE_TYPE_TYPE && bytes.get(8) == Some(&type_id) {
            let header_size = u16_at(bytes, 2)? as usize;
            ensure_supported_type_chunk(bytes, "add_file_resource")?;
            let entry_count = u32_at(bytes, 12)?;
            let entries_start = u32_at(bytes, 16)? as usize;
            if entry_count != count {
                bail!(
                    "resource type {type_name:?} has inconsistent entry counts: typeSpec says \
                     {count}, type chunk says {entry_count}"
                );
            }
            check_offset_table(bytes, header_size, entry_count, bytes.len())?;
            let config_size = u32_at(bytes, 20)? as usize;
            let config_end = 20usize
                .checked_add(config_size)
                .context("config size overflows usize")?;
            if config_end > bytes.len() {
                bail!(
                    "type chunk config declares {config_size} bytes, beyond the chunk ({} bytes)",
                    bytes.len()
                );
            }
            // The reference computes `default = not any(config bytes after the
            // size field)`, i.e. a purely default config.
            let is_default =
                config_end <= 24 || bytes[24..config_end].iter().all(|byte| *byte == 0);

            // The new entry is appended after the existing entry data.
            let offset = if is_default {
                u32::try_from(bytes.len() - entries_start)
                    .context("entry offset does not fit in 32 bits")?
            } else {
                NO_ENTRY
            };
            let mut updated = Vec::with_capacity(bytes.len() + 4 + 16);
            let offsets_end = header_size + entry_count as usize * 4;
            updated.extend_from_slice(&bytes[..offsets_end]);
            updated.extend_from_slice(&offset.to_le_bytes());
            updated.extend_from_slice(&bytes[offsets_end..]);
            if is_default {
                // ResTable_entry { size: 8, flags: 0, key } +
                // Res_value { size: 8, res0: 0, dataType: TYPE_STRING, data: file_index }.
                updated.extend_from_slice(&8u16.to_le_bytes());
                updated.extend_from_slice(&0u16.to_le_bytes());
                updated.extend_from_slice(&key_index.to_le_bytes());
                updated.extend_from_slice(&8u16.to_le_bytes());
                updated.push(0);
                updated.push(TYPE_STRING);
                updated.extend_from_slice(&file_index.to_le_bytes());
            }
            let size = u32::try_from(updated.len()).context("type chunk too large")?;
            write_u32_at(&mut updated, 4, size)?;
            write_u32_at(&mut updated, 12, count + 1)?;
            write_u32_at(
                &mut updated,
                16,
                u32::try_from(entries_start + 4).context("entriesStart overflows 32 bits")?,
            )?;
            *bytes = updated;
            if is_default {
                default_configs += 1;
            }
        }
    }
    if default_configs != 1 {
        bail!(
            "expected exactly one default config chunk for resource type {type_name:?}, found \
             {default_configs} (the reference implementation cannot guess which config to extend)"
        );
    }

    let body: Vec<u8> = sub
        .iter()
        .flat_map(|(_, _, bytes)| bytes.iter().copied())
        .collect();
    let mut new_header = package[..package_header].to_vec();
    let size = package_header
        .checked_add(body.len())
        .filter(|size| *size <= u32::MAX as usize)
        .context("package chunk would exceed 4 GiB")?;
    write_u32_at(&mut new_header, 4, size as u32)?;
    new_header.extend_from_slice(&body);
    Ok((new_header, resource_id))
}

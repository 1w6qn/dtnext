use super::components::build_component;
use super::document::{Document, find_start_element, label_typed_value};
use super::*;

pub fn parse_info(raw: &[u8]) -> Result<ManifestInfo> {
    let doc = Document::parse(raw)?;
    let mut info = ManifestInfo::default();
    let mut found_manifest = false;

    for index in 0..doc.chunks.len() {
        let chunk = &doc.chunks[index];
        if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
            continue;
        }
        let tag = doc.pool.get(read_u32(chunk, 20)?)?.to_string();
        info.tags.push(tag.clone());
        let (start, attr_size, count) = element_attributes(chunk)?;
        for slot in 0..count {
            let at = start + attr_size * slot;
            let name_index = read_u32(chunk, at + 4)?;
            let name = doc.pool.get(name_index)?;
            let resid = doc.resource_of(name_index);
            let value_type = chunk[at + 15];
            let data = read_u32(chunk, at + 16)?;
            if tag == "manifest" {
                found_manifest = true;
                if name == "package" {
                    if value_type == data_type::STRING {
                        info.package = doc.pool.get(data)?.to_string();
                    }
                } else if name == "versionCode" || resid == ATTR_VERSION_CODE {
                    if value_type == data_type::INT_DEC {
                        info.version_code = Some(data);
                    }
                } else if name == "versionName" || resid == ATTR_VERSION_NAME {
                    if value_type == data_type::STRING {
                        info.version_name = Some(doc.pool.get(data)?.to_string());
                    }
                }
            } else if tag == "application" {
                if name == "label" || resid == ATTR_LABEL {
                    if value_type == data_type::STRING {
                        info.label = Some(doc.pool.get(data)?.to_string());
                    }
                }
                if name == "networkSecurityConfig" || resid == ATTR_NETWORK_SECURITY_CONFIG {
                    info.has_network_security_config = true;
                }
            }
        }
    }

    if !found_manifest {
        bail!("binary XML has no <manifest> element");
    }
    if info.package.is_empty() {
        bail!("<manifest> has no string @package attribute");
    }
    Ok(info)
}

/// Rewrite package identity without touching class names.
pub fn clone_for_package(
    raw: &[u8],
    old: &str,
    new: &str,
    label: Option<&str>,
) -> Result<(Vec<u8>, Vec<Edit>)> {
    let mut doc = Document::parse(raw)?;
    let mut patches: Vec<Rewrite> = Vec::new();
    let mut package_matched = false;

    for index in 0..doc.chunks.len() {
        let chunk = &doc.chunks[index];
        if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
            continue;
        }
        let tag = doc.pool.get(read_u32(chunk, 20)?)?.to_string();
        let (start, attr_size, count) = element_attributes(chunk)?;
        for slot in 0..count {
            let at = start + attr_size * slot;
            let name_index = read_u32(chunk, at + 4)?;
            let name = doc.pool.get(name_index)?.to_string();
            let value_type = chunk[at + 15];
            let data = read_u32(chunk, at + 16)?;
            let before = if value_type == data_type::STRING {
                Some(doc.pool.get(data)?.to_string())
            } else {
                None
            };
            let after = rewrite_value(&tag, &name, before.as_deref(), old, new, label)?;
            if tag == "manifest" && name == "package" {
                package_matched = true;
            }
            let Some(after) = after else { continue };
            if before.as_deref() == Some(after.as_str()) {
                continue;
            }
            patches.push(Rewrite {
                chunk: index,
                offset: at,
                tag: tag.clone(),
                attribute: name,
                before,
                after,
                new_index: 0,
            });
        }
    }

    if !package_matched {
        bail!("<manifest> has no @package attribute; cannot rename {old:?}");
    }
    if !patches
        .iter()
        .any(|patch| patch.tag == "manifest" && patch.attribute == "package")
    {
        bail!("<manifest> @package is not {old:?}; nothing to rename");
    }

    for patch in &mut patches {
        patch.new_index = doc.pool.add(&patch.after);
    }
    for patch in &patches {
        let chunk = &mut doc.chunks[patch.chunk];
        let index = patch.new_index as u32;
        write_u32(chunk, patch.offset + 8, index); // rawValue
        chunk[patch.offset + 15] = data_type::STRING;
        write_u32(chunk, patch.offset + 16, index); // typedValue.data
    }

    let edits = patches
        .into_iter()
        .map(|patch| Edit {
            tag: patch.tag,
            attribute: patch.attribute,
            before: patch.before,
            after: Some(patch.after),
        })
        .collect();
    Ok((doc.serialize(), edits))
}

pub fn append_components(
    raw: &[u8],
    package: &str,
    app_label: Option<&str>,
    components: &[ComponentSpec],
) -> Result<Vec<u8>> {
    let mut doc = Document::parse(raw)?;

    for (name, resource_id) in [
        ("theme", ATTR_THEME),
        ("name", ATTR_NAME),
        ("exported", ATTR_EXPORTED),
        ("authorities", ATTR_AUTHORITIES),
        ("initOrder", ATTR_INIT_ORDER),
    ] {
        let index = doc.pool.add(name);
        doc.set_resource(index, resource_id)?;
    }
    let android_namespace = doc.pool.add(ANDROID_NAMESPACE) as u32;

    // `authorities` are carried verbatim by ComponentSpec, so the package
    // argument is informational only here (the reference implementation would
    // derive the bootstrap provider authorities from it).
    let _ = package;

    if let Some(label) = app_label {
        // Relabel the application and every attribute that shares its typed
        // value, exactly like the reference: the application's label attribute
        // is looked up by resource id, not by literal value, so a resource
        // reference label works too.
        let label_index = doc.pool.add(label) as u32;
        let mut application_label: Option<Vec<u8>> = None;
        for index in 0..doc.chunks.len() {
            let chunk = &doc.chunks[index];
            if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
                continue;
            }
            if doc.pool.get(read_u32(chunk, 20)?)? != "application" {
                continue;
            }
            if let Some(bytes) = label_typed_value(&doc, index)? {
                application_label = Some(bytes);
            }
        }
        let application_label = application_label.ok_or_else(|| {
            anyhow::anyhow!("application label missing; cannot relabel to {label:?}")
        })?;

        let mut targets: Vec<(usize, usize)> = Vec::new();
        for index in 0..doc.chunks.len() {
            let chunk = &doc.chunks[index];
            if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
                continue;
            }
            let (start, attr_size, count) = element_attributes(chunk)?;
            for slot in 0..count {
                let at = start + attr_size * slot;
                let name_index = read_u32(chunk, at + 4)?;
                if doc.resource_of(name_index) == ATTR_LABEL
                    && chunk.get(at + 12..at + 20) == Some(application_label.as_slice())
                {
                    targets.push((index, at));
                }
            }
        }
        for (index, at) in targets {
            let chunk = &mut doc.chunks[index];
            write_u32(chunk, at + 8, label_index);
            write_u16(chunk, at + 12, 8);
            chunk[at + 14] = 0;
            chunk[at + 15] = data_type::STRING;
            write_u32(chunk, at + 16, label_index);
        }
    }

    let mut extra: Vec<Vec<u8>> = Vec::new();
    for component in components {
        extra.extend(build_component(&mut doc.pool, android_namespace, component));
    }

    let mut application_end: Option<usize> = None;
    for (index, chunk) in doc.chunks.iter().enumerate() {
        if chunk_type(chunk) != RES_XML_END_ELEMENT_TYPE {
            continue;
        }
        if doc.pool.get(read_u32(chunk, 20)?)? == "application" {
            application_end = Some(index);
            break;
        }
    }
    let application_end =
        application_end.ok_or_else(|| anyhow::anyhow!("<application> end tag missing"))?;
    for (offset, chunk) in extra.into_iter().enumerate() {
        doc.chunks.insert(application_end + offset, chunk);
    }

    doc.rebuild_resource_map();
    Ok(doc.serialize())
}

pub fn set_application_attr(
    raw: &[u8],
    attr_name: &str,
    attr_resource_id: u32,
    value: AttrValue,
) -> Result<Vec<u8>> {
    let mut doc = Document::parse(raw)?;
    let application = find_start_element(&doc, "application")?
        .ok_or_else(|| anyhow::anyhow!("<application> element missing"))?;
    let (start, attr_size, count) = element_attributes(&doc.chunks[application])?;

    let mut existing: Option<usize> = None;
    for slot in 0..count {
        let at = start + attr_size * slot;
        let name_index = read_u32(&doc.chunks[application], at + 4)?;
        if doc.pool.get(name_index)? == attr_name || doc.resource_of(name_index) == attr_resource_id
        {
            existing = Some(at);
            break;
        }
    }

    let (type_byte, raw_value, data) = encode_value(&mut doc.pool, &value);

    if let Some(at) = existing {
        let name_index = read_u32(&doc.chunks[application], at + 4)?;
        doc.set_resource(name_index as usize, attr_resource_id)?;
        let chunk = &mut doc.chunks[application];
        write_u32(chunk, at + 8, raw_value);
        write_u16(chunk, at + 12, 8);
        chunk[at + 14] = 0;
        chunk[at + 15] = type_byte;
        write_u32(chunk, at + 16, data);
        doc.rebuild_resource_map();
        return Ok(doc.serialize());
    }

    let name_index = doc.pool.add(attr_name) as u32;
    doc.set_resource(name_index as usize, attr_resource_id)?;
    let namespace = match doc.pool.strings.iter().position(|s| s == ANDROID_NAMESPACE) {
        Some(index) => index as u32,
        None => doc.pool.add(ANDROID_NAMESPACE) as u32,
    };

    let mut slot = count;
    for candidate in 0..count {
        let at = start + attr_size * candidate;
        let candidate_name = read_u32(&doc.chunks[application], at + 4)?;
        let candidate_resid = doc.resource_of(candidate_name);
        if candidate_resid != 0 && candidate_resid > attr_resource_id {
            slot = candidate;
            break;
        }
    }
    let insert_at = start + attr_size * slot;

    let mut attribute = Vec::with_capacity(20);
    attribute.extend_from_slice(&namespace.to_le_bytes());
    attribute.extend_from_slice(&name_index.to_le_bytes());
    attribute.extend_from_slice(&raw_value.to_le_bytes());
    attribute.extend_from_slice(&8u16.to_le_bytes());
    attribute.push(0); // res0
    attribute.push(type_byte);
    attribute.extend_from_slice(&data.to_le_bytes());
    doc.chunks[application].splice(insert_at..insert_at, attribute);

    write_u16(&mut doc.chunks[application], 28, (count + 1) as u16);
    let new_size = chunk_size(&doc.chunks[application]) + 20;
    write_u32(&mut doc.chunks[application], 4, new_size as u32);

    doc.rebuild_resource_map();
    Ok(doc.serialize())
}

pub fn application_attr(raw: &[u8], attr_name: &str) -> Result<Option<AttrValue>> {
    let doc = Document::parse(raw)?;
    let Some(application) = find_start_element(&doc, "application")? else {
        return Ok(None);
    };
    let chunk = &doc.chunks[application];
    let (start, attr_size, count) = element_attributes(chunk)?;
    for slot in 0..count {
        let at = start + attr_size * slot;
        let name_index = read_u32(chunk, at + 4)?;
        if doc.pool.get(name_index)? == attr_name {
            return read_attr_value(&doc.pool, chunk, at);
        }
    }
    Ok(None)
}

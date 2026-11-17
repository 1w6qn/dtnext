//! Binary XML (`AndroidManifest.xml` / `res/xml/*.xml`) reader and editor.
//!
//! Format: `ResChunk_header { u16 type; u16 header_size; u32 size }` chunks.
//! A document starts with `RES_XML_TYPE` (0x0003, header_size 8), followed by a
//! string pool (0x0001) and an optional resource-id map (0x0180), then
//! `RES_XML_START_NAMESPACE` / `START_ELEMENT` (0x0102) / `END_ELEMENT` (0x0103)
//! / `END_NAMESPACE` chunks.
//!
//! `RES_XML_START_ELEMENT`: header_size 16, body starts at +16 with
//! `lineNumber u32, comment u32, ns u32, name u32, attributeStart u16,
//! attributeSize u16, attributeCount u16, idIndex u16, classIndex u16,
//! styleIndex u16`; attributes follow at `16 + attributeStart`, each 20 bytes:
//! `ns u32, name u32, rawValue u32, typedValue { u8 size, u8 res0, u8 dataType,
//! u8 data }` (little endian, so value type is at +15 and data at +16..20).
//!
//! Attribute string values use dataType `TYPE_STRING` (0x03) with `rawValue`
//! and `data` both holding the string-pool index. Reference values use
//! `TYPE_REFERENCE` (0x01); ints use `TYPE_INT_DEC` (0x10); booleans
//! `TYPE_INT_BOOLEAN` (0x12).
//!
//! Reference implementation: LocalArk `tools/packaging/manifest_clone.py` and
//! `tools/packaging/append_components.py` (GPL-3.0). Both rebuild the single
//! string pool at the end and leave every other chunk byte-identical; that is
//! the safest strategy because no other chunk stores string-pool indices except
//! START_ELEMENT attributes and the resource map.
//!
//! Important traps:
//! * The string pool may be UTF-8 or UTF-16; `flags & 0x100` selects UTF-8.
//!   Rebuilding always clears `SORTED_FLAG` (0x1) because appended strings are
//!   not sorted.
//! * UTF-8 pools store `u8 utf16Length[, u8 utf8Length]` varints; UTF-16 pools
//!   store `u16 len[, u16 high]`.
//! * `attributeStart` is relative to the start of the node body (offset 16),
//!   not to the node start.
//! * The resource-id map chunk (0x0180) maps string-pool index -> attr resource
//!   id; appending an attribute that already has a resource id requires the map
//!   entry at that string index, and existing entries must stay at their
//!   indices (`append_components` asserts `resources[index] in (0, resid)`).
//! * Existing attribute indices must never be renumbered: append new strings at
//!   the end only.

use anyhow::{bail, Result};

/// `RES_XML_TYPE` chunk type of a whole binary XML document.
pub const RES_XML_TYPE: u16 = 0x0003;
/// `RES_STRING_POOL_TYPE`.
pub const RES_STRING_POOL_TYPE: u16 = 0x0001;
/// `RES_XML_RESOURCE_MAP_TYPE`.
pub const RES_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;
/// `RES_XML_START_ELEMENT_TYPE`.
pub const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
/// `RES_XML_END_ELEMENT_TYPE`.
pub const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;

/// `Res_value.dataType` values used by this crate.
pub mod data_type {
    pub const NULL: u8 = 0x00;
    pub const REFERENCE: u8 = 0x01;
    pub const STRING: u8 = 0x03;
    pub const INT_DEC: u8 = 0x10;
    pub const INT_BOOLEAN: u8 = 0x12;
}

/// `android:networkSecurityConfig` attribute resource id (API 24+).
pub const ATTR_NETWORK_SECURITY_CONFIG: u32 = 0x0101_0527;
/// `android:theme` attribute resource id.
pub const ATTR_THEME: u32 = 0x0101_0000;
/// `android:name` attribute resource id.
pub const ATTR_NAME: u32 = 0x0101_0003;
/// `android:label` attribute resource id.
pub const ATTR_LABEL: u32 = 0x0101_0001;
/// `android:exported` attribute resource id.
pub const ATTR_EXPORTED: u32 = 0x0101_0010;
/// `android:authorities` attribute resource id.
pub const ATTR_AUTHORITIES: u32 = 0x0101_0018;
/// `android:initOrder` attribute resource id.
pub const ATTR_INIT_ORDER: u32 = 0x0101_001a;

/// `android:versionCode` attribute resource id.
const ATTR_VERSION_CODE: u32 = 0x0101_021b;
/// `android:versionName` attribute resource id.
const ATTR_VERSION_NAME: u32 = 0x0101_021c;

/// Value written to `Res_value.data` / `rawValue` when it has no index.
const NO_INDEX: u32 = 0xffff_ffff;

/// Namespace URI every framework attribute lives in.
const ANDROID_NAMESPACE: &str = "http://schemas.android.com/apk/res/android";

/// A typed attribute value, as stored in a `START_ELEMENT` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrValue {
    /// `TYPE_STRING`: string-pool entry.
    String(String),
    /// `TYPE_REFERENCE`: `@res/id` style value.
    Reference(u32),
    /// `TYPE_INT_DEC`.
    Int(u32),
    /// `TYPE_INT_BOOLEAN`.
    Bool(bool),
}

impl AttrValue {
    /// `Res_value.dataType` byte for this value.
    pub fn data_type(&self) -> u8 {
        match self {
            AttrValue::String(_) => data_type::STRING,
            AttrValue::Reference(_) => data_type::REFERENCE,
            AttrValue::Int(_) => data_type::INT_DEC,
            AttrValue::Bool(_) => data_type::INT_BOOLEAN,
        }
    }

    /// Raw `Res_value.data` word for this value.
    pub fn data(&self) -> u32 {
        match self {
            AttrValue::String(_) => u32::MAX, // filled in by the string pool writer
            AttrValue::Reference(id) => *id,
            AttrValue::Int(value) => *value,
            AttrValue::Bool(value) => u32::from(*value),
        }
    }
}

/// One attribute rewrite, reported back to `build.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Element tag, e.g. `manifest`, `application`, `activity`.
    pub tag: String,
    /// Attribute name, e.g. `package`, `label`, `name`, `authorities`.
    pub attribute: String,
    /// Value before the edit (`None` when the attribute was absent or not a string).
    pub before: Option<String>,
    /// Value after the edit.
    pub after: Option<String>,
}

impl Edit {
    /// Render for the build log / report.
    pub fn describe(&self) -> String {
        format!(
            "{}@{}: {} -> {}",
            self.tag,
            self.attribute,
            self.before.as_deref().unwrap_or("<none>"),
            self.after.as_deref().unwrap_or("<none>")
        )
    }
}

/// Identity fields read out of `AndroidManifest.xml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestInfo {
    /// `manifest/@package`.
    pub package: String,
    /// `android:versionCode`.
    pub version_code: Option<u32>,
    /// `android:versionName`.
    pub version_name: Option<String>,
    /// `application/@android:label` (resolved string, not a resource reference).
    pub label: Option<String>,
    /// Whether `<application>` carries `android:networkSecurityConfig`.
    pub has_network_security_config: bool,
    /// Every element tag in document order, for structural sanity checks.
    pub tags: Vec<String>,
}

/// Component kinds that can be appended to `<application>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentKind {
    Provider,
    Activity,
    ActivityAlias,
    Service,
    Receiver,
}

impl ComponentKind {
    /// XML tag for this component kind.
    pub fn tag(self) -> &'static str {
        match self {
            ComponentKind::Provider => "provider",
            ComponentKind::Activity => "activity",
            ComponentKind::ActivityAlias => "activity-alias",
            ComponentKind::Service => "service",
            ComponentKind::Receiver => "receiver",
        }
    }
}

/// A component element appended to `<application>`.
///
/// `name` is written verbatim (fully qualified). Attribute order is by resource
/// id, matching `append_components.py` (`name`, `exported`, `authorities`,
/// `initOrder`, `theme`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSpec {
    pub kind: ComponentKind,
    /// Fully qualified class name, e.g. `com.example.bootstrap.BootstrapProvider`.
    pub name: String,
    pub exported: bool,
    /// `android:authorities` for providers.
    pub authorities: Option<String>,
    /// `android:initOrder` for providers.
    pub init_order: Option<u32>,
    /// `android:theme` reference for activities.
    pub theme: Option<u32>,
}

/// Parse `AndroidManifest.xml` and report its identity fields.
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
///
/// Mirrors `manifest_clone.py`:
/// * `manifest/@package`: exactly `old` -> `new`.
/// * `application`/`activity` `label`: -> the supplied label (if any).
/// * `name`/`permission`/`readPermission`/`writePermission` values starting
///   with `old + ".permission."` or equal to `old + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"`:
///   prefix replaced with `new`.
/// * `action`/`category` `name` exactly equal to `old` -> `new`.
/// * component `name` values that start with `.` get `old` prepended; values
///   without any `.` get `old + "."` prepended (class names are untouched
///   because the package rename must not change Java class names).
/// * `authorities` containing `old`: replaced with `new`; otherwise suffixed
///   with `.arklocaltest`.
/// * `taskAffinity`/`process` starting with `old`: prefix replaced with `new`.
///
/// Returns the new document plus every edit performed. Fails if the document
/// has no `manifest/@package` equal to `old`.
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

    // Append the new strings in discovery order (the reference does the same),
    // then patch every attribute in place.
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

/// Append bootstrap components at the end of `<application>`.
///
/// Mirrors `append_components.py`: adds the component start/end element pairs,
/// appends the android namespace URI and any new strings at the end of the
/// pool, extends the resource-id map for the new attribute names and rewrites
/// the string pool. Fails when the document has no `<application>` end tag.
pub fn append_components(
    raw: &[u8],
    package: &str,
    app_label: Option<&str>,
    components: &[ComponentSpec],
) -> Result<Vec<u8>> {
    let mut doc = Document::parse(raw)?;

    // Register the attribute names the generated components use. Order matters:
    // it is the pool-append order of the reference implementation.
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

    // Build the component chunks, appending pool strings as we go.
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

/// Add or replace `android:<attr_name>` on `<application>`.
///
/// Used when the source manifest has no `android:networkSecurityConfig`
/// attribute (e.g. non-Arknights fixtures): inserts the attribute into the
/// `<application>` `START_ELEMENT` and extends the resource-id map entry for
/// `attr_name` to `attr_resource_id`. When the attribute already exists its
/// value is replaced in place (no string is appended for an existing value).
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
        // Overwrite in place: the attribute slot already exists.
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

    // Insert a brand new attribute, ordered by resource id (aapt2 style).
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

/// Read the current `android:<attr_name>` value of `<application>`, if present.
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

// ---------------------------------------------------------------------------
// Binary helpers
// ---------------------------------------------------------------------------

fn truncated(what: &str) -> anyhow::Error {
    anyhow::anyhow!("truncated binary XML while reading {what}")
}

fn read_u16(buf: &[u8], off: usize) -> Result<u16> {
    buf.get(off..off + 2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .ok_or_else(|| truncated("a u16"))
}

fn read_u32(buf: &[u8], off: usize) -> Result<u32> {
    buf.get(off..off + 4)
        .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .ok_or_else(|| truncated("a u32"))
}

fn write_u16(buf: &mut [u8], off: usize, value: u16) {
    buf[off..off + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(buf: &mut [u8], off: usize, value: u32) {
    buf[off..off + 4].copy_from_slice(&value.to_le_bytes());
}

fn chunk_type(chunk: &[u8]) -> u16 {
    read_u16(chunk, 0).unwrap_or(0)
}

fn chunk_size(chunk: &[u8]) -> usize {
    read_u32(chunk, 4).unwrap_or(0) as usize
}

/// Validate a `START_ELEMENT` chunk and return
/// `(attributes_offset, attribute_size, attribute_count)`.
fn element_attributes(chunk: &[u8]) -> Result<(usize, usize, usize)> {
    let attribute_start = read_u16(chunk, 24)? as usize;
    let attribute_size = read_u16(chunk, 26)? as usize;
    let attribute_count = read_u16(chunk, 28)? as usize;
    if attribute_size != 20 {
        bail!("unexpected START_ELEMENT attribute size {attribute_size}");
    }
    let start = 16 + attribute_start;
    let end = start
        .checked_add(attribute_size * attribute_count)
        .ok_or_else(|| anyhow::anyhow!("attribute bounds overflow"))?;
    if end > chunk.len() {
        bail!(
            "START_ELEMENT attributes end at {end}, past chunk length {}",
            chunk.len()
        );
    }
    Ok((start, attribute_size, attribute_count))
}

fn read_attr_value(pool: &StringPool, chunk: &[u8], at: usize) -> Result<Option<AttrValue>> {
    let value_type = chunk[at + 15];
    let data = read_u32(chunk, at + 16)?;
    match value_type {
        data_type::STRING => Ok(Some(AttrValue::String(pool.get(data)?.to_string()))),
        data_type::REFERENCE => Ok(Some(AttrValue::Reference(data))),
        data_type::INT_DEC => Ok(Some(AttrValue::Int(data))),
        data_type::INT_BOOLEAN => Ok(Some(AttrValue::Bool(data != 0))),
        data_type::NULL => Ok(None),
        other => bail!("unsupported attribute value type {other:#04x}"),
    }
}

/// Encode `value` into `(dataType byte, rawValue, data word)`, appending any
/// string it needs at the end of `pool`.
fn encode_value(pool: &mut StringPool, value: &AttrValue) -> (u8, u32, u32) {
    match value {
        AttrValue::String(text) => {
            let index = pool.add(text) as u32;
            (data_type::STRING, index, index)
        }
        AttrValue::Reference(id) => (data_type::REFERENCE, NO_INDEX, *id),
        AttrValue::Int(value) => (data_type::INT_DEC, NO_INDEX, *value),
        AttrValue::Bool(value) => (data_type::INT_BOOLEAN, NO_INDEX, u32::from(*value)),
    }
}

fn push_len8(buf: &mut Vec<u8>, value: usize) {
    if value < 0x80 {
        buf.push(value as u8);
    } else {
        debug_assert!(
            value < 0x8000,
            "string length {value} exceeds the UTF-8 pool varint"
        );
        buf.push(0x80 | ((value >> 8) as u8));
        buf.push((value & 0xff) as u8);
    }
}

fn push_len16(buf: &mut Vec<u8>, value: usize) {
    if value < 0x8000 {
        buf.extend_from_slice(&(value as u16).to_le_bytes());
    } else {
        buf.extend_from_slice(&(0x8000u16 | ((value >> 16) as u16)).to_le_bytes());
        buf.extend_from_slice(&((value & 0xffff) as u16).to_le_bytes());
    }
}

fn read_len8(buf: &[u8], at: usize) -> Result<(usize, usize)> {
    let first = *buf
        .get(at)
        .ok_or_else(|| truncated("a UTF-8 string length"))?;
    if first & 0x80 != 0 {
        let second = *buf
            .get(at + 1)
            .ok_or_else(|| truncated("a UTF-8 string length"))?;
        Ok(((((first & 0x7f) as usize) << 8) | second as usize, at + 2))
    } else {
        Ok((first as usize, at + 1))
    }
}

fn read_len16(buf: &[u8], at: usize) -> Result<(usize, usize)> {
    let first = read_u16(buf, at)?;
    if first & 0x8000 != 0 {
        let second = read_u16(buf, at + 2)?;
        Ok((
            (((first & 0x7fff) as usize) << 16) | second as usize,
            at + 4,
        ))
    } else {
        Ok((first as usize, at + 2))
    }
}

fn encode_resource_map(resources: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 4 * resources.len());
    out.extend_from_slice(&RES_XML_RESOURCE_MAP_TYPE.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&((8 + 4 * resources.len()) as u32).to_le_bytes());
    for resource in resources {
        out.extend_from_slice(&resource.to_le_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// String pool
// ---------------------------------------------------------------------------

/// The single string pool of a binary XML document.
///
/// Rebuilding preserves the original encoding (UTF-8 vs UTF-16) but always
/// clears `SORTED_FLAG`, because appended strings are not sorted.
#[derive(Debug, Clone)]
struct StringPool {
    utf8: bool,
    flags: u32,
    strings: Vec<String>,
}

impl StringPool {
    fn parse(chunk: &[u8]) -> Result<Self> {
        let kind = read_u16(chunk, 0)?;
        if kind != RES_STRING_POOL_TYPE {
            bail!("expected a string pool chunk, got chunk type {kind:#06x}");
        }
        let header_size = read_u16(chunk, 2)? as usize;
        let size = read_u32(chunk, 4)? as usize;
        if header_size != 28 {
            bail!("unexpected string pool header size {header_size}");
        }
        if size != chunk.len() {
            bail!(
                "string pool chunk size {size} does not match its bytes ({})",
                chunk.len()
            );
        }
        let count = read_u32(chunk, 8)? as usize;
        let styles = read_u32(chunk, 12)?;
        let flags = read_u32(chunk, 16)?;
        let strings_start = read_u32(chunk, 20)? as usize;
        let styles_start = read_u32(chunk, 24)?;
        if styles != 0 || styles_start != 0 {
            bail!(
                "styled string pools are not supported (styles={styles}, styles_start={styles_start})"
            );
        }
        let table_end = 28usize
            .checked_add(count * 4)
            .ok_or_else(|| anyhow::anyhow!("string pool offset table overflow"))?;
        if table_end > chunk.len() {
            bail!("string pool offset table extends past the chunk");
        }
        if strings_start > chunk.len() {
            bail!("string pool strings start past the chunk");
        }
        let utf8 = flags & 0x100 != 0;
        let mut strings = Vec::with_capacity(count);
        for index in 0..count {
            let offset = read_u32(chunk, 28 + index * 4)? as usize;
            let at = strings_start
                .checked_add(offset)
                .ok_or_else(|| anyhow::anyhow!("string pool offset overflow"))?;
            if at >= chunk.len() {
                bail!("string {index} starts at {at}, past the chunk end");
            }
            if utf8 {
                let (_units, at) = read_len8(chunk, at)?;
                let (length, at) = read_len8(chunk, at)?;
                let bytes = chunk
                    .get(at..at + length)
                    .ok_or_else(|| truncated("a UTF-8 string"))?;
                strings.push(
                    std::str::from_utf8(bytes)
                        .map_err(|err| anyhow::anyhow!("string {index} is not UTF-8: {err}"))?
                        .to_string(),
                );
            } else {
                let (units, at) = read_len16(chunk, at)?;
                let bytes = chunk
                    .get(at..at + units * 2)
                    .ok_or_else(|| truncated("a UTF-16 string"))?;
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                strings.push(
                    String::from_utf16(&units)
                        .map_err(|err| anyhow::anyhow!("string {index} is not UTF-16: {err}"))?,
                );
            }
        }
        Ok(Self {
            utf8,
            flags,
            strings,
        })
    }

    /// Return the index of `value`, appending it when absent.
    fn add(&mut self, value: &str) -> usize {
        if let Some(index) = self.strings.iter().position(|existing| existing == value) {
            return index;
        }
        self.strings.push(value.to_string());
        self.strings.len() - 1
    }

    fn get(&self, index: u32) -> Result<&str> {
        self.strings
            .get(index as usize)
            .map(String::as_str)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "string pool index {index} out of range ({} strings)",
                    self.strings.len()
                )
            })
    }

    fn encode(&self) -> Vec<u8> {
        let mut offsets = Vec::with_capacity(self.strings.len());
        let mut data: Vec<u8> = Vec::new();
        for value in &self.strings {
            offsets.push(data.len() as u32);
            if self.utf8 {
                let units = value.encode_utf16().count();
                let bytes = value.as_bytes();
                push_len8(&mut data, units);
                push_len8(&mut data, bytes.len());
                data.extend_from_slice(bytes);
                data.push(0);
            } else {
                let units: Vec<u16> = value.encode_utf16().collect();
                push_len16(&mut data, units.len());
                for unit in units {
                    data.extend_from_slice(&unit.to_le_bytes());
                }
                data.extend_from_slice(&[0, 0]);
            }
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let strings_start = 28 + 4 * self.strings.len();
        let mut out = Vec::with_capacity(strings_start + data.len());
        out.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
        out.extend_from_slice(&28u16.to_le_bytes());
        out.extend_from_slice(&((strings_start + data.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(self.strings.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // style count
        out.extend_from_slice(&(self.flags & !1).to_le_bytes());
        out.extend_from_slice(&(strings_start as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // styles start
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&data);
        out
    }
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

/// A parsed binary XML document: its chunks, its string pool and the resource
/// id map. Serialisation only rewrites the string pool (and, when the resource
/// map was edited, the map chunk); every other chunk is kept byte-identical.
struct Document {
    chunks: Vec<Vec<u8>>,
    pool_pos: usize,
    pool: StringPool,
    resources: Vec<u32>,
}

impl Document {
    fn parse(raw: &[u8]) -> Result<Self> {
        let kind = read_u16(raw, 0)?;
        let header_size = read_u16(raw, 2)? as usize;
        let total = read_u32(raw, 4)? as usize;
        if kind != RES_XML_TYPE {
            bail!("not a binary XML document (chunk type {kind:#06x})");
        }
        if header_size != 8 {
            bail!("unexpected binary XML header size {header_size}");
        }
        if total != raw.len() {
            bail!(
                "binary XML header says {total} bytes, file is {} bytes",
                raw.len()
            );
        }

        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let mut pos = 8usize;
        while pos < raw.len() {
            if pos + 8 > raw.len() {
                bail!("truncated chunk header at offset {pos}");
            }
            let ctype = read_u16(raw, pos)?;
            let chead = read_u16(raw, pos + 2)? as usize;
            let csize = read_u32(raw, pos + 4)? as usize;
            if csize < 8 || chead < 8 || chead > csize {
                bail!(
                    "invalid chunk at offset {pos}: type {ctype:#06x} header {chead} size {csize}"
                );
            }
            if csize > raw.len() - pos {
                bail!("chunk at offset {pos} extends past the document end");
            }
            chunks.push(raw[pos..pos + csize].to_vec());
            pos += csize;
        }
        if pos != raw.len() {
            bail!("chunks do not tile the document exactly");
        }

        let mut pools = chunks
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk_type(chunk) == RES_STRING_POOL_TYPE);
        let pool_pos = match pools.next() {
            Some((index, _)) => index,
            None => bail!("binary XML has no string pool"),
        };
        if pools.next().is_some() {
            bail!("binary XML has more than one string pool");
        }
        let pool = StringPool::parse(&chunks[pool_pos])?;

        let mut resources: Vec<u32> = Vec::new();
        if let Some(map) = chunks
            .iter()
            .find(|chunk| chunk_type(chunk) == RES_XML_RESOURCE_MAP_TYPE)
        {
            let size = chunk_size(map);
            if size < 8 || (size - 8) % 4 != 0 {
                bail!("resource map chunk size {size} is not 8 + 4n");
            }
            for index in 0..(size - 8) / 4 {
                resources.push(read_u32(map, 8 + index * 4)?);
            }
        }

        Ok(Self {
            chunks,
            pool_pos,
            pool,
            resources,
        })
    }

    fn serialize(&self) -> Vec<u8> {
        let pool = self.pool.encode();
        let mut body = Vec::new();
        for (index, chunk) in self.chunks.iter().enumerate() {
            if index == self.pool_pos {
                body.extend_from_slice(&pool);
            } else {
                body.extend_from_slice(chunk);
            }
        }
        let mut out = Vec::with_capacity(body.len() + 8);
        out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// Resource id for a string-pool index (`0` means "no resource id").
    fn resource_of(&self, string_index: u32) -> u32 {
        self.resources
            .get(string_index as usize)
            .copied()
            .unwrap_or(0)
    }

    fn set_resource(&mut self, string_index: usize, resource_id: u32) -> Result<()> {
        if self.resources.len() <= string_index {
            self.resources.resize(string_index + 1, 0);
        }
        match self.resources[string_index] {
            0 => {
                self.resources[string_index] = resource_id;
                Ok(())
            }
            existing if existing == resource_id => Ok(()),
            existing => bail!(
                "resource map already maps string {string_index} to {existing:#010x}, refusing to overwrite with {resource_id:#010x}"
            ),
        }
    }

    /// Write the resource map chunk back (inserting one after the pool when the
    /// source document did not have one).
    fn rebuild_resource_map(&mut self) {
        if self.resources.is_empty() {
            return;
        }
        let encoded = encode_resource_map(&self.resources);
        if let Some(index) = self
            .chunks
            .iter()
            .position(|chunk| chunk_type(chunk) == RES_XML_RESOURCE_MAP_TYPE)
        {
            self.chunks[index] = encoded;
        } else {
            self.chunks.insert(self.pool_pos + 1, encoded);
        }
    }
}

fn find_start_element(doc: &Document, tag: &str) -> Result<Option<usize>> {
    for (index, chunk) in doc.chunks.iter().enumerate() {
        if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
            continue;
        }
        if doc.pool.get(read_u32(chunk, 20)?)? == tag {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Typed value bytes (`size, res0, dataType, data` = 8 bytes) of the `label`
/// attribute on start element `index`, looked up by resource id.
fn label_typed_value(doc: &Document, index: usize) -> Result<Option<Vec<u8>>> {
    let chunk = &doc.chunks[index];
    let (start, attr_size, count) = element_attributes(chunk)?;
    let mut found = None;
    for slot in 0..count {
        let at = start + attr_size * slot;
        if doc.resource_of(read_u32(chunk, at + 4)?) == ATTR_LABEL {
            found = Some(chunk[at + 12..at + 20].to_vec());
        }
    }
    Ok(found)
}

/// Build the `START_ELEMENT`/`END_ELEMENT` pair for one component, appending
/// its tag and string values to `pool`.
fn build_component(
    pool: &mut StringPool,
    android_namespace: u32,
    component: &ComponentSpec,
) -> Vec<Vec<u8>> {
    let tag_index = pool.add(component.kind.tag()) as u32;

    let mut attributes: Vec<(u32, &'static str, AttrValue)> = vec![
        (ATTR_NAME, "name", AttrValue::String(component.name.clone())),
        (
            ATTR_EXPORTED,
            "exported",
            AttrValue::Bool(component.exported),
        ),
    ];
    if let Some(authorities) = &component.authorities {
        attributes.push((
            ATTR_AUTHORITIES,
            "authorities",
            AttrValue::String(authorities.clone()),
        ));
    }
    if let Some(init_order) = component.init_order {
        attributes.push((ATTR_INIT_ORDER, "initOrder", AttrValue::Int(init_order)));
    }
    if let Some(theme) = component.theme {
        attributes.push((ATTR_THEME, "theme", AttrValue::Reference(theme)));
    }
    // Reference implementation sorts attributes by resource id (theme sorts
    // before name, which is why activities put `theme` first).
    attributes.sort_by_key(|(resource_id, _, _)| *resource_id);

    let mut encoded_attributes: Vec<Vec<u8>> = Vec::with_capacity(attributes.len());
    for (_, attribute_name, value) in &attributes {
        let name_index = pool.add(attribute_name) as u32;
        let (raw_value, type_byte, data) = match value {
            AttrValue::String(text) => {
                let index = pool.add(text) as u32;
                (index, data_type::STRING, index)
            }
            AttrValue::Reference(id) => (NO_INDEX, data_type::REFERENCE, *id),
            AttrValue::Int(value) => (NO_INDEX, data_type::INT_DEC, *value),
            AttrValue::Bool(value) => (NO_INDEX, data_type::INT_BOOLEAN, u32::from(*value)),
        };
        let mut attribute = Vec::with_capacity(20);
        attribute.extend_from_slice(&android_namespace.to_le_bytes());
        attribute.extend_from_slice(&name_index.to_le_bytes());
        attribute.extend_from_slice(&raw_value.to_le_bytes());
        attribute.extend_from_slice(&8u16.to_le_bytes());
        attribute.push(0); // res0
        attribute.push(type_byte);
        attribute.extend_from_slice(&data.to_le_bytes());
        encoded_attributes.push(attribute);
    }

    let count = encoded_attributes.len();
    let mut start = Vec::with_capacity(36 + 20 * count);
    start.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
    start.extend_from_slice(&16u16.to_le_bytes());
    start.extend_from_slice(&((36 + 20 * count) as u32).to_le_bytes());
    start.extend_from_slice(&0u32.to_le_bytes()); // lineNumber
    start.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    start.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    start.extend_from_slice(&tag_index.to_le_bytes());
    start.extend_from_slice(&20u16.to_le_bytes()); // attributeStart
    start.extend_from_slice(&20u16.to_le_bytes()); // attributeSize
    start.extend_from_slice(&(count as u16).to_le_bytes());
    start.extend_from_slice(&0u16.to_le_bytes()); // idIndex
    start.extend_from_slice(&0u16.to_le_bytes()); // classIndex
    start.extend_from_slice(&0u16.to_le_bytes()); // styleIndex
    for attribute in encoded_attributes {
        start.extend_from_slice(&attribute);
    }

    let mut end = Vec::with_capacity(24);
    end.extend_from_slice(&RES_XML_END_ELEMENT_TYPE.to_le_bytes());
    end.extend_from_slice(&16u16.to_le_bytes());
    end.extend_from_slice(&24u32.to_le_bytes());
    end.extend_from_slice(&0u32.to_le_bytes()); // lineNumber
    end.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    end.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    end.extend_from_slice(&tag_index.to_le_bytes());

    vec![start, end]
}

/// A pending attribute rewrite, collected before the pool is regenerated.
struct Rewrite {
    chunk: usize,
    offset: usize,
    tag: String,
    attribute: String,
    before: Option<String>,
    after: String,
    new_index: usize,
}

/// Decide the new value for one attribute, mirroring `manifest_clone.py`'s
/// branch order exactly.
fn rewrite_value(
    tag: &str,
    name: &str,
    before: Option<&str>,
    old: &str,
    new: &str,
    label: Option<&str>,
) -> Result<Option<String>> {
    if tag == "manifest" && name == "package" {
        return match before {
            Some(value) if value == old => Ok(Some(new.to_string())),
            Some(value) => bail!("<manifest> @package is {value:?}, expected {old:?}"),
            None => bail!("<manifest> @package is not a string literal"),
        };
    }
    if (tag == "application" || tag == "activity") && name == "label" {
        return Ok(label.map(str::to_string));
    }
    if matches!(
        name,
        "name" | "permission" | "readPermission" | "writePermission"
    ) {
        let Some(value) = before else { return Ok(None) };
        let permission_prefix = format!("{old}.permission.");
        if let Some(rest) = value.strip_prefix(&permission_prefix) {
            Ok(Some(format!("{new}.permission.{rest}")))
        } else if value == format!("{old}.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION") {
            Ok(Some(format!(
                "{new}.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"
            )))
        } else if (tag == "action" || tag == "category") && value == old {
            Ok(Some(new.to_string()))
        } else if name == "name"
            && matches!(
                tag,
                "application" | "activity" | "activity-alias" | "service" | "receiver" | "provider"
            )
        {
            if let Some(rest) = value.strip_prefix('.') {
                Ok(Some(format!("{old}.{rest}")))
            } else if !value.contains('.') {
                Ok(Some(format!("{old}.{value}")))
            } else {
                Ok(None)
            }
        } else {
            Ok(None)
        }
    } else if name == "authorities" {
        let Some(value) = before else { return Ok(None) };
        if value.contains(old) {
            Ok(Some(value.replace(old, new)))
        } else {
            Ok(Some(format!("{value}.arklocaltest")))
        }
    } else if matches!(name, "taskAffinity" | "process") {
        let Some(value) = before else { return Ok(None) };
        match value.strip_prefix(old) {
            Some(rest) => Ok(Some(format!("{new}{rest}"))),
            None => Ok(None),
        }
    } else {
        Ok(None)
    }
}

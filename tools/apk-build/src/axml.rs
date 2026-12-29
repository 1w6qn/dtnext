//! Reference implementation: LocalArk `tools/packaging/manifest_clone.py` and
//! `tools/packaging/append_components.py` (GPL-3.0).
//! * `attributeStart` is relative to the start of the node body (offset 16),
//!   not to the node start.
//! * Existing attribute indices must never be renumbered: append new strings at
//!   the end only.

mod components;
mod document;
mod manifest;
mod pool;

pub use manifest::{
    append_components, application_attr, clone_for_package, parse_info, set_application_attr,
};
use pool::StringPool;

use anyhow::{bail, Result};

pub const RES_XML_TYPE: u16 = 0x0003;
pub const RES_STRING_POOL_TYPE: u16 = 0x0001;
pub const RES_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;
pub const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
pub const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;

pub mod data_type {
    pub const NULL: u8 = 0x00;
    pub const REFERENCE: u8 = 0x01;
    pub const STRING: u8 = 0x03;
    pub const INT_DEC: u8 = 0x10;
    pub const INT_BOOLEAN: u8 = 0x12;
}

pub const ATTR_NETWORK_SECURITY_CONFIG: u32 = 0x0101_0527;
pub const ATTR_THEME: u32 = 0x0101_0000;
pub const ATTR_NAME: u32 = 0x0101_0003;
pub const ATTR_LABEL: u32 = 0x0101_0001;
pub const ATTR_EXPORTED: u32 = 0x0101_0010;
pub const ATTR_AUTHORITIES: u32 = 0x0101_0018;
pub const ATTR_INIT_ORDER: u32 = 0x0101_001a;

const ATTR_VERSION_CODE: u32 = 0x0101_021b;
const ATTR_VERSION_NAME: u32 = 0x0101_021c;

const NO_INDEX: u32 = 0xffff_ffff;

const ANDROID_NAMESPACE: &str = "http://schemas.android.com/apk/res/android";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrValue {
    String(String),
    Reference(u32),
    Int(u32),
    Bool(bool),
}

impl AttrValue {
    pub fn data_type(&self) -> u8 {
        match self {
            AttrValue::String(_) => data_type::STRING,
            AttrValue::Reference(_) => data_type::REFERENCE,
            AttrValue::Int(_) => data_type::INT_DEC,
            AttrValue::Bool(_) => data_type::INT_BOOLEAN,
        }
    }

    pub fn data(&self) -> u32 {
        match self {
            AttrValue::String(_) => u32::MAX, // filled in by the string pool writer
            AttrValue::Reference(id) => *id,
            AttrValue::Int(value) => *value,
            AttrValue::Bool(value) => u32::from(*value),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub tag: String,
    pub attribute: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl Edit {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestInfo {
    pub package: String,
    pub version_code: Option<u32>,
    pub version_name: Option<String>,
    pub label: Option<String>,
    pub has_network_security_config: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentKind {
    Provider,
    Activity,
    ActivityAlias,
    Service,
    Receiver,
}

impl ComponentKind {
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
    pub name: String,
    pub exported: bool,
    pub authorities: Option<String>,
    pub init_order: Option<u32>,
    pub theme: Option<u32>,
}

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

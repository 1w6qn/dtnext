//! Synthesize a binary `res/xml/network_security_config.xml`.
//!
//! Mirrors LocalArk `tools/packaging/loopback_nsc.py` (GPL-3.0), which emits a
//! hand-written AXML document with one string pool (UTF-8, `flags = 0x100`) and
//! no resource-id map:
//!
//! ```xml
//! <network-security-config>
//!   <base-config cleartextTrafficPermitted="true">
//!     <trust-anchors>
//!       <certificates src="system"/>
//!       <certificates src="@raw/arklocal_ca"/>
//!     </trust-anchors>
//!   </base-config>
//!   <domain-config>
//!     <domain includeSubdomains="false">127.0.0.1</domain>
//!     ...
//!     <trust-anchors>
//!       <certificates src="@raw/arklocal_ca"/>
//!       <certificates src="system"/>
//!     </trust-anchors>
//!   </domain-config>
//! </network-security-config>
//! ```
//!
//! The `@raw/arklocal_ca` value is a `TYPE_REFERENCE` whose data is the raw
//! file resource id allocated by [`crate::arsc::add_file_resource`]; `system`
//! is a `TYPE_STRING`, and `cleartextTrafficPermitted` / `includeSubdomains`
//! are `TYPE_INT_BOOLEAN`. Domain text is a `CDATA` chunk (0x0104, header 16,
//! body `data u32`).
//!
//! Every element carries a namespace index of `0xFFFFFFFF` (no namespace) and a
//! `lineNumber = 1`.

use anyhow::Result;

/// `RES_XML_TYPE` chunk type of a whole binary XML document.
const RES_XML_TYPE: u16 = 0x0003;
/// `RES_STRING_POOL_TYPE`.
const RES_STRING_POOL_TYPE: u16 = 0x0001;
/// `RES_XML_START_ELEMENT_TYPE`.
const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
/// `RES_XML_END_ELEMENT_TYPE`.
const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;
/// `RES_XML_CDATA_TYPE`.
const RES_XML_CDATA_TYPE: u16 = 0x0104;

/// `Res_value.dataType` values this document uses.
const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_BOOLEAN: u8 = 0x12;

/// No string-pool index / no namespace.
const NO_INDEX: u32 = 0xffff_ffff;

/// Hosts used by the reference implementation when the caller passes none.
const DEFAULT_HOSTS: [&str; 3] = ["127.1", "127.0.0.1", "localhost"];

/// Pool string referencing the injected raw CA resource.
const RAW_CA_REFERENCE: &str = "@raw/arklocal_ca";

/// Pool strings in the exact order the reference implementation emits them.
const INITIAL_STRINGS: [&str; 16] = [
    "network-security-config",
    "base-config",
    "cleartextTrafficPermitted",
    "true",
    "domain-config",
    "domain",
    "includeSubdomains",
    "false",
    "127.1",
    "127.0.0.1",
    "localhost",
    "trust-anchors",
    "certificates",
    "src",
    RAW_CA_REFERENCE,
    "system",
];

/// Build the network-security-config document.
///
/// * `hosts` — domains routed through `domain-config` (typically `127.0.0.1`,
///   `localhost`, `as.hypergryph.com`, ...). Duplicate entries are removed; an
///   empty slice falls back to [`DEFAULT_HOSTS`], like the reference script.
/// * `ca_resource_id` — resource id of the appended raw CA file resource.
/// * `system_anchors` — also trust the platform anchors in `base-config`.
pub fn build(hosts: &[String], ca_resource_id: u32, system_anchors: bool) -> Result<Vec<u8>> {
    let hosts = effective_hosts(hosts);
    let mut pool = Pool::new();
    for value in INITIAL_STRINGS {
        pool.add(value);
    }
    for host in &hosts {
        pool.add(host);
    }

    let mut body = pool.encode();
    let nsc = pool.id("network-security-config");
    let base = pool.id("base-config");
    let cleartext = pool.id("cleartextTrafficPermitted");
    let t = pool.id("true");
    let f = pool.id("false");
    let domain_config = pool.id("domain-config");
    let domain = pool.id("domain");
    let include_subdomains = pool.id("includeSubdomains");
    let trust_anchors = pool.id("trust-anchors");
    let certificates = pool.id("certificates");
    let src = pool.id("src");
    let ca = pool.id(RAW_CA_REFERENCE);
    let system = pool.id("system");

    // <network-security-config>
    begin_element(&mut body, nsc, &[]);
    //   <base-config cleartextTrafficPermitted="true">
    begin_element(&mut body, base, &[(cleartext, t, TYPE_INT_BOOLEAN, 1)]);
    if system_anchors {
        begin_element(&mut body, trust_anchors, &[]);
        begin_element(
            &mut body,
            certificates,
            &[(src, system, TYPE_STRING, system)],
        );
        end_element(&mut body, certificates);
        begin_element(
            &mut body,
            certificates,
            &[(src, ca, TYPE_REFERENCE, ca_resource_id)],
        );
        end_element(&mut body, certificates);
        end_element(&mut body, trust_anchors);
    }
    end_element(&mut body, base);

    //   <domain-config>
    begin_element(&mut body, domain_config, &[]);
    for host in &hosts {
        let host_index = pool.id(host);
        begin_element(
            &mut body,
            domain,
            &[(include_subdomains, f, TYPE_INT_BOOLEAN, 0)],
        );
        cdata(&mut body, host_index);
        end_element(&mut body, domain);
    }
    begin_element(&mut body, trust_anchors, &[]);
    begin_element(
        &mut body,
        certificates,
        &[(src, ca, TYPE_REFERENCE, ca_resource_id)],
    );
    end_element(&mut body, certificates);
    if system_anchors {
        begin_element(
            &mut body,
            certificates,
            &[(src, system, TYPE_STRING, system)],
        );
        end_element(&mut body, certificates);
    }
    end_element(&mut body, trust_anchors);
    end_element(&mut body, domain_config);
    end_element(&mut body, nsc);

    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Render an equivalent plain-text XML document, for debugging and for tests
/// that compare against `aapt`-style output. Does not include the raw CA path.
pub fn render_text(hosts: &[String], system_anchors: bool) -> String {
    let hosts = effective_hosts(hosts);
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str("<network-security-config>\n");
    out.push_str("    <base-config cleartextTrafficPermitted=\"true\">\n");
    if system_anchors {
        out.push_str("        <trust-anchors>\n");
        out.push_str("            <certificates src=\"system\" />\n");
        out.push_str(&format!(
            "            <certificates src=\"{RAW_CA_REFERENCE}\" />\n"
        ));
        out.push_str("        </trust-anchors>\n");
    }
    out.push_str("    </base-config>\n");
    out.push_str("    <domain-config>\n");
    for host in &hosts {
        out.push_str(&format!(
            "        <domain includeSubdomains=\"false\">{host}</domain>\n"
        ));
    }
    out.push_str("        <trust-anchors>\n");
    out.push_str(&format!(
        "            <certificates src=\"{RAW_CA_REFERENCE}\" />\n"
    ));
    if system_anchors {
        out.push_str("            <certificates src=\"system\" />\n");
    }
    out.push_str("        </trust-anchors>\n");
    out.push_str("    </domain-config>\n");
    out.push_str("</network-security-config>\n");
    out
}

/// Hosts to emit: the caller's list (deduplicated, order preserved), or the
/// reference implementation's defaults when the list is empty.
fn effective_hosts(hosts: &[String]) -> Vec<String> {
    if hosts.is_empty() {
        DEFAULT_HOSTS.iter().map(|host| host.to_string()).collect()
    } else {
        unique_hosts(hosts)
    }
}

/// Hosts in first-occurrence order with duplicates removed.
fn unique_hosts(hosts: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(hosts.len());
    for host in hosts {
        if !out.iter().any(|existing| existing == host) {
            out.push(host.clone());
        }
    }
    out
}

/// The single UTF-8 string pool of the generated document.
struct Pool {
    strings: Vec<String>,
}

impl Pool {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
        }
    }

    fn add(&mut self, value: &str) -> u32 {
        if let Some(index) = self.strings.iter().position(|existing| existing == value) {
            return index as u32;
        }
        self.strings.push(value.to_string());
        (self.strings.len() - 1) as u32
    }

    fn id(&self, value: &str) -> u32 {
        self.strings
            .iter()
            .position(|existing| existing == value)
            .unwrap_or_else(|| panic!("pool string {value:?} was never added")) as u32
    }

    fn encode(&self) -> Vec<u8> {
        let mut offsets = Vec::with_capacity(self.strings.len());
        let mut data: Vec<u8> = Vec::new();
        for value in &self.strings {
            offsets.push(data.len() as u32);
            let units = value.encode_utf16().count();
            push_len8(&mut data, units);
            push_len8(&mut data, value.len());
            data.extend_from_slice(value.as_bytes());
            data.push(0);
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
        out.extend_from_slice(&0x100u32.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&(strings_start as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // styles start
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&data);
        out
    }
}

fn push_len8(buf: &mut Vec<u8>, value: usize) {
    if value < 0x80 {
        buf.push(value as u8);
    } else {
        debug_assert!(
            value < 0x8000,
            "string length {value} exceeds the pool varint"
        );
        buf.push(0x80 | ((value >> 8) as u8));
        buf.push((value & 0xff) as u8);
    }
}

/// One attribute of a generated start element:
/// `(name string index, rawValue string index, dataType, data word)`.
type ElementAttribute = (u32, u32, u8, u32);

fn begin_element(out: &mut Vec<u8>, name: u32, attributes: &[ElementAttribute]) {
    let count = attributes.len();
    out.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&((36 + 20 * count) as u32).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // lineNumber
    out.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    out.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    out.extend_from_slice(&name.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // attributeStart
    out.extend_from_slice(&20u16.to_le_bytes()); // attributeSize
    out.extend_from_slice(&(count as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // idIndex
    out.extend_from_slice(&0u16.to_le_bytes()); // classIndex
    out.extend_from_slice(&0u16.to_le_bytes()); // styleIndex
    for (attribute, raw_value, data_type, data) in attributes {
        out.extend_from_slice(&NO_INDEX.to_le_bytes()); // attribute namespace
        out.extend_from_slice(&attribute.to_le_bytes());
        out.extend_from_slice(&raw_value.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.push(0); // res0
        out.push(*data_type);
        out.extend_from_slice(&data.to_le_bytes());
    }
}

fn end_element(out: &mut Vec<u8>, name: u32) {
    out.extend_from_slice(&RES_XML_END_ELEMENT_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&24u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // lineNumber
    out.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    out.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    out.extend_from_slice(&name.to_le_bytes());
}

/// A `CDATA` chunk wrapping a string-pool entry.
fn cdata(out: &mut Vec<u8>, text: u32) {
    out.extend_from_slice(&RES_XML_CDATA_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&28u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // lineNumber
    out.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    out.extend_from_slice(&text.to_le_bytes()); // data (string pool ref)
    out.extend_from_slice(&8u16.to_le_bytes()); // Res_value.size
    out.push(0); // res0
    out.push(TYPE_STRING);
    out.extend_from_slice(&text.to_le_bytes()); // typed data
}

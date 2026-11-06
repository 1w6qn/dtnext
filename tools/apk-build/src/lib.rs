//! Repack an official Arknights APK into a self-signed client that trusts a
//! local CA, redirects its network-security-config and loads an injected
//! module, without recompiling the game.
//!
//! Pipeline (mirrors LocalArk `build.py` r49, see `docs/apk-workflow.md`):
//!
//! ```text
//! official APK (2.7.91 / versionCode 210)
//!   -> axml:  rename package, relabel app, append bootstrap components
//!   -> arsc:  rename package, append raw CA file resource, redirect NSC file
//!   -> nsc:   synthesize res/xml/arklocal_network.xml (binary AXML)
//!   -> zip:   stream-copy every member (sha256 per member), drop META-INF
//!             signature files, swap patched members, append classesN.dex and
//!             assets payloads, 4-byte align uncompressed data
//!   -> sign:  APK Signature Scheme v2 + v3 with a self-signed RSA key
//!   -> verify: re-parse signature blocks, member digests, manifest identity
//!   -> build.json: audit trail (input/output hashes, edits, covered checks)
//! ```
//!
//! Module boundaries are intentionally byte-oriented: every stage takes the
//! current file bytes and returns new bytes plus a description of what changed,
//! so each stage is unit-testable without a 1.5 GB fixture.

pub mod arsc;
pub mod axml;
pub mod build;
pub mod nsc;
pub mod report;
pub mod sign;
pub mod zip;

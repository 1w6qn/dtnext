//! Explicit, trusted local Lua directory packages. Never used by server plugin sync.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const MANIFEST_LIMIT: usize = 4096;
const SOURCE_LIMIT: usize = 64 * 1024;
const MODULE_LIMIT: usize = 16;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Access {
    compatibility: String,
    reads: String,
    writes: String,
}

impl Access {
    fn validate(&self) -> Result<()> {
        for text in [&self.compatibility, &self.reads, &self.writes] {
            ensure!(
                !text.trim().is_empty()
                    && text.chars().count() <= 50
                    && !text.chars().any(|c| c.is_control()
                        || matches!(c, '<' | '>' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
                "invalid local package access text (1-50 printable characters)"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    id: String,
    version: String,
    modules: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dependencies: dtnext_plugins::repository::Dependencies,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    access: Option<Access>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    manifest: Manifest,
    main: String,
    modules: BTreeMap<String, String>,
}

fn module_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        && !matches!(name, "con" | "prn" | "aux" | "nul" | "main")
        && !(bytes.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && bytes[3].is_ascii_digit())
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == 1,
            "unsupported Lua package format (expected 1)"
        );
        ensure!(
            dtnext_plugins::repository::local_id(&self.id),
            "invalid local Lua package id"
        );
        ensure!(
            dtnext_plugins::repository::version(&self.version).is_some(),
            "version must be canonical MAJOR.MINOR.PATCH"
        );
        ensure!(
            self.modules.len() <= MODULE_LIMIT,
            "too many Lua modules (max 16)"
        );
        dtnext_plugins::repository::validate_dependencies(&self.id, &self.dependencies)
            .map_err(anyhow::Error::msg)?;
        if let Some(access) = &self.access {
            access.validate()?;
        }
        let mut seen = BTreeSet::new();
        for name in &self.modules {
            ensure!(module_name(name), "invalid Lua module name: {name:?}");
            ensure!(seen.insert(name), "duplicate Lua module: {name}");
        }
        Ok(())
    }
}

pub(crate) fn metadata(path: &Path, want_dir: bool) -> Result<()> {
    let meta =
        fs::symlink_metadata(path).with_context(|| format!("cannot access {}", path.display()))?;
    let valid = if want_dir {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    ensure!(
        valid && !meta.file_type().is_symlink(),
        "expected a regular package {}: {}",
        if want_dir { "directory" } else { "file" },
        path.display()
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "package reparse point refused: {}",
            path.display()
        );
    }
    Ok(())
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    metadata(path, false)?;
    dtnext_plugins::catalog::read_limited(fs::File::open(path)?, limit)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("cannot read {}", path.display()))
}

fn text_source(source: &str) -> bool {
    !source.trim().is_empty() && !source.contains('\0') && !source.starts_with('\u{feff}')
}

pub fn builtin_entry(id: &str, path: &Path) -> Result<String> {
    use super::catalog::quote;
    ensure!(
        crate::lua_sources::entry_replaceable(id),
        "仅支持可重启的内置插件入口"
    );
    let source = String::from_utf8(read(path, SOURCE_LIMIT)?)?;
    ensure!(text_source(&source), "无效的内置 Lua 入口");
    Ok(format!(
        "assert(DTNEXT_MANAGER_READY==1, '插件管理器尚未就绪'); local ok,err=DTNEXT_MANAGER:ReplaceBuiltin({},{}); assert(ok,err); return 'entry reloaded'",
        quote(id), quote(&source)
    ))
}

impl Bundle {
    pub fn load(dir: &Path) -> Result<Self> {
        metadata(dir, true)?;
        let manifest: Manifest =
            dtnext_json::from_slice(&read(&dir.join("plugin.json"), MANIFEST_LIMIT)?)
                .context("invalid plugin.json")?;
        manifest.validate()?;
        let main = String::from_utf8(read(&dir.join("main.lua"), SOURCE_LIMIT)?)
            .context("main.lua must be UTF-8")?;
        let mut remaining = SOURCE_LIMIT - main.len();
        let mut modules = BTreeMap::new();
        if !manifest.modules.is_empty() {
            let sub = dir.join("lua");
            metadata(&sub, true)?;
            for name in &manifest.modules {
                let source = String::from_utf8(read(&sub.join(format!("{name}.lua")), remaining)?)
                    .with_context(|| format!("module {name} must be UTF-8"))?;
                remaining -= source.len();
                modules.insert(name.clone(), source);
            }
        }
        let bundle = Self {
            manifest,
            main,
            modules,
        };
        bundle.validate()?;
        Ok(bundle)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        self.manifest.validate()?;
        ensure!(
            self.modules.len() == self.manifest.modules.len()
                && self
                    .manifest
                    .modules
                    .iter()
                    .all(|n| self.modules.contains_key(n)),
            "package sources do not match the module declaration"
        );
        ensure!(
            self.bytes() <= SOURCE_LIMIT,
            "Lua package exceeds 64 KiB total source"
        );
        ensure!(
            text_source(&self.main) && self.modules.values().all(|s| text_source(s)),
            "Lua source must be nonempty UTF-8 text without BOM or NUL"
        );
        Ok(())
    }

    pub fn check_id(&self, id: &str) -> Result<()> {
        ensure!(
            self.manifest.id == id,
            "package manifest id does not match requested plugin id"
        );
        Ok(())
    }

    fn bytes(&self) -> usize {
        self.main.len() + self.modules.values().map(String::len).sum::<usize>()
    }

    pub(crate) fn version(&self) -> &str {
        &self.manifest.version
    }

    pub(crate) fn id(&self) -> &str {
        &self.manifest.id
    }

    pub(crate) fn dependencies(&self) -> &dtnext_plugins::repository::Dependencies {
        &self.manifest.dependencies
    }

    pub(crate) fn digest(&self) -> Result<String> {
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(self)?)))
    }

    pub fn info(&self) -> Result<serde_json::Value> {
        Ok(serde_json::json!({
            "format": self.manifest.format, "id": self.manifest.id, "version": self.manifest.version,
            "access": self.manifest.access,
            "modules": self.manifest.modules, "dependencies":self.manifest.dependencies, "sourceBytes": self.bytes(), "sha256": self.digest()?
        }))
    }

    pub fn reload_call(&self, id: &str) -> Result<String> {
        self.validate()?;
        self.check_id(id)?;
        use super::catalog::quote;
        let mut modules = String::from("{");
        for (name, code) in &self.modules {
            use std::fmt::Write;
            write!(modules, "[{}]={},", quote(name), quote(code))?;
        }
        modules.push('}');
        let mut dependencies = String::from("{");
        for (name, version) in self.dependencies() {
            use std::fmt::Write;
            write!(dependencies, "[{}]={},", quote(name), quote(version))?;
        }
        dependencies.push('}');
        let access = match &self.manifest.access {
            Some(info) => format!(
                "{{compatibility={},reads={},writes={}}}",
                quote(&info.compatibility),
                quote(&info.reads),
                quote(&info.writes)
            ),
            None => "nil".to_owned(),
        };
        Ok(format!(
            "assert(DTNEXT_MANAGER_READY==1, '插件管理器尚未就绪'); local m=assert(DTNEXT_MANAGER); local ok,err=m:ReloadLocalPackage({},{},{},{},{},{},{}); assert(ok,err); return 'plugin action completed'",
            quote(id),
            quote(&self.manifest.version),
            quote(&self.digest()?),
            quote(&self.main),
            modules,
            dependencies,
            access
        ))
    }
}

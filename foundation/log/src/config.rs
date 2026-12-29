use serde::Deserialize;
use std::{io, path::PathBuf};

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Console {
    #[default]
    Stderr,
    Off,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub filter: String,
    pub format: Format,
    pub console: Console,
    pub ansi: Color,
    pub file: Option<PathBuf>,
    pub rotate_bytes: u64,
    pub keep_files: usize,
    pub queue_capacity: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            filter: "info".into(),
            format: Format::Text,
            console: Console::Stderr,
            ansi: Color::Auto,
            file: None,
            rotate_bytes: 10 * 1024 * 1024,
            keep_files: 5,
            queue_capacity: 1024,
        }
    }
}

impl Config {
    /// Environment overrides are explicit and also work for the CLI tools.
    pub fn with_env(mut self) -> io::Result<Self> {
        if let Some(filter) = std::env::var_os("DTNEXT_LOG_FILTER")
            .or_else(|| std::env::var_os("RUST_LOG"))
        {
            self.filter = filter.to_str().ok_or_else(|| invalid("log filter must be UTF-8"))?.into();
        }
        if let Some(format) = std::env::var_os("DTNEXT_LOG_FORMAT") {
            self.format = match format.to_str() {
                Some("text") => Format::Text,
                Some("json") => Format::Json,
                _ => return Err(invalid("DTNEXT_LOG_FORMAT must be text or json")),
            };
        }
        if let Some(file) = std::env::var_os("DTNEXT_LOG_FILE") {
            if file.is_empty() {
                return Err(invalid("DTNEXT_LOG_FILE must not be empty"));
            }
            self.file = Some(file.into());
        }
        Ok(self)
    }

    pub fn validate(&self) -> io::Result<()> {
        if !(1..=65_536).contains(&self.queue_capacity) {
            return Err(invalid("log queue_capacity must be 1..=65536"));
        }
        if !(1..=100).contains(&self.keep_files) {
            return Err(invalid("log keep_files must be 1..=100"));
        }
        if self.rotate_bytes < 64 * 1024 {
            return Err(invalid("log rotate_bytes must be at least 65536"));
        }
        if self.file.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
            return Err(invalid("log file must not be empty"));
        }
        Ok(())
    }
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
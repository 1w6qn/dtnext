//! A witness-free continuation journal. It cannot authenticate past coverage.
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use anyhow::{ensure, Context, Result};
use serde::Deserialize;

use super::Frontier;

const HEADER: &[u8] = b"dtnext/base-plan/exploration-journal/v1\n";
const LIMIT: u64 = 32 * 1024 * 1024;

pub(super) struct Journal(File);

#[derive(Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Entry {
    Pending(Frontier),
    Exhausted { binding: String, unpruned: bool },
}

fn last_complete(bytes: &[u8]) -> Result<Option<Entry>> {
    let message = "not a DTNext exploration journal";
    let mut parts = bytes.splitn(2, |&b| b == b'\n');
    let tag = parts.next().context(message)?;
    let body = parts.next().context(message)?;
    ensure!(tag.strip_suffix(b"\r").unwrap_or(tag) == &HEADER[..HEADER.len() - 1], "{message}");
    // A process interrupted during append may leave an unterminated JSON
    // line. Subsequent records start on a new line; corrupt records never
    // give coverage credit, and the preceding valid cursor remains usable.
    Ok(body.split_inclusive(|&b| b == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .filter_map(|line| serde_json::from_slice::<Entry>(line).ok())
        .last())
}

impl Journal {
    pub(super) fn open(path: &Path) -> Result<(Self, Option<Entry>)> {
        let mut file = OpenOptions::new().read(true).append(true).create(true).open(path)
            .with_context(|| format!("open exploration journal {}", path.display()))?;
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() <= LIMIT, "exploration journal must be a regular file of at most 32 MiB");
        if meta.len() == 0 {
            file.write_all(HEADER)?;
            file.sync_data()?;
            return Ok((Self(file), None));
        }
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0))?;
        (&mut file).take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, "exploration journal exceeds 32 MiB");
        let saved = last_complete(&bytes)?;
        Ok((Self(file), saved))
    }

    pub(super) fn append_pending(&mut self, frontier: &Frontier) -> Result<()> {
        self.append(serde_json::json!({"kind":"pending","data":frontier}))
    }

    pub(super) fn append_exhausted(&mut self, binding: &str, unpruned: bool) -> Result<()> {
        self.append(serde_json::json!({
            "kind":"exhausted","data":{"binding":binding,"unpruned":unpruned}
        }))
    }

    fn append(&mut self, value: serde_json::Value) -> Result<()> {
        let json = serde_json::to_vec(&value)?;
        let mut row = Vec::with_capacity(json.len() + 2);
        row.push(b'\n');
        row.extend(json);
        row.push(b'\n');
        ensure!(
            self.0.metadata()?.len().saturating_add(row.len() as u64) <= LIMIT,
            "exploration journal is full; retain the latest complete record",
        );
        self.0.write_all(&row)?;
        self.0.sync_data()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(binding: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "kind":"pending","data":{
                "version":4, "unpruned":false, "binding":binding,
                "path":[], "cursors":[{"digits":[0,0], "done":false}]
            }
        })).unwrap()
    }

    #[test]
    fn journal_ignores_torn_records_without_touching_foreign_files() {
        let mut bytes = HEADER.to_vec();
        assert!(last_complete(&bytes).unwrap().is_none());
        bytes.extend(record("first"));
        bytes.push(b'\n');
        bytes.extend(b"{\"version\":");
        assert!(matches!(last_complete(&bytes).unwrap(), Some(Entry::Pending(p)) if p.binding == "first"));
        bytes.push(b'\n');
        bytes.extend(record("second"));
        bytes.push(b'\n');
        bytes.extend(record("unterminated"));
        assert!(matches!(last_complete(&bytes).unwrap(), Some(Entry::Pending(p)) if p.binding == "second"));
        bytes.extend(b"\n{\"kind\":\"exhausted\",\"data\":{\"binding\":\"second\",\"unpruned\":false}}\n");
        assert!(matches!(last_complete(&bytes).unwrap(), Some(Entry::Exhausted { binding, unpruned:false }) if binding == "second"));
        assert!(last_complete(b"{\"player\":{}}\n").is_err());
        let mut crlf = HEADER[..HEADER.len() - 1].to_vec();
        crlf.extend(b"\r\n");
        crlf.extend(record("windows"));
        crlf.extend(b"\r\n");
        assert!(matches!(last_complete(&crlf).unwrap(), Some(Entry::Pending(p)) if p.binding == "windows"));
    }
}
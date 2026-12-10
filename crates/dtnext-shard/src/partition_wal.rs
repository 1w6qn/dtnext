use anyhow::{ensure, Context, Result};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::io::{self, Write};

const MAX_EDITS: usize = 128;
const MAX_DEPTH: usize = 24;
const MIN_FULL_BYTES: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    version: u8,
    operation: u16,
    patches: Vec<PartitionPatch>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartitionPatch {
    key: String,
    base: Option<String>,
    edits: Vec<Edit>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Edit {
    Set { path: Vec<String>, value: Value },
    Remove { path: Vec<String> },
}

pub(super) fn encode_if_smaller(
    operation: u16,
    current: &mut PlayerState,
    changed: &Map<String, Value>,
    full_len: usize,
) -> Result<Option<Vec<u8>>> {
    if full_len < MIN_FULL_BYTES {
        return Ok(None);
    }
    let mut patches = Vec::with_capacity(changed.len());
    let mut remaining = MAX_EDITS;
    for (key, after) in changed {
        let before = current.get(&[key]);
        let mut edits = Vec::new();
        if !collect(
            before.as_ref(),
            after,
            &mut Vec::new(),
            &mut edits,
            &mut remaining,
        ) {
            return Ok(None);
        }
        let base = before.as_ref().map(fingerprint).transpose()?;
        patches.push(PartitionPatch {
            key: key.clone(),
            base,
            edits,
        });
    }
    let bytes = serde_json::to_vec(&Receipt {
        version: 1,
        operation,
        patches,
    })?;
    Ok((bytes.len() <= full_len / 3).then_some(bytes))
}

fn collect(
    before: Option<&Value>,
    after: &Value,
    path: &mut Vec<String>,
    edits: &mut Vec<Edit>,
    remaining: &mut usize,
) -> bool {
    if before == Some(after) {
        return true;
    }
    if let Some((before, after)) = before
        .and_then(Value::as_object)
        .zip(after.as_object())
        .filter(|_| path.len() < MAX_DEPTH)
    {
        for key in before.keys().filter(|key| !after.contains_key(*key)) {
            if *remaining == 0 {
                return false;
            }
            *remaining -= 1;
            path.push(key.clone());
            edits.push(Edit::Remove { path: path.clone() });
            path.pop();
        }
        for (key, value) in after {
            path.push(key.clone());
            if !collect(before.get(key), value, path, edits, remaining) {
                return false;
            }
            path.pop();
        }
    } else {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        edits.push(Edit::Set {
            path: path.clone(),
            value: after.clone(),
        });
    }
    true
}

struct DigestWriter(Sha256);
impl Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fingerprint(value: &Value) -> Result<String> {
    let mut hash = DigestWriter(Sha256::new());
    serde_json::to_writer(&mut hash, value)?;
    Ok(format!("{:x}", hash.0.finalize()))
}

pub(super) fn decode(bytes: &[u8]) -> Result<Receipt> {
    let receipt: Receipt = dtnext_json::from_slice(bytes).context("invalid sparse WAL commit")?;
    ensure!(
        receipt.version == 1,
        "unsupported sparse WAL commit version"
    );
    ensure!(!receipt.patches.is_empty(), "empty sparse WAL commit");
    let mut keys = std::collections::BTreeSet::new();
    let mut remaining = MAX_EDITS;
    for part in &receipt.patches {
        ensure!(
            !part.key.is_empty() && keys.insert(&part.key),
            "duplicate or empty WAL partition"
        );
        ensure!(!part.edits.is_empty(), "empty WAL partition patch");
        remaining = remaining
            .checked_sub(part.edits.len())
            .context("too many WAL edits")?;
        for edit in &part.edits {
            let path = match edit {
                Edit::Set { path, .. } => path,
                Edit::Remove { path } => {
                    ensure!(!path.is_empty(), "WAL cannot remove a whole partition");
                    path
                }
            };
            ensure!(path.len() <= MAX_DEPTH, "WAL patch path too deep");
        }
    }
    Ok(receipt)
}

pub(super) fn replay(state: &mut PlayerState, receipt: Receipt) -> Result<()> {
    let mut staged = state.fork();
    for part in receipt.patches {
        let before = staged.get(&[&part.key]);
        let actual = before.as_ref().map(fingerprint).transpose()?;
        ensure!(
            actual == part.base,
            "sparse WAL base mismatch for partition {}",
            part.key
        );
        let mut value = before.unwrap_or(Value::Null);
        for edit in part.edits {
            match edit {
                Edit::Set { path, value: new } => {
                    if let Some((key, parent)) = path.split_last() {
                        object_at(&mut value, parent)?.insert(key.clone(), new);
                    } else {
                        value = new;
                    }
                }
                Edit::Remove { path } => {
                    let (key, parent) = path.split_last().context("empty WAL removal")?;
                    ensure!(
                        object_at(&mut value, parent)?.remove(key).is_some(),
                        "WAL removal key missing"
                    );
                }
            }
        }
        staged.set_value(&[&part.key], value)?;
    }
    *state = staged;
    Ok(())
}

fn object_at<'a>(mut value: &'a mut Value, path: &[String]) -> Result<&'a mut Map<String, Value>> {
    for segment in path {
        value = value
            .as_object_mut()
            .and_then(|obj| obj.get_mut(segment))
            .context("WAL patch parent missing")?;
    }
    value
        .as_object_mut()
        .context("WAL patch parent is not an object")
}

mod build;
mod index;
mod verify;

pub(crate) use build::{build, build_from_bundles};
pub(crate) use index::{index_package, rebuild_indexes};
pub(crate) use verify::{VerifyOptions, verify, verify_with};

use anyhow::{Context, Result};

fn validate_fbo(bytes: &[u8]) -> Result<()> {
    dtnext_data::fbo::root_table(bytes).context("invalid FBO root or vtable")?;
    Ok(())
}

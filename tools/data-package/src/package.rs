mod build;
mod index;
mod verify;

pub(crate) use build::build;
pub(crate) use index::index_package;
pub(crate) use verify::verify;

use anyhow::{Context, Result};

fn validate_fbo(bytes: &[u8]) -> Result<()> {
    dtnext_data::fbo::root_table(bytes).context("invalid FBO root or vtable")?;
    Ok(())
}

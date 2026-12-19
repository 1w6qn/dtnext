use anyhow::ensure;
use dtnext_rules::construction::{
    prepare_managed_base_office_and_meeting, ManagedBasePreviewSource,
};
use sha2::{Digest, Sha256};

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    /// Internal startup request. The launcher authenticates the selected
    /// managed slot and verifies cold-backup consent before dispatch.
    pub(crate) fn control_prepare_managed_base(
        &mut self,
        uid: &str,
        now: i64,
        expected_storage_sha256: [u8; 32],
        expected_content_hash: &str,
        office_slot: Option<&str>,
    ) -> anyhow::Result<bool> {
        ensure!(
            !uid.is_empty() && uid.len() <= 64 && !uid.chars().any(char::is_control),
            "invalid managed base player identifier"
        );
        ensure!(self.store.is_some(), "managed base setup requires a persistent store");
        ensure!(
            expected_content_hash.len() == 64
                && expected_content_hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid managed base resource hash"
        );
        ensure!(self.known_player(uid)?, "managed base setup requires an existing player");

        self.commit_user_request_checked(uid, now, persist::OP_MANAGED_BASE_PREPARE, |staged, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("managed base resources unavailable"))?;
            if package.content_hash != expected_content_hash {
                return Err(ShardError::unavailable("managed base resource changed; prepare a new preview"));
            }
            let original = staged.player.storage_bytes();
            let actual: [u8; 32] = Sha256::digest(&original).into();
            if actual != expected_storage_sha256 {
                return Err(ShardError::unavailable("managed base save changed; prepare a new preview"));
            }

            let (report, candidate) = prepare_managed_base_office_and_meeting(
                &staged.player, package,
                ManagedBasePreviewSource::VerifiedLauncherSelection { package_hash: expected_content_hash },
                office_slot, now,
            )?;
            if let Some(blocker) = report.blocker {
                return Err(ShardError::unavailable(blocker));
            }
            if let Some(mut candidate) = candidate {
                if candidate.storage_bytes() != original {
                    staged.player = candidate;
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .map_err(|err| anyhow::anyhow!("managed base setup rejected ({}): {}", err.status, String::from_utf8_lossy(&err.body)))
    }
}
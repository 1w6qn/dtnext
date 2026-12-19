use super::*;
use dtnext_config::{Config, ShardDatabase};
use dtnext_data::{Package, resources::OpenedRelease};
use dtnext_rules::construction::{
    ManagedBasePreview, ManagedBasePreviewSource, prepare_managed_base_office_and_meeting,
    prepare_managed_full_base, preview_managed_base_office_and_meeting, preview_managed_full_base,
};
use dtnext_shard::{ControlRequest, PlayerSeed, ShardOptions, ShardRouter};
use std::sync::Arc;

/// Only the actual desktop catalog can identify a managed local template. Neither
/// its display name nor a request flag is sufficient; imported and trial saves
/// are deliberately excluded.
fn selected_local_maxed(catalog: &Value, slot: &str) -> bool {
    if catalog["selected"] != slot || !catalog["revision"].is_u64() {
        return false;
    }
    let Some(rows) = catalog["slots"].as_array().filter(|r| r.len() <= 128) else {
        return false;
    };
    let mut matches = rows.iter().filter(|row| row["id"] == slot);
    let Some(row) = matches.next() else {
        return false;
    };
    let absent_or_empty = |name: &str| {
        row.get(name)
            .is_none_or(|value| value.as_object().is_some_and(|obj| obj.is_empty()))
    };
    matches.next().is_none()
        && row["template"] == "maxed"
        && row.get("removed").is_none_or(|value| value == false)
        && row["trial"].is_null()
        && absent_or_empty("official_origins")
        && absent_or_empty("imported")
}

fn desktop_roots<'a>(work: &'a Path, slot: &str) -> Result<(&'a Path, &'a Path)> {
    ensure!(
        named_slot(slot) || slot == "maxed",
        "Invalid managed slot name"
    );
    let native = work.ancestors().nth(3).context("Missing desktop root")?;
    let repo = work.ancestors().nth(5).context("Missing workspace root")?;
    ensure!(
        work == repo.join("run/native-gpui/service/shared").join(slot)
            && native == repo.join("run/native-gpui"),
        "Only an existing local launcher slot can be used"
    );
    safe_dir(native)?;
    safe_dir(work)?;
    Ok((native, repo))
}

fn check_catalog(native: &Path, slot: &str) -> Result<()> {
    let catalog: Value =
        dtnext_json::from_slice(&payload(&native.join("save-library.json"), 128 * 1024)?)?;
    ensure!(
        selected_local_maxed(&catalog, slot),
        "Current slot is not a selected, local managed full-config save"
    );
    Ok(())
}

struct CommittedBase {
    sequence: u64,
    checksum: String,
    release: String,
    package: Package,
    state: PlayerState,
}

impl CommittedBase {
    fn load(work: &Path, repo: &Path) -> Result<Self> {
        let (sequence, raw) =
            player(&work.join(MAXED_DB))?.context("Missing last committed local save")?;
        let stamp: Value = dtnext_json::from_slice(&payload(&work.join(STAMP), 4096)?)?;
        let checksum = sha256(&raw);
        ensure!(
            stamp["schema"] == 1 && stamp["sequence"] == sequence && stamp["checksum"] == checksum,
            "Last clean shutdown identity does not match the committed save"
        );
        let release = stamp["release"]
            .as_str()
            .filter(|id| hex(id, 64))
            .context("Missing release for the committed save")?
            .to_owned();
        let package_hash = stamp["packageHash"]
            .as_str()
            .filter(|id| hex(id, 64))
            .context("Missing content package for the committed save")?;
        let resources = repo.join("data").join("resources");
        safe_dir(&resources)?;
        safe_dir(&resources.join("releases").join(&release))?;
        let package = OpenedRelease::open(&resources, &release)?
            .package
            .filter(|p| p.content_hash == package_hash)
            .context("Installed content package does not exactly match the committed save")?;
        let state = PlayerState::from_save_shared(raw.into())?;
        Ok(Self {
            sequence,
            checksum,
            release,
            package,
            state,
        })
    }

    fn report(&self, office: Option<&str>, checked_at: i64) -> Result<ManagedBasePreview> {
        Ok(preview_managed_base_office_and_meeting(
            &self.state,
            &self.package,
            ManagedBasePreviewSource::VerifiedLauncherSelection {
                package_hash: &self.package.content_hash,
            },
            office,
            checked_at,
        )?)
    }

    fn token(&self) -> String {
        format!("{}:{}", self.sequence, self.checksum)
    }
}

fn checked_time() -> Result<i64> {
    i64::try_from(now()?.as_secs()).context("Invalid managed base operation time")
}

fn projection(base: &CommittedBase, checked_at: i64, report: &ManagedBasePreview) -> Value {
    let steps = report.steps.iter().map(|step| {
        let items = step.ordinary_cost.items.iter().map(|item| {
            json!({"id":item.id,"type":item.ty,"count":item.count})
        }).collect::<Vec<_>>();
        json!({"room":step.room,"slot":step.slot,"targetLevel":step.target_level,
            "ordinaryCost":{"items":items,"labor":step.ordinary_cost.labor,"time":step.ordinary_cost.time}})
    }).collect::<Vec<_>>();
    json!({"snapshotSequence":base.sequence,"applyToken":base.token(),
        "release":base.release,"package":base.package.content_hash,
        "previewAt":checked_at,"officeSlotChoices":report.office_slot_choices,
        "currentFreePower":report.current_free_power,"finalFreePower":report.final_free_power,
        "blocker":report.blocker,"validatedSteps":report.validated_steps,"steps":steps,"applied":false})
}

fn office_request(args: &Value) -> Result<Option<&str>> {
    match args.get("officeSlot") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => Ok(Some(
            value
                .as_str()
                .filter(|value| {
                    value.strip_prefix("slot_").is_some_and(|n| {
                        !n.is_empty() && n.len() <= 8 && n.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                .context("Invalid office slot for base preview")?,
        )),
    }
}

fn with_committed_preview(
    work: &Path,
    slot: &str,
    plan: impl FnOnce(CommittedBase, i64) -> Result<Value>,
) -> Result<Value> {
    let (native, repo) = desktop_roots(work, slot)?;
    {
        let _catalog = lease(native, "save-library.lock")?;
        check_catalog(native, slot)?;
    }
    let _window = lease(work, "launcher.lock")?;
    let _host = lease(work, "host.lock")?;
    let catalog = lease(native, "save-library.lock")?;
    check_catalog(native, slot)?;
    let base = CommittedBase::load(work, repo)?;
    drop(catalog);
    plan(base, checked_time()?)
}

pub(super) fn preview(work: &Path, slot: &str, args: &Value) -> Result<Value> {
    with_committed_preview(work, slot, |base, checked_at| {
        let office = office_request(args)?;
        let mut output = projection(&base, checked_at, &base.report(office, checked_at)?);
        if office.is_some() {
            output["applyToken"] = Value::Null;
        }
        Ok(output)
    })
}

pub(super) fn preview_full(work: &Path, slot: &str) -> Result<Value> {
    with_committed_preview(work, slot, |base, checked_at| {
        let report = preview_managed_full_base(
            &base.state,
            &base.package,
            ManagedBasePreviewSource::VerifiedLauncherSelection {
                package_hash: &base.package.content_hash,
            },
            checked_at,
        )?;
        Ok(
            json!({"snapshotSequence":base.sequence,"release":base.release,
            "package":base.package.content_hash,"previewAt":checked_at,
            "readOnly":true,"applyToken":base.token(),"fullLayout":report}),
        )
    })
}

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Prerequisites,
    FullLayout { enroll_legacy: bool },
}

/// Use only the actual selected launcher slot and its normal shared single-player
/// store. This path never starts any network listener, auth, payment, template
/// bootstrap, or configuration import.
pub(crate) async fn apply(
    slot: &str,
    config: &Path,
    release: &str,
    expected: &str,
    scope: Scope,
) -> Result<()> {
    ensure!(
        expected
            .split_once(':')
            .is_some_and(|(seq, hash)| { seq.parse::<u64>().is_ok() && hex(hash, 64) }),
        "Use the current committed preview token (sequence:checksum)"
    );
    let work = std::env::current_dir()?.canonicalize()?;
    let (native, repo) = desktop_roots(&work, slot)?;
    let _window = lease(&work, "launcher.lock")?;
    let host = crate::launcher_host::Host::start(slot, config, release)?;
    let _catalog = lease(native, "save-library.lock")?;
    check_catalog(native, slot)?;
    let cfg_path = config.canonicalize()?;
    let cfg = Config::from_toml(std::str::from_utf8(&payload(&cfg_path, 65536)?)?)?;
    let accounts = work.join("accounts");
    let store = accounts.join("players");
    let shard = store.join("shard-0");
    for path in [&accounts, &store, &shard] {
        safe_dir(path)?;
    }
    ensure!(
        cfg.auth_mode == "single"
            && cfg.server_uid == "1"
            && cfg.user_accounts.is_none()
            && cfg.shards == 1
            && cfg.version_test_account_shared
            && cfg
                .version_test_account_dir
                .as_ref()
                .map(|p| p.canonicalize())
                .transpose()?
                .as_ref()
                == Some(&accounts)
            && cfg
                .listen
                .parse::<std::net::SocketAddr>()?
                .ip()
                .is_loopback()
            && cfg.seed_save.is_none()
            && cfg.package.is_none()
            && cfg.custom_content_path.is_none()
            && cfg.frozen_time.is_none()
            && cfg.storage.shard_database == ShardDatabase::Redb
            && cfg.external_pay.is_none()
            && !cfg.shop_free_cash_purchase,
        "Managed base application requires the exact local single-player launcher configuration"
    );
    let base = CommittedBase::load(&work, repo)?;
    ensure!(
        base.release == release && base.token() == expected,
        "Committed save or content changed; preview the latest stopped save"
    );
    let checked_at = checked_time()?;
    let source = ManagedBasePreviewSource::VerifiedLauncherSelection {
        package_hash: &base.package.content_hash,
    };
    let (mut response, mut predicted, blocked) = match scope {
        Scope::Prerequisites => {
            let (plan, candidate) = prepare_managed_base_office_and_meeting(
                &base.state, &base.package, source, None, checked_at,
            )?;
            (projection(&base, checked_at, &plan), candidate, plan.blocker.is_some())
        }
        Scope::FullLayout { enroll_legacy } => {
            let (report, mut candidate) = prepare_managed_full_base(
                &base.state, &base.package, source, checked_at,
            )?;
            let status = report["candidateStatus"].as_str();
            let blocked = !matches!(status, Some("ready" | "partial" | "already_ready"));
            if !blocked && enroll_legacy {
                let mut state = candidate.take().unwrap_or_else(|| base.state.fork());
                let changed = dtnext_rules::mark_verified_local_sandbox(&mut state)?;
                if changed || status != Some("already_ready") {
                    candidate = Some(state);
                }
            }
            let output = json!({"snapshotSequence":base.sequence,
                "release":base.release,"package":base.package.content_hash,
                "previewAt":checked_at,"fullLayout":report,"applied":false});
            (output, candidate, blocked)
        }
    };
    if blocked || predicted.is_none() {
        response["outcome"] = json!(if blocked { "blocked" } else { "already-ready" });
        host.record("stopped.json")?;
        println!("{response}");
        return Ok(());
    }

    // Any unsnapshotted log is inconsistent with an offline apply token. Do not
    // let the router change checkpoint files while merely rejecting a stale preview.
    for entry in fs::read_dir(&shard)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("wal-") && n.ends_with(".log"))
        {
            same_file(&entry.path())?;
            ensure!(
                entry.metadata()?.len() == 0,
                "Uncommitted WAL present; complete a clean desktop shutdown first"
            );
        }
    }
    ensure!(
        ShardRouter::resolve_shards(Some(&store), 1)? == 1,
        "Not a single-shard desktop save"
    );
    let mut digest = [0u8; 32];
    for (i, b) in digest.iter_mut().enumerate() {
        *b = u8::from_str_radix(&base.checksum[2 * i..2 * i + 2], 16)?;
    }
    let predicted = predicted.as_mut().context("Managed base candidate unexpectedly missing")?;
    let expected_state: Value = dtnext_json::from_slice(&predicted.storage_bytes())?;
    let backup = write_backup(&work, &work.join(MAXED_DB))?;
    response["backup"] = backup["id"].clone();
    let expected_content_hash = base.package.content_hash.clone();
    let router = ShardRouter::spawn(
        1,
        PlayerSeed::Minimal,
        ShardOptions {
            log_dir: Some(store),
            cache_mib: cfg.storage.shard_cache_mib,
            require_storage_on_start: true,
            shard_database: ShardDatabase::Redb,
            package: Some(Arc::new(base.package)),
            snapshot_interval_ms: 0,
            ..ShardOptions::default()
        },
    )
    .context("Open verified existing desktop shard for base application")?;
    let (reply, answer) = tokio::sync::oneshot::channel();
    let operation = match scope {
        Scope::Prerequisites => ControlRequest::PrepareManagedBaseOfficeMeeting {
            uid: "1".into(),
            now: checked_at,
            expected_storage_sha256: digest,
            expected_content_hash: expected_content_hash.clone(),
            office_slot: None,
            reply,
        },
        Scope::FullLayout { enroll_legacy } => ControlRequest::PrepareManagedFullBase {
            uid: "1".into(),
            now: checked_at,
            expected_storage_sha256: digest,
            expected_content_hash: expected_content_hash.clone(),
            mark_local_sandbox: enroll_legacy,
            reply,
        },
    };
    let request = router
        .control_router()
        .handle_for("1")
        .try_send(operation)
        .map_err(anyhow::Error::msg);
    let outcome = match request {
        Ok(()) => answer
            .await
            .context("Missing managed base application acknowledgment")
            .and_then(|result| result),
        Err(error) => Err(error),
    };
    let shut = tokio::task::spawn_blocking(move || router.shutdown())
        .await
        .context("Managed base service shutdown task failed; do not retry before previewing")?;
    shut.context("Managed base transaction may be committed; verify stopped save before retrying")?;
    let applied = outcome.context(
        "Managed base application did not receive a confirmed result; do not retry blindly",
    )?;
    let (saved_sequence, saved) =
        player(&work.join(MAXED_DB))?.context("Missing stopped checkpoint; do not retry")?;
    ensure!(
        applied
            && Some(saved_sequence) == base.sequence.checked_add(1)
            && dtnext_json::from_slice::<Value>(&saved)? == expected_state,
        "Managed base application checkpoint disagrees with the control receipt; do not retry"
    );
    stamp(&work, true, release, &expected_content_hash)
        .context("Changes may be durable; final stopped save identity missing, do not retry")?;
    host.record("stopped.json")?;
    response["applied"] = json!(applied);
    response["resultSequence"] = json!(saved_sequence);
    response["outcome"] = json!(if applied { "applied" } else { "already-ready" });
    println!("{response}");
    Ok(())
}

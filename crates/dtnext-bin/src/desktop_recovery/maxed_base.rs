use super::*;
use dtnext_data::resources::OpenedRelease;
use dtnext_rules::construction::{
    ManagedBasePreviewSource, preview_managed_base_office_and_meeting,
};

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

pub(super) fn preview(work: &Path, slot: &str, args: &Value) -> Result<Value> {
    let office = match args.get("officeSlot") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|value| {
                    value.strip_prefix("slot_").is_some_and(|n| {
                        !n.is_empty() && n.len() <= 8 && n.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                .context("Invalid office slot for base preview")?,
        ),
    };
    let native = work.ancestors().nth(3).context("Missing desktop root")?;
    let repo = work.ancestors().nth(5).context("Missing workspace root")?;
    ensure!(
        work == repo.join("run/native-gpui/service/shared").join(slot)
            && native == repo.join("run/native-gpui"),
        "Only an existing local launcher slot can be previewed"
    );
    safe_dir(native)?;
    safe_dir(work)?;
    {
        let _catalog_lock = lease(native, "save-library.lock")?;
        let catalog: Value =
            dtnext_json::from_slice(&payload(&native.join("save-library.json"), 128 * 1024)?)?;
        ensure!(
            selected_local_maxed(&catalog, slot),
            "Current slot is not a selected, local managed full-config save"
        );
    }
    // Do not open the snapshot before both existing desktop host leases are held.
    let _window = lease(work, "launcher.lock")?;
    let _host = lease(work, "host.lock")?;
    let _catalog_lock = lease(native, "save-library.lock")?;
    let catalog: Value =
        dtnext_json::from_slice(&payload(&native.join("save-library.json"), 128 * 1024)?)?;
    ensure!(
        selected_local_maxed(&catalog, slot),
        "Desktop slot selection changed"
    );
    let (seq, raw) = player(&work.join(MAXED_DB))?.context("Missing last committed local save")?;
    let stamp: Value = dtnext_json::from_slice(&payload(&work.join(STAMP), 4096)?)?;
    let checksum = sha256(&raw);
    ensure!(
        stamp["schema"] == 1 && stamp["sequence"] == seq && stamp["checksum"] == checksum,
        "Last clean shutdown identity does not match the committed save"
    );
    let release_id = stamp["release"]
        .as_str()
        .filter(|id| hex(id, 64))
        .context("Missing release for the committed save")?;
    let package_hash = stamp["packageHash"]
        .as_str()
        .filter(|id| hex(id, 64))
        .context("Missing content package for the committed save")?;
    drop(_catalog_lock);
    let resources = repo.join("data").join("resources");
    safe_dir(&resources)?;
    safe_dir(&resources.join("releases").join(release_id))?;
    let release = OpenedRelease::open(&resources, release_id)?;
    let package = release
        .package
        .filter(|p| p.content_hash == package_hash)
        .context("Installed content package does not exactly match the committed save")?;
    let state = PlayerState::from_save_shared(raw.into())?;
    let checked_at = i64::try_from(now()?.as_secs()).context("Invalid preview time")?;
    let report = preview_managed_base_office_and_meeting(
        &state,
        &package,
        ManagedBasePreviewSource::VerifiedLauncherSelection { package_hash },
        office,
        checked_at,
    )?;
    let steps = report.steps.iter().map(|step| {
        let items = step.ordinary_cost.items.iter().map(|item| {
            json!({"id":item.id,"type":item.ty,"count":item.count})
        }).collect::<Vec<_>>();
        json!({"room":step.room,"slot":step.slot,"targetLevel":step.target_level,
            "ordinaryCost":{"items":items,"labor":step.ordinary_cost.labor,"time":step.ordinary_cost.time}})
    }).collect::<Vec<_>>();
    Ok(
        json!({"snapshotSequence":seq,"release":release_id,"package":package_hash,
        "previewAt":checked_at,"officeSlotChoices":report.office_slot_choices,
        "currentFreePower":report.current_free_power,"finalFreePower":report.final_free_power,
        "blocker":report.blocker,"validatedSteps":report.validated_steps,"steps":steps,"applied":false}),
    )
}

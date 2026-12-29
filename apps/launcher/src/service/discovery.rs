use std::{
    fs::File,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{Management, Service};
use crate::{job, native::os};

#[derive(Deserialize, Serialize)]
pub(crate) struct Listener {
    pub pid: u32,
    pub game: u16,
    pub manage: u16,
    pub slot: Option<String>,
    pub release: Option<String>,
    pub run: Option<String>,
}

pub fn discover(repo: &Path) -> Result<Vec<Service>> {
    if os::processes("dtnext").is_empty() {
        return Ok(Vec::new());
    }

    let listeners: Vec<Listener> = serde_json::from_value(job(repo, "server-discover", &[])?)?;
    let mut services = Vec::new();
    for listener in listeners {
        if let Some(service) = listener.resolve(repo)? {
            services.push(service);
        }
    }
    services.sort_by_key(|s| (!s.managed(), s.game));
    Ok(services)
}

impl Listener {
    fn resolve(self, repo: &Path) -> Result<Option<Service>> {
        let mut service = Service {
            pid: self.pid,
            game: self.game,
            manage: self.manage,
            slot: self.slot.unwrap_or_default(),
            release: self.release.unwrap_or_default(),
            log: PathBuf::new(),
            management: None,
        };
        if let Some(run) = self.run {
            let dir = repo.join("run/native-gpui/reports").join(run);
            if os::plain(&dir.join("provisional-import")) {
                return Ok(None);
            }
            let work = repo
                .join("run/native-gpui/service/shared")
                .join(&service.slot);
            service.log = dir.join("service.log");
            let lease = work.join("launcher.lock");
            if os::plain(&work)
                && (!lease.try_exists()? || File::open(lease).is_ok())
                && service.receipt().is_ok()
            {
                service.management = Some(Management::new(work, None));
            }
        }
        Ok(Some(service))
    }
}

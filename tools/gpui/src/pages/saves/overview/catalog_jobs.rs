//! Identifies asynchronous save-display catalog reads. The same package may be requested twice.
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub release: String,
    pub package: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ticket {
    pub source: Source,
    epoch: u64,
}

#[derive(Default)]
pub(super) struct CatalogJobs {
    epoch: u64,
    current: Option<Ticket>,
    loaded: bool,
}

impl CatalogJobs {
    pub fn begin(&mut self, source: Source, refresh: bool) -> Option<Ticket> {
        if !refresh && self.current.as_ref().is_some_and(|i| i.source == source) {
            return None;
        }
        self.epoch = self.epoch.wrapping_add(1);
        let ticket = Ticket {
            source,
            epoch: self.epoch,
        };
        self.current = Some(ticket.clone());
        self.loaded = false;
        Some(ticket)
    }

    pub fn clear(&mut self) -> bool {
        self.loaded = false;
        self.current.take().is_some()
    }

    pub fn finish(&mut self, ticket: &Ticket, desired: Option<&Source>, success: bool) -> bool {
        if self.current.as_ref() != Some(ticket) || desired != Some(&ticket.source) || self.loaded {
            return false;
        }
        self.loaded = success;
        if !success {
            self.current = None;
        }
        true
    }

    pub fn loaded_for(&self, source: &Source) -> bool {
        self.loaded && self.current.as_ref().is_some_and(|i| &i.source == source)
    }
}

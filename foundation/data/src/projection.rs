use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

type Projection = Arc<dyn Any + Send + Sync>;
type Cell = Arc<OnceLock<Projection>>;

/// Package-local storage knows no game domain and retains no global package references.
#[derive(Default)]
pub(super) struct ProjectionCache {
    entries: RwLock<HashMap<TypeId, Cell>>,
}

impl ProjectionCache {
    pub(super) fn get_or_init<T: Send + Sync + 'static>(
        &self,
        build: impl FnOnce() -> T,
    ) -> Arc<T> {
        let key = TypeId::of::<T>();
        let existing = self.entries.read().unwrap().get(&key).cloned();
        let cell = existing.unwrap_or_else(|| {
            self.entries.write().unwrap().entry(key).or_default().clone()
        });
        // Release the directory lock before building: independent projections may
        // depend on one another, and different types must not serialize their scans.
        let value = cell.get_or_init(|| Arc::new(build())).clone();
        value.downcast::<T>().unwrap_or_else(|_| {
            unreachable!("projection TypeId and value type must agree")
        })
    }
}
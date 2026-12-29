use super::*;
use crate::resources::{ShardResources, ShardSettings};
use crate::runtime::{ShardInbox, ShardStartup};
use crate::storage::PreparedStore;
use dtnext_config::ShardDatabase;
use dtnext_store::PlayerBackend;
use std::path::Path;

const PLAYER_QUEUE_CAPACITY: usize = 1024;
const CONTROL_QUEUE_CAPACITY: usize = 32;

/// 所有分片完成只读预检后才能打开写连接。预检和打开共用后端及目录选择。
struct StorePlan<'a> {
    root: Option<&'a Path>,
    backend: PlayerBackend,
    cache_bytes: usize,
}

impl<'a> StorePlan<'a> {
    fn inspect(options: &'a ShardOptions, shards: usize) -> Result<Self> {
        let backend = match options.shard_database {
            ShardDatabase::Redb => PlayerBackend::Redb,
            ShardDatabase::Sqlite => PlayerBackend::Sqlite,
        };
        let root = options.log_dir.as_deref();
        let required = options.require_storage_on_start || backend == PlayerBackend::Sqlite;
        anyhow::ensure!(!required || root.is_some(), "durable shards need log_dir");
        let cache_mib = options
            .cache_mib
            .unwrap_or(if options.max_hot_players_per_shard == 0 {
                32
            } else {
                8
            });
        anyhow::ensure!((1..=1024).contains(&cache_mib), "invalid shard cache size");
        let plan = Self {
            root,
            backend,
            cache_bytes: cache_mib * 1024 * 1024,
        };
        for id in 0..shards {
            if let Some(dir) = plan.directory(id) {
                plan.validate(&dir, id, shards)?;
            }
        }
        Ok(plan)
    }

    fn directory(&self, id: usize) -> Option<PathBuf> {
        Some(self.root?.join(format!("shard-{id}")))
    }

    fn validate(&self, dir: &Path, id: usize, shards: usize) -> Result<()> {
        let check = |uid: &str| check_owner(uid, id, shards);
        self.backend.validate_directory(dir, &check)?;
        dtnext_store::wal::validate_directory_records(dir, |record| {
            check(record.uid)?;
            crate::storage::partitions::validate_record(record)
        })?;
        for name in ["snapshot.bin", "cold.log"] {
            let path = dir.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(_) => anyhow::bail!("unsupported legacy shard storage {}", path.display()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err).with_context(|| format!("inspect {}", path.display())),
            }
        }
        Ok(())
    }

    fn open(&self, shard_id: usize) -> Result<Option<PreparedStore>> {
        let Some(dir) = self.directory(shard_id) else {
            return Ok(None);
        };
        let db = self
            .backend
            .open_directory(&dir, self.cache_bytes)
            .with_context(|| format!("open {:?} shard database {}", self.backend, dir.display()))?;
        PreparedStore::scan(&dir, shard_id, db).map(Some)
    }
}

impl ShardRouter {
    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let requested = if options.log_dir.is_none() {
            shards.max(1)
        } else {
            shards
        };
        let layout = layout::Layout::inspect(options.log_dir.as_deref(), requested)?;
        let shards = layout.count;
        let plan = StorePlan::inspect(&options, shards)?;
        let resources = Arc::new(ShardResources::load(&options, shards)?);
        let prepared = (0..shards)
            .map(|id| {
                plan.open(id)
                    .with_context(|| format!("open shard storage {id}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let settings = ShardSettings::from(options);
        let social_directory = Arc::new(SocialDirectory::from_stores(&prepared)?);
        let stores = prepared
            .into_iter()
            .map(|store| store.map(PreparedStore::activate).transpose())
            .collect::<Result<Vec<_>>>()?;
        layout.publish()?;
        let mut handles = Vec::with_capacity(shards);
        let mut controls = Vec::with_capacity(shards);
        let mut inboxes = Vec::with_capacity(shards);
        let stopping = Arc::new(AtomicBool::new(false));
        for id in 0..shards {
            let (player, control, inbox) = channels(id, &stopping);
            handles.push(player);
            controls.push(control);
            inboxes.push(inbox);
        }
        let mut router = Self {
            autochess_edits: resources.autochess_edits.clone(),
            handles,
            controls: controls.into(),
            social_directory: Arc::clone(&social_directory),
            team_quest_ids: resources.team_quest_contents.keys().cloned().collect(),
            multiplay_v3_ids: resources
                .package
                .as_deref()
                .into_iter()
                .flat_map(dtnext_rules::multiplay_v3::activity_ids)
                .collect(),
            stopping,
            joins: Mutex::new(Vec::with_capacity(shards)),
        };
        let startup = ShardStartup {
            shards,
            seed,
            resources,
            settings,
            social_directory,
        };
        // 线程创建失败时 router 已经拥有所有发送端和已启动的线程，可由 Drop 收回。
        for (id, (inbox, store)) in inboxes.into_iter().zip(stores).enumerate() {
            let startup = startup.clone();
            let join = std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || startup.run(id, inbox, store))
                .with_context(|| format!("spawn shard {id}"))?;
            router
                .joins
                .get_mut()
                .expect("unpublished router")
                .push(join);
        }
        Ok(router)
    }
}

fn channels(id: usize, stopping: &Arc<AtomicBool>) -> (ShardHandle, ControlHandle, ShardInbox) {
    let (player_tx, players) = mpsc::channel(PLAYER_QUEUE_CAPACITY);
    let (control_tx, controls) = mpsc::channel(CONTROL_QUEUE_CAPACITY);
    (
        ShardHandle {
            id,
            tx: player_tx,
            stopping: Arc::clone(stopping),
        },
        ControlHandle {
            id,
            tx: control_tx,
            stopping: Arc::clone(stopping),
        },
        ShardInbox {
            players,
            controls,
            stopping: Arc::clone(stopping),
        },
    )
}

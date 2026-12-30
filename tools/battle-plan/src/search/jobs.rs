use super::*;

#[derive(clap::Args, Clone, Copy)]
pub struct Options {
    /// 每关候选上限，首个零漏敌解即停
    #[arg(
        long,
        default_value_t = Options::default().attempts,
        value_parser = clap::value_parser!(u32).range(1..=100_000)
    )]
    pub attempts: u32,
    /// 搜索种子，只控制候选生成顺序。局内随机使用 --battle-seed
    #[arg(long, default_value_t = 0)]
    pub seed: u64,
}

impl Options {
    fn validate(self) -> Result<()> {
        ensure!(
            (1..=100_000).contains(&self.attempts),
            "invalid_attempt_limit"
        );
        Ok(())
    }
}

pub struct Job {
    pub(super) prep: Arc<Prepared>,
    pub(super) obs: Observation,
    pub(super) world: World,
    pub(super) opts: Options,
}

impl Job {
    pub fn prepared(&self) -> &Arc<Prepared> {
        &self.prep
    }
    pub fn new(prep: Arc<Prepared>, obs: Observation, opts: Options, b: &Budget) -> Result<Self> {
        opts.validate()?;
        let world = World::observe(&prep.stage, &obs, b)?;
        Ok(Self {
            prep,
            obs,
            world,
            opts,
        })
    }
}

/// Caches only the validated prefix. Rewound or divergent inputs require full replay.
pub struct RollingInput {
    pub(super) prep: Arc<Prepared>,
    latest: Option<(Observation, World)>,
}

impl RollingInput {
    pub fn new(prep: Arc<Prepared>) -> Self {
        Self { prep, latest: None }
    }
    pub fn reset(&mut self) {
        self.latest = None
    }
    pub fn job(&mut self, obs: Observation, opts: Options, b: &Budget) -> Result<Job> {
        opts.validate()?;
        if b.should_stop() {
            bail!("interrupted")
        }
        let world = match &self.latest {
            Some((before, w)) => w.advance_observation(&self.prep.stage, before, &obs, b)?,
            None => World::observe(&self.prep.stage, &obs, b)?,
        };
        if b.should_stop() {
            bail!("interrupted")
        }
        self.latest = Some((obs.clone(), world.clone()));
        Ok(Job {
            prep: self.prep.clone(),
            obs,
            world,
            opts,
        })
    }
}

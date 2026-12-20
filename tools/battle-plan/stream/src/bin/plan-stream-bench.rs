//! Manual timing probe. The synthetic eight-byte objective isolates controller
//! cost; its quality or throughput says nothing about actual stage coverage.
#![forbid(unsafe_code)]

use std::error::Error;
use std::time::{Duration, Instant};

use dtnext_plan_stream::{Budget, Quality, Search, Step, Stop, Stream, Verdict, run};

#[derive(Clone, Copy)]
struct Input {
    seed: u64,
    saturated: bool,
}

struct Synthetic {
    input: Input,
    attempts: u64,
}

impl Synthetic {
    fn new(input: Input) -> Self {
        Self { input, attempts: 0 }
    }
}

impl Search for Synthetic {
    type Plan = (u64, u64);
    type Score = u32;

    fn step(&mut self, _: &Budget) -> Step<Self::Plan> {
        if !self.input.saturated && self.attempts == 64 {
            return Step::Exhausted;
        }
        self.attempts += 1;
        let proposal = self
            .input
            .seed
            .wrapping_add(self.attempts)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(17);
        Step::Candidate((self.input.seed, proposal))
    }

    fn verify(&self, &(seed, mask): &Self::Plan, _: &Budget) -> Verdict<u32> {
        if seed != self.input.seed || mask.count_ones() > 40 {
            return Verdict::Reject;
        }
        let target = seed.wrapping_mul(0xbf58_476d_1ce4_e5b9).to_le_bytes();
        let mut covered = 0;
        let mut missed = 0;
        for (capacity, demand) in mask.to_le_bytes().into_iter().zip(target) {
            let demand = demand >> 1;
            covered += u32::from(capacity.min(demand));
            missed += u32::from(demand.saturating_sub(capacity));
        }
        let score = covered * 64 + mask.count_zeros();
        if missed == 0 {
            Verdict::Complete(score)
        } else {
            Verdict::Partial(score)
        }
    }
}

#[derive(Default)]
struct Measurements {
    total: Vec<Duration>,
    first: Vec<Duration>,
    complete: usize,
    timed_out: usize,
    over: usize,
    max_over: Duration,
}

fn percentile(sorted: &[Duration], rank: usize) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[(sorted.len() * rank).div_ceil(100) - 1].as_secs_f64() * 1e6
}

impl Measurements {
    fn print(mut self, mode: &str) {
        self.first.sort_unstable();
        self.total.sort_unstable();
        let n = self.total.len();
        println!(
            "{mode},{n},{},{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{},{:.3},{:.2}",
            self.first.len(),
            self.complete,
            self.timed_out,
            percentile(&self.first, 50),
            percentile(&self.first, 99),
            percentile(&self.total, 50),
            percentile(&self.total, 95),
            percentile(&self.total, 99),
            percentile(&self.total, 100),
            self.over,
            100.0 * self.over as f64 / n as f64,
            self.max_over.as_secs_f64() * 1e6
        );
    }
}

fn measure(
    samples: usize,
    limit: Duration,
    reserve: Duration,
    saturated: bool,
    threaded: bool,
) -> Result<Measurements, Box<dyn Error>> {
    let stream = threaded
        .then(|| Stream::spawn_with_hint(|input, _, _| Synthetic::new(input)))
        .transpose()?;
    let mut times = Measurements::default();
    // The first stream sample includes dispatch to a fresh thread. Thread
    // creation itself is outside the timed region, as in a persistent session.
    for seed in 1..=samples as u64 {
        let input = Input { seed, saturated };
        let start = Instant::now();
        let end = start.checked_add(limit).ok_or("deadline out of range")?;
        let budget = Budget::until(end).with_reserve(reserve);
        let mut first = None;
        let (stop, quality) = if let Some(stream) = &stream {
            stream.submit(seed, input, budget)?;
            let mut cursor = None;
            let watchdog = end
                .checked_add(Duration::from_secs(2))
                .ok_or("watchdog out of range")?;
            loop {
                let snapshot = stream
                    .wait(cursor, Some(watchdog))
                    .ok_or("no terminal event")?;
                cursor = Some(snapshot.cursor);
                if let Some(ref verified) = snapshot.best {
                    if verified.plan.0 != seed || snapshot.revision != seed {
                        return Err("stale input published".into());
                    }
                    first.get_or_insert_with(|| start.elapsed());
                }
                if let Some(stop) = snapshot.stop {
                    break (stop, snapshot.best.map(|v| v.quality));
                }
            }
        } else {
            let result = run(&mut Synthetic::new(input), &budget, |_| {
                first.get_or_insert_with(|| start.elapsed());
            });
            (result.stop, result.best.map(|v| v.quality))
        };
        let elapsed = start.elapsed();
        if elapsed > limit {
            times.over += 1;
            times.max_over = times.max_over.max(elapsed - limit);
        }
        times.total.push(elapsed);
        times.first.extend(first);
        times.complete += usize::from(quality.is_some_and(Quality::is_complete));
        times.timed_out += usize::from(stop == Stop::Deadline);
    }
    if let Some(stream) = stream {
        stream.shutdown().map_err(|_| "search thread panicked")?;
    }
    Ok(times)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut samples = 1000usize;
    let mut budget_us = 1000u64;
    let mut reserve_us = None;
    let mut args = std::env::args().skip(1);
    while let Some(key) = args.next() {
        match key.as_str() {
            "--samples" => samples = args.next().ok_or("missing sample count")?.parse()?,
            "--budget-us" => budget_us = args.next().ok_or("missing budget")?.parse()?,
            "--reserve-us" => {
                reserve_us = Some(args.next().ok_or("missing reserve")?.parse::<u64>()?)
            }
            "--help" | "-h" => {
                println!("plan-stream-bench [--samples 1000] [--budget-us 1000] [--reserve-us 50]");
                println!(
                    "Synthetic only. All timings use caller wall time. 'finite' stops after 64 proposals; 'saturated' runs until cutoff."
                );
                return Ok(());
            }
            _ => return Err(format!("unknown option: {key}").into()),
        }
    }
    let reserve_us = reserve_us.unwrap_or((budget_us / 10).min(50));
    if samples == 0 || reserve_us > budget_us {
        return Err("samples must be positive and reserve must not exceed budget".into());
    }
    let limit = Duration::from_micros(budget_us);
    let reserve = Duration::from_micros(reserve_us);
    println!(
        "# synthetic only; caller latency incl. queue and wakeup; nearest-rank; budget_us={budget_us}; reserve_us={reserve_us}"
    );
    println!(
        "mode,n,verified,complete,deadline,first_p50_us,first_p99_us,p50_us,p95_us,p99_us,max_us,overruns,overrun_pct,max_overrun_us"
    );
    for (mode, saturated, threaded) in [
        ("finite-sync", false, false),
        ("finite-stream", false, true),
        ("saturated-sync", true, false),
        ("saturated-stream", true, true),
    ] {
        measure(samples, limit, reserve, saturated, threaded)?.print(mode);
    }
    Ok(())
}

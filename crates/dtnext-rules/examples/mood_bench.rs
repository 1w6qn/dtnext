// Temporary: measure changeScale recompute cost on the real save.
use std::time::Instant;

use dtnext_data::Package;
use dtnext_rules::recompute_char_scales;
use dtnext_state::PlayerState;

fn main() -> anyhow::Result<()> {
    let pkg = "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
    let save = "D:/develop/DoctorateTs/data/user/databases/1.json";
    let package = Package::open(pkg)?;
    let raw = std::fs::read_to_string(save)?;
    let mut state = PlayerState::from_save_str(&raw)?;
    let first = Instant::now();
    recompute_char_scales(&mut state, Some(&package))?;
    println!(
        "first (parses building+troop partitions): {:.3} ms",
        first.elapsed().as_secs_f64() * 1e3
    );
    let n = 200;
    let start = Instant::now();
    for _ in 0..n {
        recompute_char_scales(&mut state, Some(&package))?;
    }
    println!(
        "steady: {:.3} ms/op",
        start.elapsed().as_secs_f64() * 1e3 / n as f64
    );
    Ok(())
}

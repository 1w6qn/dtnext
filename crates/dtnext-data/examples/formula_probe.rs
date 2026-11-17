// Probe building_data room phases: electricity, build cost (items/labor/time) and unlock condition id.
// Used while implementing /building/buildRoom (docs/perf/2026-11-04-m2-building-sync.md, eighth slice).
use dtnext_data::Package;

fn main() -> anyhow::Result<()> {
    let pkg = std::env::args().nth(1).unwrap_or_else(|| {
        "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".to_string()
    });
    let p = Package::open(&pkg)?;
    for room in [
        "CONTROL",
        "POWER",
        "MANUFACTURE",
        "SHOP",
        "DORMITORY",
        "MEETING",
        "HIRE",
        "ELEVATOR",
        "CORRIDOR",
        "TRADING",
        "WORKSHOP",
        "TRAINING",
        "PRIVATE",
        "RECYCLE",
    ] {
        let Some(rec) = p.record("building_data", "Rooms", room) else {
            println!("{room}: missing");
            continue;
        };
        let Some(phases) = rec.list("Phases") else {
            continue;
        };
        let Some(ph) = phases.table(0) else { continue };
        let elec = ph.i64("Electricity").unwrap_or(0);
        let (labor, time, items) = match ph.table("BuildCost") {
            Some(c) => {
                let mut its = Vec::new();
                if let Some(l) = c.list("Items") {
                    for i in 0..l.len() {
                        if let Some(it) = l.table(i) {
                            its.push(format!(
                                "{}x{}:t{}",
                                it.str("Id").unwrap_or("?"),
                                it.i64("Count").unwrap_or(0),
                                it.i64("Type").unwrap_or(0)
                            ));
                        }
                    }
                }
                (
                    c.i64("Labor").unwrap_or(0),
                    c.i64("Time").unwrap_or(0),
                    its.join(","),
                )
            }
            None => (0, 0, String::new()),
        };
        println!(
            "{room}: phases={} elec={elec} labor={labor} time={time} items=[{items}] unlock={:?}",
            phases.len(),
            ph.str("UnlockCondId")
        );
    }
    Ok(())
}

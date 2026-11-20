use dtnext_rules::WorkshopProbContext;

fn count(ap_points: i64, threshold: i64, inclusive: bool) -> i64 {
    WorkshopProbContext {
        dorm_aps: vec![(ap_points * 360_000) as f64],
        dorm_names: Default::default(),
        resource_points: Default::default(),
        dorm_mood_threshold_inclusive: inclusive,
    }
    .dorm_low_mood(threshold)
}

fn report(label: &str, inclusive: bool, threshold: i64) {
    println!("{label} equal={} below={} above={}",
        count(threshold, threshold, inclusive),
        count(threshold - 1, threshold, inclusive),
        count(threshold + 1, threshold, inclusive));
}

fn main() {
    let threshold = 12;
    report("BASELINE", true, threshold);
    report("MODIFIED_OLD_WAL", false, threshold);
    report("MODIFIED_V26", true, threshold);
    report("ROLLBACK", true, threshold);
}

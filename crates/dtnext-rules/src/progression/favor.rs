use dtnext_data::{Package, Record};

pub const FAVOR_TABLE: &str = "favor_table";
pub const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";

fn frames(root: Option<Record<'_>>) -> impl Iterator<Item = Record<'_>> {
    root.and_then(|root| root.list("FavorFrames"))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)?.table("Data")))
}

fn max_favor(root: Option<Record<'_>>) -> i64 {
    root.and_then(|row| row.i64("MaxFavor"))
        .unwrap_or(crate::DEFAULT_MAX_FAVOR)
}

pub(super) fn percent(package: &Package, points: i64) -> i64 {
    let Some(root) = package.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    if points >= max_favor(Some(root)) {
        return 200;
    }
    frames(Some(root))
        .filter(|row| points >= row.i64("FavorPoint").unwrap_or(i64::MAX))
        .filter_map(|row| row.i64("Percent"))
        .last()
        .unwrap_or(0)
}

pub(super) fn points_for_percent(package: &Package, percent: i64) -> i64 {
    let root = package.root_record(FAVOR_TABLE, FAVOR_CLASS);
    match frames(root).find(|row| row.i64("Percent").unwrap_or(-1) >= percent) {
        Some(row) => row.i64("FavorPoint").unwrap_or(0),
        None => ((percent as f64 / 200.0) * max_favor(root) as f64).ceil() as i64,
    }
}

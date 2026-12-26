use super::{
    corpus::Corpus,
    native::{date, Edition, Item, Native},
    Report,
};

mod crisis;
mod event;
mod parse;

pub use crisis::generate as crisis;
pub use event::generate as event;

pub struct Group {
    pub name: String,
    pub rows: Vec<Offer>,
}

#[derive(Debug)]
pub struct Offer {
    pub it: Item,
    pub count: i64,
    pub avail: i64,
    pub price: i64,
    pub step: Option<i64>,
}

struct Sheet {
    currency: String,
    title: String,
    groups: Vec<Group>,
    bad: Vec<String>,
}

impl Sheet {
    fn offers(&self) -> impl Iterator<Item = &Offer> {
        self.groups.iter().flat_map(|group| &group.rows)
    }
}

fn unique<T>(mut candidates: impl Iterator<Item = T>) -> Option<T> {
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

pub fn source<'a>(wiki: &'a Corpus, ed: &Edition) -> Option<&'a str> {
    let day = date(ed.start)?.to_string();
    wiki.select(&ed.titles(), |s| {
        s.lines()
            .filter_map(|l| l.trim().split_once('='))
            .any(|(k, v)| k.trim() == "|活动开始时间" && v.trim().starts_with(&day))
    })
}

mod client;
mod home;
mod resources;
mod saves;
mod server;

use super::*;
use tasks::Pick;

fn chapter(s: &library::Slot) -> String {
    if let Some(source) = &s.official_source {
        tr_format!("官服导入 · UID {}（本地可游玩档）", "Official import · UID {} (local save)", source.uid)
    } else if let Some(id) = &s.chapter {
        let progress = id.strip_prefix("st_").unwrap_or(id);
        let progress = progress
            .split_once('-')
            .and_then(|(a, b)| b.parse::<u32>().ok().map(|n| format!("{a}-{n}")))
            .unwrap_or_else(|| progress.to_owned());
        tr_format!("主线进度    {progress}", "Story progress    {progress}")
    } else if s.template == "maxed" {
        tr("满配测试档").into()
    } else {
        tr("普通存档").into()
    }
}

impl Desktop {
    pub(super) fn slot(&self) -> Option<&library::Slot> {
        self.library
            .slots
            .iter()
            .find(|s| Some(&s.id) == self.library.selected_slot.as_ref())
    }

    fn release(&self) -> Option<&library::Release> {
        self.library
            .releases
            .iter()
            .find(|s| Some(&s.id) == self.library.selected_release.as_ref())
    }
}

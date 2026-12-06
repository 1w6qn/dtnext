use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use gpui::{App, Hsla, rgb};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Appearance {
    #[default]
    DeepSea,
    Daylight,
    HighContrast,
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub background: Hsla,
    pub panel: Hsla,
    pub surface: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub selected: Hsla,
    pub accent: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub border: Hsla,
    pub good: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

impl Appearance {
    pub const OPTIONS: [(&'static str, Self); 3] = [
        ("深海", Self::DeepSea),
        ("日光", Self::Daylight),
        ("高对比", Self::HighContrast),
    ];

    pub fn palette(self) -> Palette {
        let [
            background,
            panel,
            surface,
            text,
            muted,
            selected,
            accent,
            primary,
            on_primary,
            border,
            good,
            warning,
            danger,
        ] = match self {
            Self::DeepSea => [
                0x121a23, 0x1a2531, 0x253747, 0xe6eefb, 0xa7bdd5, 0x214956, 0x79dfdd, 0x8ae5df,
                0x102227, 0x3c5268, 0x86dfb4, 0xffcf8d, 0xffaeab,
            ],
            Self::Daylight => [
                0xeaf0f7, 0xfcfdff, 0xe2ebf6, 0x17293e, 0x465a72, 0xd0e8ed, 0x00676d, 0x00646b,
                0xffffff, 0x7c91a8, 0x126747, 0x8b4900, 0xa52c31,
            ],
            Self::HighContrast => [
                0x000000, 0x101010, 0x222222, 0xffffff, 0xdadada, 0x333333, 0xffdf55, 0xffdf55,
                0x000000, 0xa4a4a4, 0x82ffb4, 0xffdf55, 0xffaaae,
            ],
        }
        .map(|value| Hsla::from(rgb(value)));
        Palette {
            background,
            panel,
            surface,
            text,
            muted,
            selected,
            accent,
            primary,
            on_primary,
            border,
            good,
            warning,
            danger,
        }
    }

    pub fn apply(self, cx: &mut App) {
        Theme::change(
            if self == Self::Daylight {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            },
            None,
            cx,
        );
        let p = self.palette();
        let t = Theme::global_mut(cx);
        t.background = p.background;
        t.foreground = p.text;
        t.muted = p.surface;
        t.muted_foreground = p.muted;
        t.border = p.border;
        t.input = p.border;
        t.caret = p.accent;
        t.ring = p.accent;
        t.link = p.accent;
        t.selection = p.selected;
        t.primary = p.primary;
        t.primary_foreground = p.on_primary;
        t.primary_hover = p.primary.opacity(0.92);
        t.primary_active = p.primary.opacity(0.84);
        t.secondary = p.surface;
        t.secondary_foreground = p.text;
        t.secondary_hover = p.selected;
        t.secondary_active = p.selected;
        t.accent = p.selected;
        t.accent_foreground = p.text;
        t.popover = p.panel;
        t.popover_foreground = p.text;
        t.chart_1 = p.accent;
        t.chart_2 = p.muted;
    }
}

fn path(repo: &Path) -> PathBuf {
    repo.join("run/native-gpui/appearance.json")
}

pub(crate) fn load(repo: &Path) -> Appearance {
    let result = fs::File::open(path(repo)).and_then(|file| {
        let mut bytes = Vec::new();
        file.take(256).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    result
        .ok()
        .filter(|bytes| bytes.len() < 256)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(crate) fn save(repo: &Path, appearance: Appearance) -> io::Result<()> {
    let path = path(repo);
    fs::create_dir_all(path.parent().expect("appearance has parent"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), nonce));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        serde_json::to_writer(&mut file, &appearance).map_err(io::Error::other)?;
        file.sync_all()
    })();
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

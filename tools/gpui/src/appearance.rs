use gpui::{App, Hsla, px, rgb};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Appearance {
    #[default]
    DeepSea,
    Daylight,
    HighContrast,
    Custom(CustomColors),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CustomColors {
    pub background: u32,
    pub panel: u32,
    pub text: u32,
    pub accent: u32,
}

impl Default for CustomColors {
    fn default() -> Self {
        Self {
            background: 0x121a23,
            panel: 0x1a2531,
            text: 0xe6eefb,
            accent: 0x79dfdd,
        }
    }
}

fn blend(a: u32, b: u32, percent: u32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|shift| {
            let a = (a >> shift) & 255;
            let b = (b >> shift) & 255;
            ((a * (100 - percent) + b * percent) / 100) << shift
        })
        .sum()
}

fn luminance(color: u32) -> f64 {
    [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
        .into_iter()
        .map(|(shift, weight)| {
            let v = ((color >> shift) & 255) as f64 / 255.;
            weight
                * if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
        })
        .sum()
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) fn parse_color(text: &str) -> Option<u32> {
    let text = text.strip_prefix('#').unwrap_or(text);
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

impl CustomColors {
    pub(crate) fn valid(self) -> bool {
        [self.background, self.panel, self.text, self.accent]
            .iter()
            .all(|c| *c <= 0xffffff)
            && [self.background, self.panel]
                .into_iter()
                .all(|fill| contrast(self.text, fill) >= 4.5)
    }

    fn palette(self) -> [u32; 13] {
        let Self {
            background,
            panel,
            text,
            accent,
        } = self;
        let fill = |c| if contrast(text, c) < 4.5 { panel } else { c };
        let surface = fill(blend(panel, text, 7));
        let selected = fill(blend(panel, accent, 12));
        let readable = |color| {
            if [background, panel, surface, selected]
                .into_iter()
                .all(|bg| contrast(color, bg) >= 4.5)
            {
                color
            } else {
                text
            }
        };
        let on_primary = if contrast(accent, 0) >= contrast(accent, 0xffffff) {
            0
        } else {
            0xffffff
        };
        let (good, warning, danger) = if luminance(panel) > 0.18 {
            (0x126747, 0x8b4900, 0xa52c31)
        } else {
            (0x86dfb4, 0xffcf8d, 0xffaaae)
        };
        [
            background,
            panel,
            surface,
            text,
            readable(blend(text, panel, 18)),
            selected,
            readable(accent),
            accent,
            on_primary,
            readable(blend(panel, text, 55)),
            readable(good),
            readable(warning),
            readable(danger),
        ]
    }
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
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub tertiary_container: Hsla,
    pub on_tertiary_container: Hsla,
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

    pub fn is_light(self) -> bool {
        match self {
            Self::Daylight => true,
            Self::Custom(c) => luminance(c.panel) > 0.18,
            _ => false,
        }
    }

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
                0x14131b, 0x201f29, 0x302e3c, 0xeeeaf8, 0xc4bfd5, 0x403463, 0xd5c3ff, 0xcbafff,
                0x321563, 0x928ba4, 0x86dfc3, 0xffd490, 0xffb4ab,
            ],
            Self::Daylight => [
                0xf7f5fc, 0xffffff, 0xebe8f4, 0x201c2c, 0x534e64, 0xe7ddff, 0x50309c, 0x6040bb,
                0xffffff, 0x817993, 0x12614b, 0x774000, 0xa7232e,
            ],
            Self::HighContrast => [
                0x000000, 0x101010, 0x222222, 0xffffff, 0xdadada, 0x333333, 0xffdf55, 0xffdf55,
                0x000000, 0xa4a4a4, 0x82ffb4, 0xffdf55, 0xffaaae,
            ],
            Self::Custom(c) => c.palette(),
        }
        .map(|value| Hsla::from(rgb(value)));
        let [secondary_container, on_secondary_container, tertiary_container, on_tertiary_container] =
            match self {
                Self::Daylight => [0xc5f1df, 0x124b40, 0xffdbc8, 0x723515].map(|v| Hsla::from(rgb(v))),
                Self::DeepSea => [0x164c43, 0xadf4dc, 0x633922, 0xffdcc7].map(|v| Hsla::from(rgb(v))),
                Self::HighContrast | Self::Custom(_) => [selected, text, surface, text],
            };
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
            secondary_container,
            on_secondary_container,
            tertiary_container,
            on_tertiary_container,
            border,
            good,
            warning,
            danger,
        }
    }

    pub fn apply(self, cx: &mut App) {
        Theme::change(
            if self.is_light() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            },
            None,
            cx,
        );
        let p = self.palette();
        let t = Theme::global_mut(cx);
        t.radius = px(12.);
        t.radius_lg = px(20.);
        t.shadow = false;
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
        let emphasis = rgb(if p.on_primary.l > 0.5 { 0x000000 } else { 0xffffff });
        t.primary_hover = p.primary.blend(Hsla::from(emphasis).opacity(0.16));
        t.primary_active = p.primary.blend(Hsla::from(emphasis).opacity(0.32));
        t.secondary = p.surface;
        t.secondary_foreground = p.accent;
        t.secondary_hover = p.selected;
        t.secondary_active = p.surface.blend(p.accent.opacity(0.17));
        t.accent = p.selected;
        t.accent_foreground = p.text;
        t.popover = p.panel;
        t.popover_foreground = p.text;
        t.list_hover = p.surface;
        t.list_active = p.selected;
        t.list_active_border = p.accent;
        t.scrollbar_thumb = p.border;
        t.scrollbar_thumb_hover = p.muted;
        t.chart_1 = p.accent;
        t.chart_2 = p.muted;
    }
}

pub(crate) fn load(repo: &Path) -> Appearance {
    read_preference(repo.join("run/native-gpui/appearance.json"))
        .filter(|t| !matches!(t, Appearance::Custom(c) if !c.valid()))
        .unwrap_or_default()
}

pub(crate) fn load_custom(repo: &Path) -> CustomColors {
    read_preference::<CustomColors>(repo.join("run/native-gpui/appearance-custom.json"))
        .filter(|c| c.valid())
        .unwrap_or_else(|| match load(repo) {
            Appearance::Custom(colors) => colors,
            _ => CustomColors::default(),
        })
}

pub(crate) fn save(repo: &Path, appearance: Appearance) -> io::Result<()> {
    write_preference(repo.join("run/native-gpui/appearance.json"), &appearance)
}

pub(crate) fn save_custom(repo: &Path, colors: CustomColors) -> io::Result<()> {
    write_preference(repo.join("run/native-gpui/appearance-custom.json"), &colors)
}

pub(crate) fn read_preference<T: DeserializeOwned + 'static>(path: PathBuf) -> Option<T> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(256)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() >= 256 {
        return None;
    }
    dtnext_json::from_slice(&bytes).ok()
}

pub(crate) fn write_preference(path: PathBuf, value: &impl Serialize) -> io::Result<()> {
    fs::create_dir_all(path.parent().expect("appearance has parent"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}.{nonce}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| {
        serde_json::to_writer(&mut file, value).map_err(io::Error::other)?;
        file.sync_all()
    })();
    drop(file);
    let result = result.and_then(|()| fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

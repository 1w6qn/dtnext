use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use gpui::{
    AssetSource, Context, Div, FontWeight, Hsla, ImageSource, ParentElement, SharedString, Styled, StyledImage, div, img,
    px, svg,
};
use gpui_component::button::Button;

use crate::{Desktop, appearance::Palette};

pub(crate) struct GameAssets;

impl AssetSource for GameAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let art = match path {
            "game-ui/orbit.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../resources/orbit.svg")))),
            "game-ui/horizon.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../resources/horizon.svg")))),
            "game-ui/valley.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../resources/valley.svg")))),
            "game-ui/bloom.svg" => "<path fill='currentColor' stroke='none' d='M20 3Q27-3 30 6Q40 6 37 16Q44 22 36 27Q36 37 26 35Q20 44 14 35Q4 37 4 27Q-4 22 3 16Q0 6 10 6Q13-3 20 3Z'/>",
            "game-ui/client.svg" => "<rect x='4' y='6' width='32' height='23' rx='4'/><path d='M20 29v6m-8 0h16M5 23h30'/>",
            "game-ui/server.svg" => "<rect x='5' y='6' width='30' height='11' rx='3'/><rect x='5' y='23' width='30' height='11' rx='3'/><path d='M11 11h1m-1 17h1m10-17h6m-6 17h6'/>",
            "game-ui/backup.svg" => "<path d='M4 19a16 16 0 1 1 3 11M4 7v12h11M20 11v10l7 4'/>",
            "game-ui/layers.svg" => "<path d='M3 13 20 4l17 9-17 9zM3 20l17 9 17-9M3 27l17 9 17-9'/>",
            "game-ui/package.svg" => "<path d='m4 11 16-7 16 7v18l-16 7-16-7zM4 11l16 8 16-8M20 19v17M12 8l16 7v6'/>",
            "game-ui/sun.svg" => "<circle cx='20' cy='20' r='8'/><path d='M20 3v4m0 26v4M3 20h4m26 0h4M8 8l3 3m18 18 3 3M8 32l3-3m18-18 3-3'/>",
            "game-ui/moon.svg" => "<path d='M33 25A15 15 0 0 1 15 6a15 15 0 1 0 18 19Z'/>",
            "game-ui/pin.svg" => "<path d='M11 5h18m-3 0v12l6 6v2H8v-2l6-6V5m6 20v11'/>",
            "game-ui/pinned.svg" => "<path fill='currentColor' d='M11 5h18l-3 3v9l6 6v2H8v-2l6-6V8Z'/><path d='M20 25v11'/>",
            "icons/search.svg" => "<circle cx='17' cy='17' r='12'/><path d='M26 26l9 9'/>",
            "icons/chevron-down.svg" => "<path d='m8 14 12 12 12-12'/>",
            "icons/chevron-right.svg" => "<path d='m15 8 12 12-12 12'/>",
            "icons/circle-x.svg" | "icons/circle-x-fill.svg" => "<circle cx='20' cy='20' r='15'/><path d='M14 14l12 12m0-12L14 26'/>",
            "icons/close.svg" | "icons/x.svg" => "<path d='m10 10 20 20m0-20L10 30'/>",
            "icons/eye.svg" => "<path d='M3 20Q20-5 37 20Q20 45 3 20Z'/><circle cx='20' cy='20' r='6'/>",
            "icons/eye-off.svg" => "<path d='M4 4l32 32M3 20q4-6 7-7m7-4q11-3 20 11l-6 7M3 20q10 15 23 10'/>",
            "icons/loader.svg" | "icons/loader-circle.svg" => "<path d='M34 20a14 14 0 1 1-14-14'/>",
            "game-ui/forward.svg" => "<path d='M6 20h28M22 8l12 12-12 12'/>",
            "icons/check.svg" => "<path d='m7 20 8 8 18-18'/>",
            "game-ui/brand.svg" => "<path d='M7 7h12a13 13 0 0 1 0 26H7V7Zm8 7h5a6 6 0 0 1 0 12h-5z'/><path d='M7 20h8'/>",
            "game-ui/back.svg" => "<path d='m18 8-12 12 12 12M6 20h28'/>",
            "game-ui/play.svg" => "<path fill='currentColor' d='M11 6v28l25-14z'/>",
            "game-ui/save.svg" => "<path d='M7 9h20l6 6v17H7zM13 9v9h14V9M13 32V23h14v9'/>",
            "game-ui/history.svg" => {
                "<path d='M8 10h24v23H8zM8 17h24M14 7v7m12-7v7m-12 9h3m6 0h3m-12 5h3'/>"
            }
            "game-ui/battle.svg" => {
                "<path d='M8 31 31 8m-3 0h3v3M8 8l23 23M8 11V8h3m0 18 3 3m12-3 3-3'/>"
            }
            "game-ui/operator.svg" => "<circle cx='20' cy='14' r='6'/><path d='M9 33v-3a11 11 0 0 1 22 0v3'/>",
            "game-ui/friends.svg" => "<circle cx='15' cy='14' r='5'/><path d='M5 32v-2a10 10 0 0 1 20 0v2M26 9a5 5 0 0 1 0 10m2 4a9 9 0 0 1 7 9'/>",
            "game-ui/appearance.svg" => "<circle cx='20' cy='20' r='13'/><path fill='currentColor' d='M20 7a13 13 0 0 1 0 26z'/>",
            "game-ui/base.svg" => {
                "<path d='m20 6 14 8v15l-14 8-14-8V14zm0 16 14-8m-14 8L6 14m14 8v15'/>"
            }
            "game-ui/replay.svg" => "<path d='M8 9h24v22H8zM13 9v22m14-22v22m-10-17v12l8-6z'/>",
            "game-ui/tools.svg" => "<path d='M6 14h28v18H6zM14 14V9h12v5M6 21h28m-17 0v4h6v-4'/>",
            "game-ui/settings.svg" => "<path d='M6 13h6m8 0h14M6 27h15m8 0h5'/><circle cx='16' cy='13' r='4'/><circle cx='25' cy='27' r='4'/>",
            "game-ui/story.svg" => "<path d='M20 11c-4-3-9-4-15-3v23c6-1 11 0 15 3 4-3 9-4 15-3V8c-6-1-11 0-15 3zm0 0v23'/>",
            "game-ui/gift.svg" => "<path d='M5 16h30v6H5zm3 6v12h24V22M20 16v18m0-18c-10 0-13-8-7-9 4-1 6 4 7 9zm0 0c10 0 13-8 7-9-4-1-6 4-7 9z'/>",
            _ => return Ok(None),
        };
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 40' fill='none' stroke='currentColor' stroke-width='2.5' stroke-linecap='round' stroke-linejoin='round'>{art}</svg>"
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub(crate) fn glyph(name: &'static str, color: Hsla, size: f32) -> gpui::Svg {
    svg().path(name).size(px(size)).text_color(color)
}

pub(crate) fn event_cover(repo: &Path, id: &str) -> Option<PathBuf> {
    if !crate::history_key(id) {
        return None;
    }
    let root = repo
        .join("run/native-gpui/activity-covers")
        .canonicalize()
        .ok()?;
    if !root.starts_with(repo) {
        return None;
    }
    ["webp", "jpg", "png"].into_iter().find_map(|ext| {
        let file = root.join(format!("{id}.{ext}")).canonicalize().ok()?;
        let meta = file.metadata().ok()?;
        (file.starts_with(&root) && meta.is_file() && meta.len() <= 4 * 1024 * 1024).then_some(file)
    })
}

pub(crate) fn operator_thumb(cover: Option<ImageSource>, p: Palette, size: f32) -> Div {
    artwork_tile(cover, "game-ui/operator.svg", p, size, size)
}

pub(crate) fn artwork_tile(cover: Option<ImageSource>, icon: &'static str, p: Palette, width: f32, height: f32) -> Div {
    let tile = div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .rounded_sm()
        .overflow_hidden()
        .bg(p.selected)
        .flex()
        .items_center()
        .justify_center();
    if let Some(file) = cover {
        tile.child(img(file).size_full().object_fit(gpui::ObjectFit::Cover))
    } else {
        tile.child(glyph(icon, p.accent, height.min(width) * 0.62))
    }
}

impl Desktop {
    pub(crate) fn shortcut_tile(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &'static str,
        hint: &'static str,
        icon: &'static str,
        cx: &Context<Self>,
        open: impl Fn(&mut Desktop, &mut Context<Desktop>) + 'static,
    ) -> Button {
        use gpui_component::button::{ButtonCustomVariant, ButtonVariants};

        let p = self.appearance.palette();
        Button::new(id)
            .custom(ButtonCustomVariant::new(cx).color(p.panel).hover(p.surface).active(p.selected))
            .w_full().min_w_0().h(px(80.)).px_4().justify_start().rounded(px(20.))
            .tooltip(format!("{label} · {hint}"))
            .child(div().size(px(42.)).flex_none().rounded_full().bg(p.selected)
                .flex().items_center().justify_center().child(glyph(icon, p.accent, 24.)))
            .child(div().min_w_0().flex().flex_col().gap_1().pl_1()
                .child(div().truncate().text_base().text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(label))
                .child(div().truncate().text_sm().text_color(p.muted).child(hint)))
            .on_click(cx.listener(move |ui, _, _, cx| open(ui, cx)))
    }
}

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use gpui::{
    AssetSource, Context, Div, FontWeight, Hsla, ImageSource, ParentElement, SharedString, Styled, StyledImage, div, img,
    px, svg,
};
use gpui_component::button::Button;

use crate::{Desktop, Page, appearance::Palette};

pub(crate) struct GameAssets;

impl AssetSource for GameAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let art = match path {
            "game-ui/ridge.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../resources/ridge.svg")))),
            "game-ui/forward.svg" => "<path d='M6 20h28M22 8l12 12-12 12'/>",
            "icons/check.svg" => "<path d='m7 20 8 8 18-18'/>",
            "game-ui/brand.svg" => "<path d='M5 25V10l8-5h13l9 9v12l-8 9H14M5 32l10-10 7 6 12-12'/>",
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
    pub(crate) fn game_tile(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        icon: &'static str,
        target: Page,
        cx: &mut Context<Self>,
    ) -> Button {
        let p = self.appearance.palette();
        Button::new(id)
            .w_full()
            .min_h(px(82.))
            .h_auto()
            .py_3()
            .px_3()
            .justify_start()
            .bg(p.panel)
            .border_1()
            .border_color(p.border.opacity(0.55))
            .rounded_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0().w_full()
                    .gap_3()
                    .child(
                        div()
                            .size(px(38.))
                            .flex_none()
                            .rounded_sm()
                            .bg(p.selected)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(glyph(icon, p.accent, 24.)),
                    )
                    .child(div().min_w_0().flex_1().flex().flex_col().items_start().gap_1()
                        .child(div().text_base().text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(label))
                        .child(div().text_sm().text_color(p.muted).child(hint)))
                    .child(glyph("game-ui/forward.svg", p.muted, 16.)),
            )
            .on_click(cx.listener(move |ui, _, _, cx| ui.navigate(target, cx)))
    }
}

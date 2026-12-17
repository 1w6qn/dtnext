use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui::{Context, ImageSource, RenderImage};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::{
    Desktop, Page, game_ui,
    assets::{self, Kind, exact},
};

type Images = HashMap<String, Arc<RenderImage>>;

struct ReleaseImages {
    items: Images,
    operators: Images,
    item_coverage: exact::Coverage,
    operator_coverage: exact::Coverage,
}

/// Only individually marked references can stand in for absent release artwork.
pub(crate) struct SaveImage {
    pub(crate) image: Option<ImageSource>,
    pub(crate) reference: bool,
}

fn save_image(exact: Option<ImageSource>, reference: impl FnOnce() -> Option<ImageSource>) -> SaveImage {
    if exact.is_some() {
        SaveImage { image: exact, reference: false }
    } else {
        let image = reference();
        SaveImage { reference: image.is_some(), image }
    }
}

fn portrait(assets: &Images, id: &str, phase: Option<i64>) -> Option<ImageSource> {
    let variant = |phase| assets.get(&format!("{id}_{phase}"));
    let portrait = if phase == Some(2) { variant(2) } else { None };
    portrait.or_else(|| assets.get(id)).or_else(|| variant(1)).cloned().map(Into::into)
}

#[derive(Default)]
pub(crate) struct Artwork {
    exact: exact::Requests<anyhow::Result<ReleaseImages>>,
    root: Option<PathBuf>,
    generation: u64,
    events: Option<Images>,
    operators: Option<Images>,
    loading_events: bool,
    loading_operators: bool,
    items: Option<Images>,
    loading_items: bool,
}

impl Artwork {
    fn set_root(&mut self, root: Option<PathBuf>) {
        if self.root != root {
            self.reset(root);
        }
    }

    fn reset(&mut self, root: Option<PathBuf>) {
        let mut exact = std::mem::take(&mut self.exact);
        exact.begin(None, false);
        *self = Self {
            root,
            exact,
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }
}

impl Desktop {
    pub(crate) fn ensure_artwork(&mut self, cx: &mut Context<Self>) {
        let root = self.game_directory(cx).map(PathBuf::from);
        self.artwork.set_root(root);
        self.ensure_save_artwork(false, cx);
        let Some(root) = self.artwork.root.clone() else {
            return;
        };
        if self.page == Page::SaveLibrary
            && self.artwork.items.is_none()
            && !self.artwork.loading_items
        {
            self.artwork.loading_items = true;
            self.load_artwork(root.clone(), Kind::Items, cx);
        }
        let kind = match self.page {
            Page::Launch | Page::History
                if self.artwork.events.is_none() && !self.artwork.loading_events =>
            {
                self.artwork.loading_events = true;
                Kind::Events
            }
            Page::SaveLibrary
                if self.artwork.operators.is_none() && !self.artwork.loading_operators =>
            {
                self.artwork.loading_operators = true;
                Kind::Operators
            }
            _ => return,
        };
        self.load_artwork(root, kind, cx);
    }

    fn save_art_source(&self, cx: &gpui::App) -> Option<exact::Source> {
        let release = self.release().ok()?;
        Some(exact::Source {
            game: self.game_directory(cx)?.into(),
            installation_epoch: self.artwork.generation,
            directory: release.directory.clone(),
            release_id: release.id.clone(),
            package: release.package.clone(),
            resource_version: release.assets.clone(),
        })
    }

    pub(crate) fn ensure_save_artwork(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.ensure_save_artwork_traced(refresh, None, cx);
    }

    pub(crate) fn ensure_save_artwork_traced(&mut self, refresh: bool, trace_id: Option<String>, cx: &mut Context<Self>) {
        use exact::DecodeTiming;
        if self.page != Page::SaveLibrary {
            if let Some(id) = trace_id.as_deref() { self.record_save_art_trace(id, DecodeTiming::NotRun); }
            return;
        }
        self.artwork.set_root(self.game_directory(cx).map(PathBuf::from));
        let source = self.save_art_source(cx);
        let can_reuse = source.as_ref().is_none_or(|source| self.artwork.exact.view(source).is_some());
        let Some(ticket) = self.artwork.exact.begin(source, refresh) else {
            // A previously started job has no causal connection with this read.
            if let Some(id) = trace_id.as_deref() {
                self.record_save_art_trace(id, if can_reuse { DecodeTiming::NotRun } else { DecodeTiming::Unknown });
            }
            return;
        };
        if let Some(id) = trace_id.as_deref() { self.record_save_art_trace(id, DecodeTiming::Pending); }
        let measure = trace_id.is_some();
        let source = ticket.source.clone();
        let pending = cx.background_executor().spawn(async move {
            let mut decoded = None;
            let result = exact::read(&source, measure.then_some(&mut decoded));
            let timing = match decoded {
                Some(elapsed) => DecodeTiming::Measured(elapsed.as_micros().try_into().unwrap_or(u64::MAX)),
                None if result.is_ok() => DecodeTiming::NotRun,
                None => DecodeTiming::Unknown,
            };
            let images = result.map(|verified| ReleaseImages {
                items: render_images(verified.items),
                operators: render_images(verified.operators),
                item_coverage: verified.item_coverage,
                operator_coverage: verified.operator_coverage,
            });
            (images, timing)
        });
        cx.spawn(async move |weak, cx| {
            let (images, timing) = pending.await;
            let _ = weak.update(cx, |ui, cx| {
                let source = ui.save_art_source(cx);
                let accepted = ui.artwork.exact.finish(&ticket, source.as_ref(), images);
                if let Some(id) = trace_id.as_deref() {
                    ui.record_save_art_trace(id, if accepted { timing } else { DecodeTiming::Unknown });
                }
                if accepted || trace_id.is_some() { cx.notify(); }
            });
        }).detach();
    }

    /// Re-detecting the installation starts a new image snapshot even at the same path.
    pub(crate) fn invalidate_inspected_artwork(&mut self) {
        self.artwork.reset(None);
    }

    pub(crate) fn clear_save_artwork(&mut self) {
        self.artwork.exact.begin(None, false);
    }

    fn verified_save_art(&self, cx: &gpui::App) -> Option<&ReleaseImages> {
        self.artwork.exact.view(&self.save_art_source(cx)?)?.as_ref().ok()
    }

    fn reference_art_is_current(&self, cx: &gpui::App) -> bool {
        self.game_directory(cx)
            .is_some_and(|root| self.artwork.root.as_deref() == Some(std::path::Path::new(&root)))
    }

    pub(crate) fn save_art_status(&self, kind: Kind, cx: &gpui::App) -> String {
        let Some(source) = self.save_art_source(cx) else {
            return if self.game_directory(cx).is_some() {
                "未选择可校验的内容包；标「本机参考」的图像不代表所选发行。".into()
            } else {
                "未检测到游戏安装，可在「设置 → 游戏安装」选择。".into()
            };
        };
        match self.artwork.exact.view(&source) {
            None => "正在核对所选发行的图像；标「本机参考」的图像不代表所选发行。".into(),
            Some(Err(_)) => "所选发行的图片清单无法核验；标「本机参考」的图像不代表所选发行。".into(),
            Some(Ok(result)) => {
                let c = match kind {
                    Kind::Items => result.item_coverage,
                    Kind::Operators => result.operator_coverage,
                    Kind::Events => return String::new(),
                };
                let summary = if c.expected == 0 {
                    "本发行没有可校验的图片条目".into()
                } else {
                    let mut text = format!("上次核验发行图包 {}/{}，{} 个提供缩略图", c.verified, c.expected, c.decoded);
                    if c.unavailable > 0 { text.push_str(&format!("，{} 缺失", c.unavailable)); }
                    if c.rejected > 0 { text.push_str(&format!("，{} 未通过", c.rejected)); }
                    if c.skipped > 0 { text.push_str(&format!("，{} 超出读取上限", c.skipped)); }
                    text
                };
                format!("{summary}；标「本机参考」的图像不代表所选发行。")
            }
        }
    }

    pub(crate) fn save_item_art(&self, icon: &str, id: &str, catalog_ready: bool, cx: &gpui::App) -> SaveImage {
        let exact = catalog_ready.then(|| self.verified_save_art(cx)).flatten().and_then(|source| {
            // The content package can explicitly name a different icon. Do not
            // reinterpret a missing declared icon as an unrelated exact image.
            source.items.get(icon).cloned().map(Into::into)
        });
        save_image(exact, || {
            self.reference_art_is_current(cx).then(|| {
                self.item_art(icon).or_else(|| (icon != id).then(|| self.item_art(id)).flatten())
            }).flatten()
        })
    }

    pub(crate) fn save_portrait(&self, id: Option<&str>, phase: Option<i64>, catalog_ready: bool, cx: &gpui::App) -> SaveImage {
        let exact = id.filter(|_| catalog_ready).and_then(|id| portrait(&self.verified_save_art(cx)?.operators, id, phase));
        save_image(exact, || {
            self.reference_art_is_current(cx).then(|| self.operator_art(id?, phase)).flatten()
        })
    }

    fn load_artwork(&self, root: PathBuf, kind: Kind, cx: &mut Context<Self>) {
        let generation = self.artwork.generation;
        let pending = cx.background_executor().spawn(async move {
            assets::read(&root, kind)
                .into_iter()
                .map(|(name, image)| (name, to_render_image(image)))
                .collect::<Images>()
        });
        cx.spawn(async move |weak, cx| {
            let images = pending.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.artwork.generation != generation {
                    return;
                }
                match kind {
                    Kind::Events => {
                        ui.artwork.loading_events = false;
                        ui.artwork.events = Some(images);
                    }
                    Kind::Operators => {
                        ui.artwork.loading_operators = false;
                        ui.artwork.operators = Some(images);
                    }
                    Kind::Items => {
                        ui.artwork.loading_items = false;
                        ui.artwork.items = Some(images);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn activity_art(&self, id: &str) -> Option<ImageSource> {
        self.artwork
            .events
            .as_ref()
            .and_then(|assets| assets.get(id))
            .cloned()
            .map(Into::into)
            .or_else(|| game_ui::event_cover(&self.repo, id).map(Into::into))
    }

    pub(crate) fn item_art(&self, icon_id: &str) -> Option<ImageSource> {
        self.artwork
            .items
            .as_ref()?
            .get(icon_id)
            .cloned()
            .map(Into::into)
    }

    pub(crate) fn operator_art(&self, id: &str, phase: Option<i64>) -> Option<ImageSource> {
        portrait(self.artwork.operators.as_ref()?, id, phase)
    }
}

fn render_images(images: HashMap<String, RgbaImage>) -> Images {
    images.into_iter().map(|(name, image)| (name, to_render_image(image))).collect()
}

fn to_render_image(mut image: RgbaImage) -> Arc<RenderImage> {
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![Frame::new(image)]))
}

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui::{Context, ImageSource, RenderImage};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::{
    Desktop, Field, Page, game_ui,
    installed_art::{self, Kind},
};

type Images = HashMap<String, Arc<RenderImage>>;

#[derive(Default)]
pub(crate) struct Artwork {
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
            *self = Self {
                root,
                generation: self.generation.wrapping_add(1),
                ..Self::default()
            };
        }
    }
}

impl Desktop {
    pub(crate) fn ensure_artwork(&mut self, cx: &mut Context<Self>) {
        let root = self
            .launch
            .checked_directory(&self.value(Field::GameDir, cx))
            .map(PathBuf::from);
        self.artwork.set_root(root);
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

    fn load_artwork(&self, root: PathBuf, kind: Kind, cx: &mut Context<Self>) {
        let generation = self.artwork.generation;
        let pending = cx.background_executor().spawn(async move {
            installed_art::read(&root, kind)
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
        let assets = self.artwork.operators.as_ref()?;
        let variant = |phase| assets.get(&format!("{id}_{phase}"));
        let portrait = if phase == Some(2) { variant(2) } else { None };
        portrait
            .or_else(|| assets.get(id))
            .or_else(|| variant(1))
            .cloned()
            .map(Into::into)
    }
}

fn to_render_image(mut image: RgbaImage) -> Arc<RenderImage> {
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![Frame::new(image)]))
}

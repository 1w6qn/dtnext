use std::sync::{Arc, Mutex};

use anyhow::Result;
use gpui::{
    App, AppContext, Application, Bounds, Context, IntoElement, Render, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_component::{Root, Theme};

use crate::appearance::Appearance;

struct Desktop;

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(Theme::global(cx).background)
    }
}

pub(crate) fn open(theme: Appearance) -> Result<()> {
    let failure = Arc::new(Mutex::new(None));
    let startup = Arc::clone(&failure);
    Application::new().run(move |cx: &mut App| {
        gpui_component::init(cx);
        theme.apply(cx);
        let preferred = size(px(1096.), px(736.));
        let initial = cx.primary_display().map_or(preferred, |display| {
            let screen = display.bounds().size;
            size(preferred.width.min(screen.width * 0.88), preferred.height.min(screen.height * 0.83))
        });
        let bounds = Bounds::centered(None, initial, cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let window = cx.open_window(
            WindowOptions {
                window_min_size: Some(size(px(560.).min(initial.width), px(400.).min(initial.height))),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("DoctorateNext".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                #[cfg(windows)]
                crate::window_motion::install(window);
                let desktop = cx.new(|_| Desktop);
                cx.new(|cx| Root::new(desktop, window, cx))
            },
        );
        match window {
            Ok(_) => cx.activate(true),
            Err(error) => {
                *startup.lock().unwrap() = Some(error);
                cx.quit();
            }
        }
    });
    failure.lock().unwrap().take().map_or(Ok(()), Err)
}

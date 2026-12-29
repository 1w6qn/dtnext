use super::*;
use std::borrow::Cow;

pub(super) struct Assets;

impl AssetSource for Assets {
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }

    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let key = path.trim_start_matches("icons/").trim_end_matches(".svg");
        let lines = match key {
            "grid" => "M3 3H10V10H3Z M14 3H21V10H14Z M3 14H10V21H3Z M14 14H21V21H14Z",
            "users" => {
                "M15 21V19A5 5 0 0 0 10 14H7A5 5 0 0 0 2 19V21 M12.5 7A4 4 0 1 1 4.5 7A4 4 0 1 1 12.5 7 M16 3.5A4 4 0 0 1 16 10.8 M22 21V19A5 5 0 0 0 18 14.1"
            }
            "pulse" => "M2 12H7L10 3 14 21 17 12H22",
            "requests" => "M3 6H20L16 2 M20 6L16 10 M21 18H4L8 22 M4 18L8 14",
            "sun" => {
                "M17 12A5 5 0 1 1 7 12A5 5 0 1 1 17 12 M12 2V4 M12 20V22 M2 12H4 M20 12H22 M5 5L6 6 M18 18L19 19 M5 19L6 18 M18 6L19 5"
            }
            "moon" => "M20.8 14A9 9 0 1 1 10 3.2 7.7 7.7 0 0 0 20.8 14Z",
            "exit" => "M10 3H4V21H10 M9 12H21 M16 7L21 12 16 17",
            "database" => {
                "M20 5C20 9 4 9 4 5S20 1 20 5Z M20 5V19C20 23 4 23 4 19V5 M4 12C4 16 20 16 20 12"
            }
            "mail" => "M2 5H22V19H2Z M2 5L12 13 22 5",
            "upload" => "M12 15V3 M7 8L12 3 17 8 M4 15V20H20V15",
            "trash" => "M4 7H20 M9 7V4H15V7 M6 7L7 21H17L18 7 M10 11V17 M14 11V17",
            "home" => "M3 10 12 3 21 10V21H15V14H9V21H3Z",
            "layers" => "M2 7 12 2 22 7 12 12Z M2 12 12 17 22 12 M2 17 12 22 22 17",
            "archive" => "M2 4H22V9H2Z M4 9V20H20V9 M9 13H15",
            "monitor" => "M4 3h16q2 0 2 2v11q0 2-2 2H4q-2 0-2-2V5q0-2 2-2 M12 18V22",
            "server" => {
                "M4 3H20Q22 3 22 5V8Q22 10 20 10H4Q2 10 2 8V5Q2 3 4 3Z M4 14H20Q22 14 22 16V19Q22 21 20 21H4Q2 21 2 19V16Q2 14 4 14Z M6 6.5H6.2 M6 17.5H6.2"
            }
            "terminal" => {
                "M4 4H20Q22 4 22 6V18Q22 20 20 20H4Q2 20 2 18V6Q2 4 4 4 M6 9 9 12 6 15 M12 15H17"
            }
            "settings" => {
                "M10 2H14L15 5 17 6 20 5 22 9 20 11V13L22 15 20 19 17 18 15 19 14 22H10L9 19 7 18 4 19 2 15 4 13V11L2 9 4 5 7 6 9 5Z M16 12A4 4 0 1 1 8 12A4 4 0 1 1 16 12"
            }
            "right" | "chevron-right" => "M9 5 16 12 9 19",
            "down" | "chevron-down" => "M5 9 12 16 19 9",
            "refresh" => {
                "M3 10A9 9 0 0 1 19 6L21 9 M21 3V9H15 M21 14A9 9 0 0 1 5 18L3 15 M3 21V15H9"
            }
            "folder" => "M2 5Q2 3 4 3H9L12 6H20Q22 6 22 8V18Q22 20 20 20H4Q2 20 2 18Z",
            "box" => "M3 7 12 2 21 7V17L12 22 3 17Z M3 7 12 12 21 7 M12 12V22 M7 4.8 16 9.8",
            "globe" => {
                "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12 M2 12H22 M12 2C6 7 6 17 12 22C18 17 18 7 12 2Z"
            }
            "shield" => "M3 5 12 2 21 5V12Q21 18 12 22Q3 18 3 12Z M8 12 11 15 16 9",
            "plug" => "M8 2V7 M16 2V7 M4 7H20 M6 7V12A6 6 0 0 0 18 12V7 M12 18V22",
            "puzzle" => {
                "M3 4H9A3 3 0 1 1 15 4H20V10A3 3 0 1 1 20 16V21H14A3 3 0 1 0 8 21H3V15A3 3 0 1 0 3 9Z"
            }
            "copy" => "M3 7H17V21H3Z M7 3H21V17",
            "external" => "M10 4H3V21H20V14 M14 3H21V10 M21 3 10 14",
            "edit" => "M3 21 4 16 17 3 21 7 8 20Z M14 6 18 10",
            "search" => "M18 10A8 8 0 1 1 2 10A8 8 0 1 1 18 10 M16 16 22 22",
            "download" => "M12 2V15 M7 10 12 15 17 10 M3 13V21H21V13",
            "check" => "M3 12 9 18 21 5",
            "more" => "M4 12h.3 M12 12h.3 M20 12h.3",
            "pause" => "M8 5V19 M16 5V19",
            "play" => "M5 3 20 12 5 21Z",
            "stop" | "window-maximize" => "M4 4H20V20H4Z",
            "plus" => "M3 12H21 M12 3V21",
            "minus" | "window-minimize" => "M4 12H20",
            "window-restore" => "M4 8H16V20H4Z M8 5H20V16",
            "window-close" | "x" => "M5 5 19 19 M19 5 5 19",
            "circle-x" => "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12 M9 9 15 15 M15 9 9 15",
            "brand" => "M4 1 18 2 23 11 17 20 2 23 9 16 15 15 17 11 14 7 9 6 7 16 1 22Z",
            _ => return Ok(None),
        };
        let fill = if matches!(key, "play" | "brand") {
            "black"
        } else {
            "none"
        };
        let stroke = match key {
            "more" => 3.8,
            "brand" => 0.,
            _ => 1.8,
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{lines}" fill="{fill}" stroke="black" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }
}

pub(super) struct Artwork {
    pub home: Arc<RenderImage>,
    pub saves: Arc<RenderImage>,
    pub resources: Arc<RenderImage>,
    pub client: Arc<RenderImage>,
    pub server: Arc<RenderImage>,
}

fn into_bgra(mut pixels: image::RgbaImage) -> image::RgbaImage {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    pixels
}

pub(super) fn console(cx: &App) -> Result<Arc<RenderImage>> {
    // GPUI 0.2.2 的 SVG 解码分支返回 RGBA，Windows 的图像纹理使用 BGRA。
    let svg = Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../resources/console.svg").to_vec(),
    );
    let rendered = svg.to_image_data(cx.svg_renderer())?;
    let size = rendered.size(0);
    let pixels = image::RgbaImage::from_raw(
        size.width.0 as u32,
        size.height.0 as u32,
        rendered
            .as_bytes(0)
            .context("控制台插画没有可用帧")?
            .to_vec(),
    )
    .context("控制台插画尺寸无效")?;
    Ok(Arc::new(RenderImage::new([image::Frame::new(into_bgra(
        pixels,
    ))])))
}

impl Artwork {
    pub fn load() -> Result<Self> {
        let sheet = into_bgra(
            image::load_from_memory(include_bytes!("../../resources/panorama.png"))?.into_rgba8(),
        );
        let strip = |y, bottom| {
            let data =
                image::imageops::crop_imm(&sheet, 0, y, sheet.width(), bottom - y).to_image();
            Arc::new(RenderImage::new([image::Frame::new(data)]))
        };
        Ok(Self {
            home: strip(0, 468),
            saves: strip(89, 364),
            resources: strip(470, 715),
            client: strip(718, 970),
            server: strip(972, sheet.height()),
        })
    }
}

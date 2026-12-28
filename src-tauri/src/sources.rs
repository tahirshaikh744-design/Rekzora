use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use xcap::{Monitor, Window};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSource {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String, // "screen" | "window"
    pub name: String,
    pub thumbnail: Option<String>,
    pub app_icon: Option<String>,
    pub bounds: Option<DisplayBounds>,
    pub scale_factor: f32,
    pub primary: bool,
}

fn rgba_to_jpeg_data_url(
    img: &image::RgbaImage,
    max_w: u32,
    max_h: u32,
    quality: u8,
) -> Option<String> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let scale = (max_w as f32 / img.width() as f32)
        .min(max_h as f32 / img.height() as f32)
        .min(1.0);
    let tw = ((img.width() as f32 * scale).round() as u32).max(2);
    let th = ((img.height() as f32 * scale).round() as u32).max(2);
    let resized = image::imageops::resize(img, tw, th, FilterType::Triangle);
    let rgb = image::DynamicImage::ImageRgba8(resized).to_rgb8();

    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out);
    Some(format!("data:image/jpeg;base64,{b64}"))
}

fn logical_monitor_bounds(m: &Monitor, scale_factor: f32) -> DisplayBounds {
    let sf = if scale_factor > 0.0 {
        scale_factor as f64
    } else {
        1.0
    };
    DisplayBounds {
        x: ((m.x().unwrap_or(0) as f64) / sf).round() as i32,
        y: ((m.y().unwrap_or(0) as f64) / sf).round() as i32,
        width: (((m.width().unwrap_or(1920) as f64) / sf).round() as u32).max(1),
        height: (((m.height().unwrap_or(1080) as f64) / sf).round() as u32).max(1),
    }
}

/// Enumerate all screens and visible windows across Windows, macOS, and Linux.
pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    let mut out = Vec::new();

    // 1. Monitors (screens first, matching Electron behavior; bounds in logical px)
    if let Ok(monitors) = Monitor::all() {
        for (idx, m) in monitors.into_iter().enumerate() {
            let id = m.id().unwrap_or(idx as u32);
            let name = m
                .name()
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("Display {}", idx + 1));
            let scale_factor = m.scale_factor().unwrap_or(1.0);
            let bounds = logical_monitor_bounds(&m, scale_factor);
            let primary = m.is_primary().unwrap_or(idx == 0);
            let thumbnail = m
                .capture_image()
                .ok()
                .and_then(|img| rgba_to_jpeg_data_url(&img, 448, 252, 68));

            out.push(CaptureSource {
                id: format!("screen:{id}"),
                kind: "screen".into(),
                name,
                thumbnail,
                app_icon: None,
                bounds: Some(bounds),
                scale_factor,
                primary,
            });
        }
    }

    // 2. Visible top-level windows
    if let Ok(windows) = Window::all() {
        for w in windows {
            if w.is_minimized().unwrap_or(false) {
                continue;
            }
            let title = w.title().unwrap_or_default();
            if title.trim().is_empty() || title == "Rekzora" {
                continue;
            }
            let width = w.width().unwrap_or(0);
            let height = w.height().unwrap_or(0);
            if width < 64 || height < 64 {
                continue;
            }
            let id = w.id().unwrap_or(0);
            let thumbnail = w
                .capture_image()
                .ok()
                .and_then(|img| rgba_to_jpeg_data_url(&img, 448, 252, 65));

            out.push(CaptureSource {
                id: format!("window:{id}"),
                kind: "window".into(),
                name: title,
                thumbnail,
                app_icon: None,
                bounds: None,
                scale_factor: 1.0,
                primary: false,
            });
        }
    }

    Ok(out)
}

/// Fast path for F9 hotkey quick-start: primary monitor metadata only, no thumbnails.
pub fn primary_screen_fast() -> Option<CaptureSource> {
    let monitors = Monitor::all().ok()?;
    let (idx, m) = monitors
        .iter()
        .enumerate()
        .find(|(_, m)| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first().map(|m| (0, m)))?;

    let id = m.id().unwrap_or(idx as u32);
    let name = format!("Display {}", idx + 1);
    let scale_factor = m.scale_factor().unwrap_or(1.0);
    let bounds = logical_monitor_bounds(m, scale_factor);
    Some(CaptureSource {
        id: format!("screen:{id}"),
        kind: "screen".into(),
        name,
        thumbnail: None,
        app_icon: None,
        bounds: Some(bounds),
        scale_factor,
        primary: true,
    })
}

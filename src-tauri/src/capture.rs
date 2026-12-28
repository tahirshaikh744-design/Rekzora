use crate::manifest::{Manifest, ManifestStore};
use crate::webm_muxer::WebmMuxer;
use base64::Engine;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use opus1::{Application, Channels, OpusEncoder, SampleRate};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vp8_encoder::{Encoder as Vp8Encoder, EncoderConfig as Vp8Config, Picture};
use xcap::{Monitor, Window};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayBoundsIn {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureConfig {
    pub source_id: String,
    pub source_type: String, // "screen" | "window" | "region"
    pub source_name: Option<String>,
    pub display_bounds: Option<DisplayBoundsIn>,
    pub region: Option<RegionRect>,
    pub fps: u32,
    pub quality: String,
    pub resolution: String,
    pub mic: bool,
    pub sys_audio: bool,
    pub webcam: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSummary {
    pub duration_ms: u64,
    pub bytes: u64,
    pub chunks: u64,
    pub write_errors: u64,
    pub thumb: Option<String>,
    pub width: u32,
    pub height: u32,
    pub system_audio: bool,
    pub mic: bool,
}

pub struct ActiveCapture {
    pub recording_id: String,
    pub config: CaptureConfig,
    pub paused: Arc<AtomicBool>,
    pub stop_flag: Arc<AtomicBool>,
    pub elapsed_ms: Arc<AtomicU64>,
    pub join_handle: Option<JoinHandle<Result<CaptureSummary, String>>>,
}

fn even(n: u32) -> u32 {
    let n = n.max(2);
    if n % 2 == 1 {
        n - 1
    } else {
        n
    }
}

fn resolution_cap(res: &str) -> u32 {
    match res {
        "240p" => 426,
        "360p" => 640,
        "480p" => 854,
        "720p" => 1280,
        "1080p" => 1920,
        "1440p" => 2560,
        "2160p" => 3840,
        _ => 1920, // "auto": real-time 1080p ceiling for smooth pure-Rust VP8
    }
}

fn compute_bitrate(quality: &str, w: u32, h: u32) -> u32 {
    let base: f64 = match quality {
        "low" => 2_500_000.0,
        "medium" => 5_500_000.0,
        "high" => 10_000_000.0,
        "ultra" => 18_000_000.0,
        _ => 6_000_000.0,
    };
    let factor = ((w as f64) * (h as f64)) / (1920.0 * 1080.0);
    (base * factor.max(0.4)).clamp(1_200_000.0, 32_000_000.0).round() as u32
}

/// Fast packed RGBA -> I420 conversion into a single reusable `Vec<u8>`.
fn rgba_into_i420(rgba: &[u8], w: usize, h: usize, i420: &mut Vec<u8>) {
    let y_len = w * h;
    let uv_w = w / 2;
    let uv_h = h / 2;
    let uv_len = uv_w * uv_h;
    i420.resize(y_len + 2 * uv_len, 0);

    let (y_plane, uv_planes) = i420.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);
    let row_stride = w * 4;

    for row in 0..h {
        let src_row = &rgba[row * row_stride..(row + 1) * row_stride];
        let y_row = &mut y_plane[row * w..(row + 1) * w];
        if (row & 1) == 0 {
            let uv_row_off = (row / 2) * uv_w;
            let u_row = &mut u_plane[uv_row_off..uv_row_off + uv_w];
            let v_row = &mut v_plane[uv_row_off..uv_row_off + uv_w];
            for (col, px) in src_row.chunks_exact(4).enumerate() {
                let r = px[0] as i32;
                let g = px[1] as i32;
                let b = px[2] as i32;
                y_row[col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
                if (col & 1) == 0 {
                    let c2 = col >> 1;
                    u_row[c2] =
                        (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                    v_row[c2] =
                        (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                }
            }
        } else {
            for (col, px) in src_row.chunks_exact(4).enumerate() {
                let r = px[0] as i32;
                let g = px[1] as i32;
                let b = px[2] as i32;
                y_row[col] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
            }
        }
    }
}

fn make_thumb(img: &image::RgbaImage) -> Option<String> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let tw = 480u32;
    let th = even(((tw as f32) * (img.height() as f32 / img.width() as f32)).round() as u32);
    let resized = image::imageops::resize(img, tw, th, FilterType::Triangle);
    let rgb = image::DynamicImage::ImageRgba8(resized).to_rgb8();
    let mut buf = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut buf, 55);
    enc.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    Some(format!("data:image/jpeg;base64,{b64}"))
}

enum TargetCapture {
    Screen(Monitor),
    Win(Window),
}

impl TargetCapture {
    fn open(source_id: &str) -> Result<Self, String> {
        if let Some(id_str) = source_id.strip_prefix("screen:") {
            let target_id: u32 = id_str.parse().unwrap_or(0);
            let monitors = Monitor::all().map_err(|e| format!("enumerate monitors: {e}"))?;
            let found = monitors
                .into_iter()
                .find(|m| m.id().unwrap_or(u32::MAX) == target_id)
                .or_else(|| Monitor::all().ok().and_then(|mut v| v.pop()));
            return found
                .map(TargetCapture::Screen)
                .ok_or_else(|| "Selected monitor not found".into());
        }
        if let Some(id_str) = source_id.strip_prefix("window:") {
            let target_id: u32 = id_str.parse().unwrap_or(0);
            let windows = Window::all().map_err(|e| format!("enumerate windows: {e}"))?;
            let found = windows
                .into_iter()
                .find(|w| w.id().unwrap_or(u32::MAX) == target_id);
            return found
                .map(TargetCapture::Win)
                .ok_or_else(|| "Selected window is no longer available".into());
        }
        Err("Invalid capture source id".into())
    }

    fn capture(&self) -> Result<image::RgbaImage, String> {
        match self {
            TargetCapture::Screen(m) => m.capture_image().map_err(|e| e.to_string()),
            TargetCapture::Win(w) => w.capture_image().map_err(|e| e.to_string()),
        }
    }
}

fn push_resampled_stereo<T, F>(
    data: &[T],
    channels: usize,
    src_rate: f64,
    gain: f32,
    ring: &Arc<Mutex<VecDeque<f32>>>,
    to_f32: F,
) where
    F: Fn(&T) -> f32,
{
    let ch = channels.max(1);
    let frames = data.len() / ch;
    if frames == 0 {
        return;
    }
    let ratio = 48000.0 / src_rate.max(8000.0);
    let out_frames = ((frames as f64) * ratio).round() as usize;
    let Ok(mut q) = ring.lock() else {
        return;
    };
    for i in 0..out_frames {
        let src_i = (((i as f64) / ratio) as usize).min(frames - 1);
        let l = (to_f32(&data[src_i * ch]) * gain).clamp(-1.0, 1.0);
        let r = if ch > 1 {
            (to_f32(&data[src_i * ch + 1]) * gain).clamp(-1.0, 1.0)
        } else {
            l
        };
        if q.len() < 48000 * 4 {
            q.push_back(l);
            q.push_back(r);
        }
    }
}

fn build_capture_stream(
    device: &cpal::Device,
    cfg: cpal::SupportedStreamConfig,
    gain: f32,
    ring: Arc<Mutex<VecDeque<f32>>>,
    paused: Arc<AtomicBool>,
) -> Option<cpal::Stream> {
    let src_rate = cfg.sample_rate() as f64;
    let channels = cfg.channels() as usize;
    let fmt = cfg.sample_format();
    let stream_cfg: cpal::StreamConfig = cfg.into();

    let stream = match fmt {
        cpal::SampleFormat::F32 => {
            let r = ring.clone();
            let p = paused.clone();
            device
                .build_input_stream(
                    stream_cfg,
                    move |data: &[f32], _| {
                        if !p.load(Ordering::Relaxed) {
                            push_resampled_stereo(data, channels, src_rate, gain, &r, |&s| s);
                        }
                    },
                    |_| {},
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::I16 => {
            let r = ring.clone();
            let p = paused.clone();
            device
                .build_input_stream(
                    stream_cfg,
                    move |data: &[i16], _| {
                        if !p.load(Ordering::Relaxed) {
                            push_resampled_stereo(data, channels, src_rate, gain, &r, |&s| {
                                s as f32 / 32768.0
                            });
                        }
                    },
                    |_| {},
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::I32 => {
            let r = ring.clone();
            let p = paused.clone();
            device
                .build_input_stream(
                    stream_cfg,
                    move |data: &[i32], _| {
                        if !p.load(Ordering::Relaxed) {
                            push_resampled_stereo(data, channels, src_rate, gain, &r, |&s| {
                                (s as f64 / 2147483648.0) as f32
                            });
                        }
                    },
                    |_| {},
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::U16 => {
            let r = ring.clone();
            let p = paused.clone();
            device
                .build_input_stream(
                    stream_cfg,
                    move |data: &[u16], _| {
                        if !p.load(Ordering::Relaxed) {
                            push_resampled_stereo(data, channels, src_rate, gain, &r, |&s| {
                                (s as f32 - 32768.0) / 32768.0
                            });
                        }
                    },
                    |_| {},
                    None,
                )
                .ok()?
        }
        _ => return None,
    };
    stream.play().ok()?;
    Some(stream)
}

fn start_mic_stream(
    ring: Arc<Mutex<VecDeque<f32>>>,
    paused: Arc<AtomicBool>,
) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let device = host.default_input_device()?;
    let cfg = device.default_input_config().ok()?;
    build_capture_stream(&device, cfg, 0.95, ring, paused)
}

/// On Windows, `cpal` transparently enables WASAPI loopback when opening an
/// input stream on the default output device. Returns `None` gracefully on
/// platforms without output-device loopback (macOS/Linux without monitor input).
#[allow(unused_variables)]
fn start_sys_loopback_stream(
    ring: Arc<Mutex<VecDeque<f32>>>,
    paused: Arc<AtomicBool>,
) -> Option<cpal::Stream> {
    #[cfg(target_os = "windows")]
    {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let cfg = device.default_output_config().ok()?;
        build_capture_stream(&device, cfg, 1.0, ring, paused)
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Start native cross-platform capture & real-time WebM (VP8 + Opus) encoding.
pub fn start_capture(
    recording_id: String,
    temp_path: PathBuf,
    manifest_dir: PathBuf,
    config: CaptureConfig,
    on_tick: Box<dyn Fn(u64, bool) + Send + 'static>,
) -> Result<ActiveCapture, String> {
    let paused = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let elapsed_ms = Arc::new(AtomicU64::new(0));

    let p_clone = paused.clone();
    let s_clone = stop_flag.clone();
    let e_clone = elapsed_ms.clone();
    let cfg_clone = config.clone();
    let rec_id_clone = recording_id.clone();

    // Probe target on caller's blocking task so missing/invalid sources fail immediately.
    let (fw, fh) = {
        let probe = TargetCapture::open(&config.source_id)?;
        let first_frame = probe.capture()?;
        (first_frame.width(), first_frame.height())
    };
    if fw < 2 || fh < 2 {
        return Err("Capture source returned an empty frame".into());
    }

    let handle = thread::Builder::new()
        .name("rekzora-capture".into())
        .spawn(move || {
            let target = TargetCapture::open(&cfg_clone.source_id)?;
            let fps = cfg_clone.fps.clamp(24, 60);

            // Compute crop rectangle in physical source pixels
            let (sx, sy, sw, sh) = if cfg_clone.source_type == "region" {
                if let (Some(db), Some(r)) = (&cfg_clone.display_bounds, &cfg_clone.region) {
                    let scale = if db.width > 0.0 {
                        fw as f64 / db.width
                    } else {
                        1.0
                    };
                    let x = (r.x * scale).round().max(0.0).min((fw - 2) as f64) as u32;
                    let y = (r.y * scale).round().max(0.0).min((fh - 2) as f64) as u32;
                    let w = even(((r.w * scale).round() as u32).min(fw - x));
                    let h = even(((r.h * scale).round() as u32).min(fh - y));
                    (x, y, w, h)
                } else {
                    (0, 0, even(fw), even(fh))
                }
            } else {
                (0, 0, even(fw), even(fh))
            };

            let cap = resolution_cap(&cfg_clone.resolution);
            let out_scale = (cap as f32 / sw.max(sh) as f32).min(1.0);
            let out_w = even((sw as f32 * out_scale).round() as u32).max(64);
            let out_h = even((sh as f32 * out_scale).round() as u32).max(64);

            // Audio setup: mic + Windows system loopback -> Opus 48kHz stereo
            let mic_ring = Arc::new(Mutex::new(VecDeque::<f32>::new()));
            let sys_ring = Arc::new(Mutex::new(VecDeque::<f32>::new()));
            let mic_stream = if cfg_clone.mic {
                start_mic_stream(mic_ring.clone(), p_clone.clone())
            } else {
                None
            };
            let sys_stream = if cfg_clone.sys_audio {
                start_sys_loopback_stream(sys_ring.clone(), p_clone.clone())
            } else {
                None
            };
            let mic_ok = mic_stream.is_some();
            let sys_ok = sys_stream.is_some();
            let mut opus_enc = if mic_ok || sys_ok {
                OpusEncoder::new(SampleRate::Hz48000, Channels::Stereo, Application::Audio).ok()
            } else {
                None
            };
            let has_audio = opus_enc.is_some();

            // Pure-Rust real-time VP8 encoder (zero lookahead: 1 frame in -> 1 packet out)
            let bitrate = compute_bitrate(&cfg_clone.quality, out_w, out_h);
            let mut vp8_cfg = Vp8Config::new(out_w, out_h, fps, bitrate);
            vp8_cfg.max_bitrate_bps = bitrate.saturating_mul(3);
            vp8_cfg = vp8_cfg.with_keyframe_interval(Some(fps * 2));
            let mut vp8_enc = Vp8Encoder::new(vp8_cfg)
                .map_err(|e| format!("VP8 encoder init failed: {e}"))?;

            let file = File::create(&temp_path)
                .map_err(|e| format!("Could not create temp recording file: {e}"))?;
            let mut muxer = WebmMuxer::new(BufWriter::new(file), out_w, out_h, has_audio);
            muxer
                .write_header()
                .map_err(|e| format!("WebM header write failed: {e}"))?;

            let manifest_store = ManifestStore::new(manifest_dir);
            let temp_name = temp_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("rec.webm")
                .to_string();

            let mut thumb: Option<String> = None;
            let frame_interval = Duration::from_secs_f64(1.0 / fps as f64);
            let mut last_tick_emit = Instant::now();
            let mut last_manifest_at = Instant::now();
            let mut active_elapsed = Duration::ZERO;
            let mut last_step = Instant::now();
            let mut write_errors = 0u64;
            let mut audio_ts_ms = 0u64;
            let mut last_video_ts_ms: Option<u64> = None;
            let mut opus_out = vec![0u8; 4000];
            let mut i420_buf = Vec::<u8>::new();
            let mut frame_index = 0u64;

            loop {
                let iter_start = Instant::now();
                let is_paused = p_clone.load(Ordering::Relaxed);
                let dt = iter_start.saturating_duration_since(last_step);
                last_step = iter_start;

                if !is_paused {
                    if frame_index > 0 {
                        active_elapsed += dt;
                    }
                    let raw_ts = active_elapsed.as_millis() as u64;
                    let v_ts = match last_video_ts_ms {
                        Some(prev) if raw_ts <= prev => prev + 1,
                        _ => raw_ts,
                    };
                    e_clone.store(v_ts, Ordering::Relaxed);

                    if let Ok(raw) = target.capture() {
                        let cropped =
                            if sx == 0 && sy == 0 && sw == raw.width() && sh == raw.height() {
                                raw
                            } else {
                                let cw = sw.min(raw.width().saturating_sub(sx)).max(2);
                                let ch = sh.min(raw.height().saturating_sub(sy)).max(2);
                                image::imageops::crop_imm(&raw, sx, sy, cw, ch).to_image()
                            };
                        let scaled = if cropped.width() == out_w && cropped.height() == out_h {
                            cropped
                        } else {
                            image::imageops::resize(&cropped, out_w, out_h, FilterType::Triangle)
                        };
                        if thumb.is_none() {
                            thumb = make_thumb(&scaled);
                        }

                        rgba_into_i420(scaled.as_raw(), out_w as usize, out_h as usize, &mut i420_buf);
                        if let Some(pic) = Picture::from_i420(&i420_buf, out_w, out_h) {
                            let force_kf = frame_index == 0;
                            match vp8_enc.encode(&pic, force_kf) {
                                Ok(Some(pkt)) => {
                                    frame_index += 1;
                                    last_video_ts_ms = Some(v_ts);
                                    if muxer.write_block(1, v_ts, pkt.keyframe, &pkt.data).is_err()
                                    {
                                        write_errors += 1;
                                    }
                                }
                                Ok(None) => {
                                    // Rate control skipped frame; still count capture attempt
                                    frame_index += 1;
                                }
                                Err(_) => {}
                            }
                        }
                    }

                    // Drain 20ms stereo Opus frames synchronized to active elapsed clock
                    if let Some(ref mut enc) = opus_enc {
                        // Snap audio clock forward if silence/pause left it behind
                        if audio_ts_ms + 60 < v_ts {
                            audio_ts_ms = v_ts;
                        }
                        loop {
                            // Never let audio race ahead of video clock (prevents backwards clusters)
                            if audio_ts_ms > v_ts.saturating_add(40) {
                                break;
                            }
                            let mut mixed = [0.0f32; 1920];
                            let got_mic = if mic_ok {
                                let mut q = mic_ring.lock().unwrap();
                                if q.len() >= 1920 {
                                    for (dst, src) in mixed.iter_mut().zip(q.drain(0..1920)) {
                                        *dst = src;
                                    }
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            let got_sys = if sys_ok {
                                let mut q = sys_ring.lock().unwrap();
                                if q.len() >= 1920 {
                                    for (dst, src) in mixed.iter_mut().zip(q.drain(0..1920)) {
                                        *dst = (*dst + src).clamp(-1.0, 1.0);
                                    }
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };

                            if !got_mic && !got_sys {
                                break;
                            }

                            if let Ok(len) = enc.encode(&mixed, 960, &mut opus_out) {
                                if len > 0 {
                                    if muxer
                                        .write_block(2, audio_ts_ms, true, &opus_out[..len])
                                        .is_err()
                                    {
                                        write_errors += 1;
                                    }
                                    audio_ts_ms += 20;
                                }
                            }
                        }
                    }

                    // Periodic manifest + disk sync for genuine crash recovery
                    if last_manifest_at.elapsed() >= Duration::from_secs(2) {
                        last_manifest_at = Instant::now();
                        let _ = muxer.writer_mut().flush();
                        let _ = muxer.writer_mut().get_ref().sync_data();
                        let mut m = Manifest::new(rec_id_clone.clone(), temp_name.clone());
                        m.bytes_committed = muxer.bytes_written();
                        m.chunks_committed = muxer.clusters_written();
                        m.write_failures = write_errors;
                        m.last_write_at = now_ms();
                        let _ = manifest_store.save_now(&m);
                    }
                }

                if s_clone.load(Ordering::Relaxed) {
                    break;
                }

                if last_tick_emit.elapsed() >= Duration::from_millis(500) {
                    last_tick_emit = Instant::now();
                    on_tick(e_clone.load(Ordering::Relaxed) / 1000, is_paused);
                }

                let spent = iter_start.elapsed();
                if spent < frame_interval {
                    thread::sleep(frame_interval - spent);
                }
            }

            drop(mic_stream);
            drop(sys_stream);
            let _ = muxer.finish();
            let _ = muxer.writer_mut().get_ref().sync_all();

            if frame_index == 0 {
                return Err(
                    "No video frames were captured from the selected source. Recording not saved."
                        .into(),
                );
            }

            Ok(CaptureSummary {
                duration_ms: last_video_ts_ms.unwrap_or(active_elapsed.as_millis() as u64),
                bytes: muxer.bytes_written(),
                chunks: muxer.clusters_written(),
                write_errors,
                thumb,
                width: out_w,
                height: out_h,
                system_audio: sys_ok,
                mic: mic_ok,
            })
        })
        .map_err(|e| format!("Could not spawn capture thread: {e}"))?;

    Ok(ActiveCapture {
        recording_id,
        config,
        paused,
        stop_flag,
        elapsed_ms,
        join_handle: Some(handle),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webm_check::check_webm;
    use vp8_decoder::Decoder as Vp8Decoder;

    #[test]
    fn vp8_and_opus_encode_mux_and_decode_roundtrip() {
        let (w, h) = (320u32, 240u32);
        let mut cfg = Vp8Config::new(w, h, 30, 1_500_000);
        cfg.max_bitrate_bps = 4_500_000;
        let mut enc = Vp8Encoder::new(cfg).unwrap();
        let mut opus = OpusEncoder::new(SampleRate::Hz48000, Channels::Stereo, Application::Audio).unwrap();

        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
            px[0] = ((i * 7) % 255) as u8;
            px[1] = ((i * 13) % 255) as u8;
            px[2] = ((i * 3) % 255) as u8;
            px[3] = 255;
        }
        let mut i420 = Vec::new();
        rgba_into_i420(&rgba, w as usize, h as usize, &mut i420);
        let pic = Picture::from_i420(&i420, w, h).unwrap();

        let mut webm_buf = Vec::new();
        let mut raw_packets = Vec::new();
        {
            let mut muxer = WebmMuxer::new(&mut webm_buf, w, h, true);
            muxer.write_header().unwrap();
            let mut opus_out = [0u8; 4000];
            let pcm = vec![0.05f32; 1920];
            for idx in 0..10u64 {
                let ts = idx * 33;
                if let Some(pkt) = enc.encode(&pic, idx == 0).unwrap() {
                    muxer.write_block(1, ts, pkt.keyframe, &pkt.data).unwrap();
                    raw_packets.push(pkt.data);
                }
                let olen = opus.encode(&pcm, 960, &mut opus_out).unwrap();
                muxer.write_block(2, ts, true, &opus_out[..olen]).unwrap();
            }
            muxer.finish().unwrap();
        }

        let chk = check_webm(&webm_buf);
        assert!(chk.valid, "invalid webm: {}", chk.reason);
        assert_eq!(raw_packets.len(), 10);

        let mut dec = Vp8Decoder::new();
        for pkt in raw_packets {
            let decoded = dec.decode(&pkt).expect("valid VP8 packet");
            let picture = decoded.expect("decoded picture");
            assert_eq!(picture.width, w);
            assert_eq!(picture.height, h);
        }
    }
}

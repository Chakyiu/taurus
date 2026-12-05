//! Burning subtitle cues into video frames while they are re-encoded.

use std::collections::HashMap;
use std::io::Read as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{ChildStderr, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result, bail};
use cosmic_text::{
    Align, Attrs, Buffer, Color, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap,
};

use crate::media::Probe;
use crate::subs;

pub(crate) fn burn_subtitles(
    ffmpeg: &Path,
    video: &Path,
    script: &str,
    dest: &Path,
    probed: &Probe,
    duration_ms: i64,
    cancel: &Arc<AtomicBool>,
    progress: &mut impl FnMut(f32),
) -> Result<()> {
    let mut cues = subs::parse("video.srt", script)?;
    cues.sort_by_key(|s| s.in_ms);
    let (raw_w, raw_h) = probed
        .video_size
        .filter(|(w, h)| *w >= 2 && *h >= 2)
        .context("ffmpeg could not tell this video's size")?;
    let (width, height) = (raw_w & !1, raw_h & !1);
    let rate = probed.frame_rate.unwrap_or((30, 1));
    let rate_arg = format!("{}/{}", rate.0, rate.1);
    let size_arg = format!("{width}x{height}");
    let frame_len = width as usize * height as usize * 4;
    if frame_len == 0 {
        bail!("ffmpeg could not tell this video's size");
    }

    let mut decoder = Command::new(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-v", "error", "-i"])
        .arg(video)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &format!("scale=trunc(iw/2)*2:trunc(ih/2)*2,fps={rate_arg}"),
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting the video decoder")?;

    let copy_audio = probed
        .audio
        .iter()
        .all(|a| matches!(a.codec.as_str(), "aac" | "mp3" | "ac3" | "eac3"));
    let mut encoder = Command::new(ffmpeg);
    encoder
        .args([
            "-hide_banner",
            "-nostdin",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &size_arg,
            "-framerate",
            &rate_arg,
            "-i",
            "pipe:0",
            "-i",
        ])
        .arg(video)
        .args(["-map", "0:v:0", "-map", "1:a?"])
        .args([
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p",
        ]);
    if copy_audio {
        encoder.args(["-c:a", "copy"]);
    } else {
        encoder.args(["-c:a", "aac"]);
    }
    if let Some((n, d)) = probed.pixel_aspect.filter(|a| *a != (1, 1)) {
        encoder.args(["-vf", &format!("setsar={n}/{d}")]);
    }
    let mut encoder = encoder
        .args(["-movflags", "+faststart", "-nostats", "-f", "mp4"])
        .arg(dest)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting the video encoder")?;

    let decoder_err = drain(decoder.stderr.take());
    let encoder_err = drain(encoder.stderr.take());
    let mut decoded = decoder.stdout.take().context("reading decoded frames")?;
    let mut encoded = encoder.stdin.take().context("writing encoded frames")?;

    let mut renderer = CueRenderer::new(width as usize, height as usize);
    let mut rendered: HashMap<usize, RenderedCue> = HashMap::new();
    let mut frame = vec![0u8; frame_len];
    let mut index = 0u64;
    let total = (duration_ms > 0)
        .then(|| ((duration_ms as u128 * rate.0 as u128) / (rate.1 as u128 * 1000)).max(1) as u64);
    let mut write_error = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = decoder.kill();
            let _ = encoder.kill();
            let _ = decoder.wait();
            let _ = encoder.wait();
            let _ = decoder_err.join();
            let _ = encoder_err.join();
            bail!("cancelled");
        }
        match decoded.read_exact(&mut frame) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => {
                write_error = Some(e);
                break;
            }
        }
        let time_ms = (index as u128 * rate.1 as u128 * 1000 / rate.0 as u128) as i64;
        let active: Vec<_> = cues
            .iter()
            .enumerate()
            .filter(|(_, c)| c.in_ms <= time_ms && time_ms < c.out_ms)
            .map(|(i, _)| i)
            .collect();
        for i in &active {
            if !rendered.contains_key(i)
                && let Some(image) = renderer.render(&cues[*i].orig)
            {
                rendered.insert(*i, image);
            }
        }
        overlay_active(
            &mut frame,
            width as usize,
            height as usize,
            &active,
            &rendered,
        );
        rendered.retain(|i, _| cues[*i].out_ms > time_ms);
        if let Err(e) = encoded.write_all(&frame) {
            write_error = Some(e);
            break;
        }
        index += 1;
        if let Some(total) = total {
            progress((index as f32 / total as f32).clamp(0.0, 0.99));
        }
    }
    drop(encoded);
    if write_error.is_some() {
        let _ = decoder.kill();
    }
    let decoder_status = decoder.wait().context("waiting for the video decoder")?;
    let encoder_status = encoder.wait().context("waiting for the video encoder")?;
    let decoder_err = decoder_err.join().unwrap_or_default();
    let encoder_err = encoder_err.join().unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    if !decoder_status.success() {
        bail!(
            "{}",
            last_line(&decoder_err).unwrap_or_else(|| "ffmpeg could not read the video".into())
        );
    }
    if !encoder_status.success() {
        bail!(
            "{}",
            last_line(&encoder_err).unwrap_or_else(|| "ffmpeg could not write the video".into())
        );
    }
    if let Some(e) = write_error {
        return Err(e).context("passing frames to the video encoder");
    }
    Ok(())
}

fn drain(stderr: Option<ChildStderr>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_end(&mut buf);
        }
        buf
    })
}

fn last_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .next_back()
        .map(str::to_string)
}

struct RenderedCue {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

struct CueRenderer {
    font_system: FontSystem,
    swash: SwashCache,
    font_size: f32,
    max_width: usize,
}

impl CueRenderer {
    fn new(width: usize, height: usize) -> Self {
        let font_size = (height as f32 / 22.0).clamp(16.0, 52.0);
        Self {
            font_system: FontSystem::new(),
            swash: SwashCache::new(),
            font_size,
            max_width: (width as f32 * 0.86).max(32.0) as usize,
        }
    }

    fn render(&mut self, text: &str) -> Option<RenderedCue> {
        let metrics = Metrics::new(self.font_size, self.font_size * 1.25);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_wrap(&mut self.font_system, Wrap::WordOrGlyph);
        buffer.set_size(&mut self.font_system, Some(self.max_width as f32), None);
        let attrs = Attrs::new().weight(Weight::SEMIBOLD);
        buffer.set_rich_text(
            &mut self.font_system,
            [(text, attrs.clone())],
            &attrs,
            Shaping::Advanced,
            Some(Align::Center),
        );
        buffer.shape_until_scroll(&mut self.font_system, true);
        let text_height = buffer
            .layout_runs()
            .map(|run| run.line_top + run.line_height)
            .fold(0.0f32, f32::max);
        if text_height <= 0.0 {
            return None;
        }

        let pad = self.font_size.ceil() as usize;
        let width = self.max_width + pad * 2;
        let height = text_height.ceil() as usize + pad * 2;
        let mut rgba = vec![0u8; width * height * 4];
        let black = Color::rgba(0, 0, 0, 220);
        let white = Color::rgb(255, 255, 255);
        let radius = (self.font_size / 18.0).round().max(1.0) as i32;
        let pad = pad as i32;
        for (dx, dy) in [
            (-radius, 0),
            (radius, 0),
            (0, -radius),
            (0, radius),
            (-radius, -radius),
            (radius, -radius),
            (-radius, radius),
            (radius, radius),
        ] {
            buffer.draw(
                &mut self.font_system,
                &mut self.swash,
                black,
                |x, y, _, _, color| {
                    blend_pixel(&mut rgba, width, x + pad + dx, y + pad + dy, color);
                },
            );
        }
        buffer.draw(
            &mut self.font_system,
            &mut self.swash,
            white,
            |x, y, _, _, color| {
                blend_pixel(&mut rgba, width, x + pad, y + pad, color);
            },
        );
        trim(&rgba, width, height)
    }
}

fn overlay_active(
    frame: &mut [u8],
    width: usize,
    height: usize,
    active: &[usize],
    rendered: &HashMap<usize, RenderedCue>,
) {
    if active.is_empty() {
        return;
    }
    let margin = ((height as f32 * 0.045).round() as usize).max(10);
    let gap = 8;
    let mut bottom = height.saturating_sub(margin);
    for i in active {
        let Some(cue) = rendered.get(i) else { continue };
        if cue.width > width || cue.height > bottom {
            continue;
        }
        let x = (width - cue.width) / 2;
        let y = bottom - cue.height;
        blend_rgba(frame, width, height, x, y, cue);
        bottom = y.saturating_sub(gap);
        if bottom == 0 {
            break;
        }
    }
}

fn blend_rgba(
    frame: &mut [u8],
    stride: usize,
    height: usize,
    left: usize,
    top: usize,
    cue: &RenderedCue,
) {
    for cy in 0..cue.height {
        let y = top + cy;
        if y >= height {
            break;
        }
        for cx in 0..cue.width {
            let si = (cy * cue.width + cx) * 4;
            let alpha = cue.rgba[si + 3];
            if alpha == 0 {
                continue;
            }
            let di = (y * stride + left + cx) * 4;
            blend_channel(frame, di, cue.rgba[si], alpha);
            blend_channel(frame, di + 1, cue.rgba[si + 1], alpha);
            blend_channel(frame, di + 2, cue.rgba[si + 2], alpha);
        }
    }
}

fn blend_channel(frame: &mut [u8], index: usize, src: u8, alpha: u8) {
    let inv = 255 - alpha as u16;
    frame[index] = ((src as u16 * alpha as u16 + frame[index] as u16 * inv + 127) / 255) as u8;
}

fn blend_pixel(rgba: &mut [u8], stride: usize, x: i32, y: i32, color: Color) {
    if x < 0 || y < 0 || x as usize >= stride {
        return;
    }
    let index = (y as usize * stride + x as usize) * 4;
    if index + 3 >= rgba.len() {
        return;
    }
    let (r, g, b, a) = color.as_rgba_tuple();
    blend_channel(rgba, index, r, a);
    blend_channel(rgba, index + 1, g, a);
    blend_channel(rgba, index + 2, b, a);
    let inv = 255 - a as u16;
    rgba[index + 3] = (a as u16 + rgba[index + 3] as u16 * inv / 255).min(255) as u8;
}

fn trim(rgba: &[u8], width: usize, height: usize) -> Option<RenderedCue> {
    let mut left = width;
    let mut right = 0;
    let mut top = height;
    let mut bottom = 0;
    for y in 0..height {
        for x in 0..width {
            if rgba[(y * width + x) * 4 + 3] == 0 {
                continue;
            }
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    if left == width || top == height {
        return None;
    }
    let out_w = right - left + 1;
    let out_h = bottom - top + 1;
    let mut out = vec![0u8; out_w * out_h * 4];
    for y in 0..out_h {
        let src = ((top + y) * width + left) * 4;
        let dst = y * out_w * 4;
        out[dst..dst + out_w * 4].copy_from_slice(&rgba[src..src + out_w * 4]);
    }
    Some(RenderedCue {
        width: out_w,
        height: out_h,
        rgba: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_visible_cue_pixels() {
        let image = CueRenderer::new(320, 180)
            .render("你好")
            .expect("cue image");
        assert!(image.width > 10);
        assert!(image.height > 10);
        assert!(image.rgba.chunks_exact(4).any(|p| p[3] > 100));
    }

    #[test]
    fn blending_puts_white_over_a_dark_frame() {
        let mut frame = vec![20, 40, 80, 255];
        blend_channel(&mut frame, 0, 255, 255);
        blend_channel(&mut frame, 1, 255, 255);
        blend_channel(&mut frame, 2, 255, 255);
        assert_eq!(&frame[..3], &[255, 255, 255]);
    }
}

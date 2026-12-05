//! Reading videos through ffprobe and ffmpeg. Apps started from Finder do not
//! inherit the shell's PATH, so the usual Homebrew locations are searched too.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

use crate::subs;

pub const SAMPLE_RATE: usize = 16_000;

pub fn tool(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn need(name: &str) -> Result<PathBuf> {
    tool(name)
        .ok_or_else(|| anyhow!("{name} is not installed. Install it with `brew install ffmpeg`"))
}

#[derive(Clone, Debug)]
pub struct SubTrack {
    pub stream: usize,
    pub codec: String,
    pub lang: Option<String>,
    pub title: Option<String>,
    /// Image subtitles (PGS, VobSub) cannot be read as text.
    pub text: bool,
    pub cues: Option<usize>,
    pub span_ms: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct AudioTrack {
    pub stream: usize,
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub lang: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub duration_ms: i64,
    pub video: Option<String>,
    /// Codec of `video` (`h264`, `hevc`, …) when there is a picture.
    pub video_codec: Option<String>,
    /// Display size after ffmpeg's rotation metadata is applied.
    pub video_size: Option<(u32, u32)>,
    /// Frame rate as a rational number (`numerator`, `denominator`).
    pub frame_rate: Option<(u32, u32)>,
    /// Pixel shape as a rational number (`numerator`, `denominator`).
    pub pixel_aspect: Option<(u32, u32)>,
    pub subs: Vec<SubTrack>,
    pub audio: Vec<AudioTrack>,
}

const TEXT_SUBS: &[&str] = &[
    "subrip", "srt", "ass", "ssa", "mov_text", "webvtt", "text", "tx3g",
];

pub fn probe(path: &Path) -> Result<Probe> {
    let out = Command::new(need("ffprobe")?)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .output()
        .context("running ffprobe")?;
    if !out.status.success() {
        bail!(
            "{}",
            first_line(&out.stderr).unwrap_or("ffprobe could not read this file".into())
        );
    }
    let v: Value = serde_json::from_slice(&out.stdout).context("reading ffprobe output")?;
    let mut probe = Probe {
        duration_ms: v["format"]["duration"]
            .as_str()
            .and_then(|d| d.parse::<f64>().ok())
            .map(|d| (d * 1000.0) as i64)
            .unwrap_or(0),
        ..Default::default()
    };
    for s in v["streams"].as_array().into_iter().flatten() {
        let stream = s["index"].as_u64().unwrap_or(0) as usize;
        let codec = s["codec_name"].as_str().unwrap_or("unknown").to_string();
        let tag = |k: &str| s["tags"][k].as_str().map(String::from);
        match s["codec_type"].as_str() {
            Some("video") if s["disposition"]["attached_pic"].as_u64() != Some(1) => {
                if probe.video.is_none() {
                    let w = s["width"].as_u64().unwrap_or(0) as u32;
                    let h = s["height"].as_u64().unwrap_or(0) as u32;
                    probe.video = Some(format!("{} {w}×{h}", video_codec_name(&codec)));
                    probe.video_codec = Some(codec);
                    probe.video_size = Some(display_size(w, h, rotation_degrees(s)));
                    probe.frame_rate = s["avg_frame_rate"]
                        .as_str()
                        .and_then(parse_rate)
                        .or_else(|| s["r_frame_rate"].as_str().and_then(parse_rate));
                    probe.pixel_aspect = s["sample_aspect_ratio"].as_str().and_then(parse_aspect);
                }
            }
            Some("audio") => probe.audio.push(AudioTrack {
                stream,
                codec,
                sample_rate: s["sample_rate"].as_str().and_then(|r| r.parse().ok()),
                channels: s["channels"].as_u64().map(|c| c as u32),
                lang: tag("language"),
            }),
            Some("subtitle") => probe.subs.push(SubTrack {
                stream,
                text: TEXT_SUBS.contains(&codec.as_str()),
                codec,
                lang: tag("language"),
                title: tag("title"),
                cues: None,
                span_ms: None,
            }),
            _ => {}
        }
    }
    // Subtitle payloads are read only after the user picks a track. Extracting
    // every text track here made the probe duplicate the chosen-track work.
    Ok(probe)
}

fn parse_rate(raw: &str) -> Option<(u32, u32)> {
    let (n, d) = raw.split_once('/')?;
    let n = n.parse::<u32>().ok()?;
    let d = d.parse::<u32>().ok()?;
    (n > 0 && d > 0).then_some((n, d))
}

fn parse_aspect(raw: &str) -> Option<(u32, u32)> {
    let (n, d) = raw.split_once(':')?;
    let n = n.parse::<u32>().ok()?;
    let d = d.parse::<u32>().ok()?;
    (n > 0 && d > 0).then_some((n, d))
}

fn rotation_degrees(stream: &Value) -> Option<f64> {
    let parse = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok());
    if let Some(rotation) = parse(&stream["tags"]["rotate"]) {
        return Some(rotation);
    }
    stream["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|side| {
            (side["side_data_type"].as_str() == Some("Display Matrix"))
                .then(|| parse(&side["rotation"]))
                .flatten()
        })
}

fn display_size(w: u32, h: u32, rotation: Option<f64>) -> (u32, u32) {
    let quarter_turn = rotation.is_some_and(|r| {
        let r = r.rem_euclid(360.0);
        (r - 90.0).abs() < 1.0 || (r - 270.0).abs() < 1.0
    });
    if quarter_turn { (h, w) } else { (w, h) }
}

fn video_codec_name(codec: &str) -> String {
    match codec {
        "h264" => "H.264".into(),
        "hevc" => "HEVC".into(),
        "av1" => "AV1".into(),
        "vp9" => "VP9".into(),
        "prores" => "ProRes".into(),
        c => c.to_uppercase(),
    }
}

pub fn extract_subtitle(path: &Path, stream: usize) -> Result<Vec<crate::data::Segment>> {
    let out = Command::new(need("ffmpeg")?)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args(["-map", &format!("0:{stream}"), "-f", "srt", "-"])
        .output()
        .context("running ffmpeg")?;
    if !out.status.success() {
        bail!(
            "{}",
            first_line(&out.stderr).unwrap_or("ffmpeg could not read that track".into())
        );
    }
    subs::parse("track.srt", &String::from_utf8_lossy(&out.stdout))
}

/// Decodes a bounded section of one audio stream to 16 kHz mono floats.
pub fn decode_audio_window(
    path: &Path,
    stream: Option<usize>,
    start_ms: i64,
    duration_ms: i64,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<f32>> {
    let start_ms = start_ms.max(0);
    let map = stream
        .map(|s| format!("0:{s}"))
        .unwrap_or_else(|| "0:a:0".into());
    let mut child = Command::new(need("ffmpeg")?)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-ss",
            &format!("{}.{:03}", start_ms / 1000, start_ms % 1000),
            "-t",
            &format!(
                "{}.{:03}",
                duration_ms.max(0) / 1000,
                duration_ms.max(0) % 1000
            ),
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            &map,
            "-vn",
            "-ac",
            "1",
            "-ar",
            &SAMPLE_RATE.to_string(),
            "-f",
            "f32le",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting ffmpeg")?;
    let mut stdout = child.stdout.take().context("ffmpeg output")?;
    let mut bytes = Vec::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if cancelled() {
            let _ = child.kill();
            bail!("cancelled");
        }
        let n = stdout.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let status = child.wait()?;
    if !status.success() {
        let mut err = Vec::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_end(&mut err);
        }
        bail!(
            "{}",
            first_line(&err).unwrap_or("ffmpeg could not decode the audio".into())
        );
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Decodes one audio stream to 16 kHz mono float samples, reporting how many
/// milliseconds have been decoded so far.
pub fn decode_audio(
    path: &Path,
    stream: Option<usize>,
    mut progress: impl FnMut(i64),
    cancelled: impl Fn() -> bool,
) -> Result<Vec<f32>> {
    let map = stream
        .map(|s| format!("0:{s}"))
        .unwrap_or_else(|| "0:a:0".into());
    let mut child = Command::new(need("ffmpeg")?)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-map",
            &map,
            "-vn",
            "-ac",
            "1",
            "-ar",
            &SAMPLE_RATE.to_string(),
            "-f",
            "f32le",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting ffmpeg")?;
    let mut stdout = child.stdout.take().context("ffmpeg output")?;
    let mut bytes = Vec::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if cancelled() {
            let _ = child.kill();
            bail!("cancelled");
        }
        let n = stdout.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        progress((bytes.len() / 4 / (SAMPLE_RATE / 1000)) as i64);
    }
    let status = child.wait()?;
    if !status.success() {
        let mut err = Vec::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_end(&mut err);
        }
        bail!(
            "{}",
            first_line(&err).unwrap_or("ffmpeg could not decode the audio".into())
        );
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

fn first_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(String::from)
}

/// Burns `script` (SRT) into a new video at `dest`. The picture is decoded,
/// overlaid with the cue text and re-encoded; compatible sound is copied and
/// anything else becomes AAC. `progress` receives 0–1 as frames are written.
/// A set `cancel` flag kills the encode and removes the partial file.
pub fn burn_subtitles(
    video: &Path,
    script: &str,
    dest: &Path,
    duration_ms: i64,
    cancel: &Arc<AtomicBool>,
    mut progress: impl FnMut(f32),
) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    let ffmpeg = need("ffmpeg")?;
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp = dest.with_file_name(format!(
        ".{}.part",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
    ));
    let mut partial = Scratch::remove(tmp.clone());
    let probed = probe(video).context("reading the video")?;
    crate::burn::burn_subtitles(
        &ffmpeg,
        video,
        script,
        &tmp,
        &probed,
        duration_ms,
        cancel,
        &mut progress,
    )?;
    std::fs::rename(&tmp, dest).context("saving the video")?;
    partial.keep = true;
    progress(1.0);
    Ok(())
}

/// Deletes `path` on drop unless `keep` is set after a successful rename.
struct Scratch {
    path: PathBuf,
    keep: bool,
}

impl Scratch {
    fn remove(path: PathBuf) -> Self {
        Self { path, keep: false }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn file_size_label(path: &Path) -> String {
    match std::fs::metadata(path).map(|m| m.len()) {
        Ok(n) if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        Ok(n) if n >= 1 << 20 => format!("{:.0} MB", n as f64 / (1u64 << 20) as f64),
        Ok(n) => format!("{:.0} KB", (n as f64 / 1024.0).max(1.0)),
        Err(_) => "–".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{burn_subtitles, probe, tool};

    const CUE: &str = "1\n00:00:00,000 --> 00:00:00,300\n你好\n";

    fn ffmpeg() -> Option<PathBuf> {
        tool("ffprobe")?;
        tool("ffmpeg")
    }

    fn video_md5(ffmpeg: &std::path::Path, path: &std::path::Path) -> String {
        let out = Command::new(ffmpeg)
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-c", "copy", "-f", "md5", "-"])
            .output()
            .ok();
        out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    }

    fn cue_text(ffmpeg: &std::path::Path, path: &std::path::Path) -> String {
        let out = Command::new(ffmpeg)
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:s:0", "-f", "srt", "-"])
            .output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    fn bright_pixels(ffmpeg: &std::path::Path, path: &std::path::Path, at: &str) -> usize {
        let out = Command::new(ffmpeg)
            .args(["-nostdin", "-v", "error", "-ss", at, "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output();
        out.map(|o| {
            o.stdout
                .chunks_exact(4)
                .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
                .count()
        })
        .unwrap_or_default()
    }

    #[test]
    fn burns_the_cue_into_h264_video() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = std::env::temp_dir();
        let src = dir.join(format!("taurus-emb-h264-{}.mp4", std::process::id()));
        let dest = dir.join(format!("taurus-emb-h264-out-{}.mp4", std::process::id()));
        let built = Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x2244aa:s=160x90:d=0.4",
                "-vf",
                "setsar=2/1",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-an",
            ])
            .arg(&src)
            .status();
        if built.is_err() || !built.unwrap().success() {
            let _ = std::fs::remove_file(&src);
            return;
        }
        let before = video_md5(&ffmpeg, &src);
        let cancel = Arc::new(AtomicBool::new(false));
        let result = burn_subtitles(&src, CUE, &dest, 400, &cancel, |_| {});
        let after = video_md5(&ffmpeg, &dest);
        let text = cue_text(&ffmpeg, &dest);
        let bright = bright_pixels(&ffmpeg, &dest, "0.15");
        let meta = probe(&dest).ok();
        let kind = meta.as_ref().and_then(|p| p.video_codec.clone());
        let aspect = meta.as_ref().and_then(|p| p.pixel_aspect);
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_file(&dest);
        result.expect("burn");
        assert_eq!(kind.as_deref(), Some("h264"));
        assert_eq!(aspect, Some((2, 1)));
        assert_ne!(before, after, "the cue should change the picture");
        assert!(
            text.is_empty(),
            "burned exports should not add a subtitle track: {text}"
        );
        assert!(bright > 20, "only {bright} bright pixels in the cue frame");
    }

    #[test]
    fn burns_rotated_video_at_its_display_size() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = std::env::temp_dir();
        let src = dir.join(format!("taurus-rot-src-{}.mp4", std::process::id()));
        let rotated = dir.join(format!("taurus-rot-in-{}.mp4", std::process::id()));
        let dest = dir.join(format!("taurus-rot-out-{}.mp4", std::process::id()));
        let built = Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x2244aa:s=160x90:d=0.4",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-an",
            ])
            .arg(&src)
            .status()
            .is_ok_and(|s| s.success());
        let rotated_metadata = built
            && Command::new(&ffmpeg)
                .args(["-y", "-hide_banner", "-loglevel", "error"])
                .args(["-display_rotation:v:0", "90", "-i"])
                .arg(&src)
                .args(["-c", "copy"])
                .arg(&rotated)
                .status()
                .is_ok_and(|s| s.success());
        if !rotated_metadata {
            let _ = std::fs::remove_file(&src);
            let _ = std::fs::remove_file(&rotated);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let result = burn_subtitles(&rotated, CUE, &dest, 400, &cancel, |_| {});
        let size = probe(&dest).ok().and_then(|p| p.video_size);
        let bright = bright_pixels(&ffmpeg, &dest, "0.15");
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_file(&rotated);
        let _ = std::fs::remove_file(&dest);
        result.expect("burn");
        assert_eq!(size, Some((90, 160)));
        assert!(bright > 20, "only {bright} bright pixels in the cue frame");
    }

    #[test]
    fn reencodes_pcm_audio_without_a_subtitle_track() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = std::env::temp_dir();
        let src = dir.join(format!("taurus-emb-pcm-{}.mov", std::process::id()));
        let dest = dir.join(format!("taurus-emb-pcm-out-{}.mp4", std::process::id()));
        let built = Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x2244aa:s=160x90:d=0.4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.4",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-c:a",
                "pcm_s16le",
                "-shortest",
            ])
            .arg(&src)
            .status();
        if built.is_err() || !built.unwrap().success() {
            let _ = std::fs::remove_file(&src);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let result = burn_subtitles(&src, CUE, &dest, 400, &cancel, |_| {});
        let text = cue_text(&ffmpeg, &dest);
        let audio = probe(&dest)
            .ok()
            .and_then(|p| p.audio.first().map(|a| a.codec.clone()));
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_file(&dest);
        result.expect("burn");
        assert_eq!(audio.as_deref(), Some("aac"));
        assert!(
            text.is_empty(),
            "burned exports should not add a subtitle track: {text}"
        );
    }
}

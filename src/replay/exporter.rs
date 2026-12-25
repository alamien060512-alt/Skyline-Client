//! Deterministic frame-by-frame video output.
//!
//! Desktop pipes raw RGBA into FFmpeg (H.264 `.mp4`). Where FFmpeg is unavailable, including on
//! Android, frames are written as a numbered PNG sequence in the same place.

use anyhow::{Context, Result, bail, ensure};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Sub-frames averaged per output frame; 1 disables motion blur.
    pub blur: u32,
    /// Fraction of the frame interval the virtual shutter stays open.
    pub shutter: f32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self { width: 1920, height: 1080, fps: 60, blur: 1, shutter: 0.5 }
    }
}

pub const RESOLUTIONS: [(&str, u32, u32); 3] = [("720p", 1280, 720), ("1080p", 1920, 1080), ("4K", 3840, 2160)];
pub const FRAME_RATES: [u32; 3] = [30, 60, 120];

pub fn ffmpeg() -> Option<PathBuf> {
    if cfg!(target_os = "android") {
        return None;
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(exe)));
    let on_path = std::env::var_os("PATH").into_iter().flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).map(|d| d.join(exe));
    beside.into_iter().chain(on_path).find(|p| p.is_file())
}

enum Sink {
    Ffmpeg { child: Child, stdin: Option<ChildStdin>, log: Option<JoinHandle<String>> },
    Frames(PathBuf),
}

pub struct ExportJob {
    pub settings: VideoSettings,
    pub start: f64,
    pub total: u64,
    pub frame: u64,
    pub output: PathBuf,
    sub: u32,
    accum: Vec<u32>,
    sink: Sink,
}

impl ExportJob {
    /// Renders replay ticks `start..end` at the chosen playback `speed`.
    pub fn new(output: &Path, settings: VideoSettings, start: f64, end: f64, speed: f64) -> Result<Self> {
        Self::with_encoder(output, settings, start, end, speed, ffmpeg())
    }

    pub fn with_encoder(output: &Path, settings: VideoSettings, start: f64, end: f64, speed: f64, encoder: Option<PathBuf>) -> Result<Self> {
        ensure!(end > start && speed > 0.0, "nothing to export");
        ensure!(settings.width.is_multiple_of(2) && settings.height.is_multiple_of(2) && settings.fps > 0, "invalid video size");
        let total = ((end - start) / 20.0 / speed * f64::from(settings.fps)).ceil().max(1.0) as u64;
        let (sink, output) = match encoder {
            Some(exe) => {
                let mut child = Command::new(exe)
                    .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
                    .args(["-s", &format!("{}x{}", settings.width, settings.height), "-r", &settings.fps.to_string(), "-i", "-"])
                    .args(["-an", "-c:v", "libx264", "-preset", "medium", "-crf", "17", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
                    .arg(output)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .context("could not start FFmpeg")?;
                let stdin = child.stdin.take();
                let mut err = child.stderr.take().context("no stderr")?;
                let log = std::thread::spawn(move || {
                    let mut s = String::new();
                    let _ = err.read_to_string(&mut s);
                    s
                });
                (Sink::Ffmpeg { child, stdin, log: Some(log) }, output.to_path_buf())
            }
            None => {
                let dir = output.with_extension("");
                std::fs::create_dir_all(&dir)?;
                (Sink::Frames(dir.clone()), dir)
            }
        };
        Ok(Self { settings, start, total, frame: 0, output, sub: 0, accum: vec![], sink })
    }

    pub fn is_video(&self) -> bool {
        matches!(self.sink, Sink::Ffmpeg { .. })
    }
    pub fn progress(&self) -> f32 {
        self.frame as f32 / self.total as f32
    }

    /// Replay tick to render next, or `None` when every frame is written.
    pub fn next_tick(&self, speed: f64) -> Option<f64> {
        if self.frame >= self.total {
            return None;
        }
        let sub = f64::from(self.sub) / f64::from(self.settings.blur.max(1)) * f64::from(self.settings.shutter);
        Some(self.start + (self.frame as f64 + sub) / f64::from(self.settings.fps) * 20.0 * speed)
    }

    /// Accepts the RGBA image rendered for the last `next_tick`.
    pub fn push(&mut self, rgba: &[u8]) -> Result<()> {
        let size = self.settings.width as usize * self.settings.height as usize * 4;
        ensure!(rgba.len() == size, "frame has the wrong size");
        let blur = self.settings.blur.max(1);
        if blur == 1 {
            return self.write(rgba);
        }
        if self.sub == 0 {
            self.accum.clear();
            self.accum.resize(size, 0);
        }
        // Average in linear-ish light (squared) so bright streaks keep their energy.
        for (a, v) in self.accum.iter_mut().zip(rgba) {
            *a += u32::from(*v) * u32::from(*v);
        }
        self.sub += 1;
        if self.sub == blur {
            self.sub = 0;
            let out: Vec<u8> = self.accum.iter().map(|a| ((*a / blur) as f32).sqrt().round() as u8).collect();
            return self.write(&out);
        }
        Ok(())
    }

    fn write(&mut self, rgba: &[u8]) -> Result<()> {
        let failed = match &mut self.sink {
            Sink::Ffmpeg { stdin, .. } => stdin.as_mut().is_none_or(|s| s.write_all(rgba).is_err()),
            Sink::Frames(dir) => {
                image::save_buffer(dir.join(format!("frame_{:06}.png", self.frame)), rgba, self.settings.width, self.settings.height, image::ColorType::Rgba8)?;
                false
            }
        };
        if failed {
            bail!("FFmpeg stopped: {}", self.close().err().map_or_else(|| "unknown error".into(), |e| e.to_string()));
        }
        self.frame += 1;
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        if let Sink::Ffmpeg { child, stdin, log } = &mut self.sink {
            drop(stdin.take());
            let status = child.wait()?;
            let log = log.take().and_then(|l| l.join().ok()).unwrap_or_default();
            ensure!(status.success(), "{}", if log.trim().is_empty() { status.to_string() } else { log.trim().to_string() });
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<PathBuf> {
        self.close()?;
        Ok(self.output.clone())
    }
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        // Cancelled exports must not leave FFmpeg waiting on our pipe.
        if let Sink::Ffmpeg { child, stdin, .. } = &mut self.sink
            && stdin.take().is_some()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(encoder: Option<PathBuf>, blur: u32) -> (PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let s = VideoSettings { width: 64, height: 32, fps: 30, blur, shutter: 0.5 };
        let mut j = ExportJob::with_encoder(&dir.path().join("out.mp4"), s, 10.0, 20.0, 1.0, encoder).unwrap();
        assert_eq!(j.total, 15);
        let mut last = 0.0;
        while let Some(t) = j.next_tick(1.0) {
            assert!(t >= last && (10.0..=20.0).contains(&t));
            last = t;
            j.push(&vec![(t * 10.0) as u8; 64 * 32 * 4]).unwrap();
        }
        (j.finish().unwrap(), dir)
    }

    #[test]
    fn png_sequence() {
        let (out, _d) = run(None, 4);
        assert_eq!(std::fs::read_dir(out).unwrap().count(), 15);
    }

    #[test]
    fn mp4_when_ffmpeg_exists() {
        let Some(f) = ffmpeg() else { return };
        let (out, _d) = run(Some(f), 1);
        let bytes = std::fs::read(out).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
    }
}

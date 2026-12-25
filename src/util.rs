//! Tiny shared helpers.

use crossbeam_channel::{Sender, unbounded};

type Job = Box<dyn FnOnce() + Send>;

/// Fixed-size worker pool. Dropping it lets queued jobs finish.
pub struct Pool {
    tx: Sender<Job>,
}

impl Pool {
    pub fn new(name: &str, threads: usize) -> Self {
        let (tx, rx) = unbounded::<Job>();
        for i in 0..threads.max(1) {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name(format!("{name}-{i}"))
                .spawn(move || {
                    for job in rx {
                        // A panicking job must not take the worker down with it.
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                            log::error!("background job panicked");
                        }
                    }
                })
                .expect("failed to spawn a worker thread");
        }
        Self { tx }
    }
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.tx.send(Box::new(job));
    }
    pub fn backlog(&self) -> usize {
        self.tx.len()
    }
}

pub fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get().saturating_sub(1) / 2).clamp(1, 6))
}

pub fn wrap_degrees(a: f32) -> f32 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// Look direction for Minecraft yaw/pitch in degrees (yaw 0 = +Z, pitch 90 = down).
pub fn look_dir(yaw: f32, pitch: f32) -> glam::Vec3 {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    glam::Vec3::new(-sy * cp, -sp, cy * cp)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Resident memory in MiB, where the platform exposes it cheaply.
pub fn memory_mib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    Some(text.split_whitespace().nth(1)?.parse::<u64>().ok()? * 4096 >> 20)
}

/// `HH:MM:SS` UTC wall clock.
pub fn clock() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86400;
    format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// Removes `§x` formatting codes.
pub fn strip_format(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

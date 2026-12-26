//! RustBedrock: launcher and client library shared by the desktop binary and the Android app.
pub mod app;
pub mod assets;
pub mod cli;
pub mod config;
pub mod exporter;
pub mod game;
pub mod launcher;
pub mod mods;
pub mod net;
pub mod packs;
pub mod physics;
pub mod platform;
pub mod qol;
pub mod render;
pub mod replay;
pub mod schematics;
pub mod storage;
pub mod ui;
pub mod util;
pub mod wardrobe;
pub mod window;
pub mod world;

/// Entry point called by `android-activity` on its own thread.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    android_logger::init_once(android_logger::Config::default().with_tag("RustBedrock").with_max_level(log::LevelFilter::Info));
    std::panic::set_hook(Box::new(|p| log::error!("{p}")));
    let start = || -> anyhow::Result<()> {
        platform::init(app.clone())?;
        let el = winit::event_loop::EventLoop::builder().with_android_app(app.clone()).build()?;
        window::run(el, cli::LaunchArgs::default())
    };
    if let Err(e) = start() {
        log::error!("{e:#}");
        platform::show_message(&format!("RustBedrock could not start: {e:#}"));
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    // winit allows one event loop per process, so a relaunch needs a fresh one.
    std::process::exit(0);
}

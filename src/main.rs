//! Desktop entry point.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "android")]
fn main() {}

#[cfg(not(target_os = "android"))]
fn main() -> std::process::ExitCode {
    use rustbedrock::cli::{LaunchArgs, USAGE};
    use std::process::ExitCode;

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu_core=warn,wgpu_hal=warn,naga=warn")).init();
    let dialog = |level: rfd::MessageLevel, text: &str| {
        rfd::MessageDialog::new().set_level(level).set_title("RustBedrock").set_description(text).show();
    };
    let args = match LaunchArgs::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            // Release builds on Windows have no console.
            if cfg!(windows) {
                dialog(rfd::MessageLevel::Error, &format!("{e}\n\n{USAGE}"));
            }
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{USAGE}");
        if cfg!(windows) {
            dialog(rfd::MessageLevel::Info, USAGE);
        }
        return ExitCode::SUCCESS;
    }
    if let Err(e) = rustbedrock::platform::register_protocols() {
        log::warn!("could not register rustbedrock://: {e}");
    }
    let run = winit::event_loop::EventLoop::new().map_err(Into::into).and_then(|el| rustbedrock::window::run(el, args));
    if let Err(e) = run {
        eprintln!("RustBedrock could not start: {e:#}");
        if cfg!(windows) {
            dialog(rfd::MessageLevel::Error, &format!("RustBedrock could not start.\n\n{e:#}"));
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

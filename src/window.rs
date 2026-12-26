//! The window shell shared by Windows and Android: surface management and input translation.

use crate::app::{App, Shell};
use crate::cli::LaunchArgs;
use crate::render::gpu::Gpu;
use anyhow::{Context, Result};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

struct Running {
    app: App,
    input: egui_winit::State,
    /// Gone while Android has the app in the background.
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
}

pub struct WindowShell {
    args: Option<LaunchArgs>,
    window: Option<Arc<Window>>,
    run: Option<Running>,
    grabbed: bool,
    /// Files dropped in one gesture arrive as separate events.
    dropped: Vec<PathBuf>,
    occluded: bool,
    error: Option<anyhow::Error>,
}

/// Runs until the user quits. Returns startup errors so the caller can show them.
pub fn run(event_loop: EventLoop<()>, args: LaunchArgs) -> Result<()> {
    let mut shell = WindowShell { args: Some(args), window: None, run: None, grabbed: false, dropped: vec![], occluded: false, error: None };
    event_loop.run_app(&mut shell)?;
    shell.error.take().map_or(Ok(()), Err)
}

/// Colors are produced in gamma space, so the swapchain must not convert them again.
fn pick_format(caps: &wgpu::SurfaceCapabilities) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    caps.formats.iter().copied().find(|f| matches!(f, Bgra8Unorm | Rgba8Unorm)).or_else(|| caps.formats.first().copied())
}

fn present_mode(vsync: bool) -> wgpu::PresentMode {
    if vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync }
}

/// Binding name for a key event.
fn key_name(key: PhysicalKey, logical: &Key) -> Option<String> {
    // Android's back gesture closes panels like Escape does.
    if matches!(logical, Key::Named(NamedKey::BrowserBack | NamedKey::GoBack)) {
        return Some("Escape".into());
    }
    match key {
        PhysicalKey::Code(c) => Some(format!("{c:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

fn button_name(b: MouseButton) -> String {
    match b {
        MouseButton::Other(n) => format!("Mouse{n}"),
        b => format!("Mouse{b:?}"),
    }
}

impl WindowShell {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let window = match &self.window {
            Some(w) => w.clone(),
            None => {
                let attrs = Window::default_attributes()
                    .with_title("RustBedrock")
                    .with_window_icon(crate::assets::icon::window_icon())
                    .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0))
                    .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 400.0));
                let w = Arc::new(el.create_window(attrs).context("could not open a window")?);
                self.window = Some(w.clone());
                w
            }
        };
        let size = window.inner_size();
        if let Some(r) = &mut self.run {
            // Android hands out a new native window after every trip to the background.
            let s = r.app.renderer.gpu.instance.create_surface(window.clone())?;
            r.config.width = size.width.max(1);
            r.config.height = size.height.max(1);
            s.configure(&r.app.renderer.gpu.device, &r.config);
            r.surface = Some(s);
            r.app.resumed();
            return Ok(());
        }
        let target = window.clone();
        let (gpu, surface) = Gpu::new(move |i| Ok(Some(i.create_surface(target.clone())?)))?;
        let surface = surface.context("no drawing surface")?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = pick_format(&caps).context("the display offers no usable format")?;
        let mut config = surface.get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1)).context("the surface is not supported by this GPU")?;
        config.format = format;
        config.view_formats = vec![];
        let side = gpu.device.limits().max_texture_dimension_2d as usize;
        let app = App::new(gpu, format, self.args.take().unwrap_or_default())?;
        config.present_mode = present_mode(app.config.vsync);
        surface.configure(&app.renderer.gpu.device, &config);
        let input = egui_winit::State::new(app.ctx.clone(), egui::ViewportId::ROOT, el, Some(window.scale_factor() as f32), window.theme(), Some(side));
        self.run = Some(Running { app, input, surface: Some(surface), config });
        Ok(())
    }

    fn grab(&mut self, on: bool) {
        let Some(w) = &self.window else { return };
        if self.grabbed == on {
            return;
        }
        self.grabbed = on;
        if on {
            // Windows lacks locking on some versions; a confined hidden cursor behaves the same.
            if let Err(e) = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined)) {
                log::warn!("mouse capture: {e}");
            }
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            let s = w.inner_size();
            let _ = w.set_cursor_position(winit::dpi::PhysicalPosition::new(s.width / 2, s.height / 2));
        }
        w.set_cursor_visible(!on);
    }

    fn draw(&mut self, el: &ActiveEventLoop) {
        let (Some(window), Some(r)) = (self.window.clone(), &mut self.run) else { return };
        for o in crate::platform::take_opened() {
            if o.contains("://") { r.app.open_uri(&o) } else { r.app.drop_files(vec![o.into()]) }
        }
        if !self.dropped.is_empty() {
            r.app.drop_files(std::mem::take(&mut self.dropped));
        }
        let Some(surface) = &r.surface else { return };
        use wgpu::CurrentSurfaceTexture as T;
        let mut stale = false;
        let frame = match surface.get_current_texture() {
            T::Success(t) => t,
            T::Suboptimal(t) => {
                stale = true;
                t
            }
            T::Outdated => {
                surface.configure(&r.app.renderer.gpu.device, &r.config);
                return;
            }
            T::Lost => {
                match r.app.renderer.gpu.instance.create_surface(window) {
                    Ok(s) => {
                        s.configure(&r.app.renderer.gpu.device, &r.config);
                        r.surface = Some(s);
                    }
                    Err(e) => log::error!("surface: {e}"),
                }
                return;
            }
            T::Timeout | T::Occluded | T::Validation => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let raw = r.input.take_egui_input(&window);
        let (output, shell) = r.app.frame(raw, (r.config.width, r.config.height), &view);
        window.pre_present_notify();
        r.app.renderer.gpu.queue.present(frame);
        if !self.grabbed {
            r.input.handle_platform_output(&window, output);
        }
        let mode = present_mode(shell.vsync);
        if stale || mode != r.config.present_mode {
            r.config.present_mode = mode;
            if let Some(s) = &r.surface {
                s.configure(&r.app.renderer.gpu.device, &r.config);
            }
        }
        self.apply(el, &shell);
    }

    fn apply(&mut self, el: &ActiveEventLoop, s: &Shell) {
        self.grab(s.grab_cursor);
        if s.toggle_fullscreen
            && let Some(w) = &self.window
        {
            w.set_fullscreen(if w.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) });
        }
        if s.quit {
            self.quit(el);
        }
    }

    fn quit(&mut self, el: &ActiveEventLoop) {
        if let Some(r) = &mut self.run {
            r.app.suspend(true);
        }
        el.exit();
    }
}

impl ApplicationHandler for WindowShell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.as_ref().is_some_and(|r| r.surface.is_some()) {
            return;
        }
        if let Err(e) = self.start(el) {
            log::error!("startup failed: {e:#}");
            self.error = Some(e);
            el.exit();
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        if let Some(r) = &mut self.run {
            r.surface = None;
            r.app.suspend(false);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::RedrawRequested) {
            self.draw(el);
            return;
        }
        let (Some(window), Some(r)) = (&self.window, &mut self.run) else { return };
        // While the player is in control, the interface must not see gameplay input.
        let playing = r.app.playing();
        let gameplay = matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorMoved { .. });
        let used = !(playing && gameplay && !cfg!(target_os = "android")) && r.input.on_window_event(window, &event).consumed;
        match event {
            WindowEvent::CloseRequested => self.quit(el),
            WindowEvent::Resized(s) if s.width > 0 && s.height > 0 => {
                r.config.width = s.width;
                r.config.height = s.height;
                if let Some(surface) = &r.surface {
                    surface.configure(&r.app.renderer.gpu.device, &r.config);
                }
            }
            WindowEvent::Occluded(o) => self.occluded = o,
            WindowEvent::Focused(false) => r.app.focus_lost(),
            WindowEvent::DroppedFile(f) => self.dropped.push(f),
            WindowEvent::KeyboardInput { event, .. } if !event.repeat => {
                if let Some(k) = key_name(event.physical_key, &event.logical_key) {
                    r.app.key(&k, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                // Releases always go through so nothing stays held after a menu opens.
                if !pressed || !used {
                    r.app.key(&button_name(button), pressed);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !used => {
                r.app.scroll(match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                });
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
            && let Some(r) = &mut self.run
        {
            r.app.mouse_motion(delta.0 as f32, delta.1 as f32);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let hidden = self.occluded || self.run.as_ref().is_none_or(|r| r.surface.is_none()) || self.window.as_ref().is_some_and(|w| w.is_minimized() == Some(true));
        if hidden {
            // Keep sessions alive in the background without spinning.
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50)));
            if let Some(r) = &mut self.run
                && r.surface.is_some()
            {
                r.app.tick_hidden();
            }
        } else {
            el.set_control_flow(ControlFlow::Poll);
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }
}

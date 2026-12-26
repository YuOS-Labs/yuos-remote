//! The session window: remote frames in, keyboard and mouse out.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ironrdp::client::config::Config;
use ironrdp::client::output_channel::output_channel;
use ironrdp::client::rdp::{RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent};
use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton as WinitButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorIcon, CustomCursor, Fullscreen, Icon, Window, WindowId};

use crate::keys;
use crate::render::Renderer;
use crate::{CertificateCheck, CertificateStep, confirm_host_key};

/// Wait for the window to settle before reconnecting at its new size.
const RESIZE_DELAY: Duration = Duration::from_millis(200);

/// The clipboard is shared through the system's own: its owner window (on
/// Windows) and pasteboard (on macOS) belong to the event loop's thread.
#[cfg(windows)]
type Clipboard = ironrdp_cliprdr_native::WinClipboard;
#[cfg(target_os = "macos")]
type Clipboard = ironrdp_cliprdr_native::MacClipboard;
/// macOS tells nobody when the pasteboard changes; it is looked at this often.
#[cfg(target_os = "macos")]
const PASTEBOARD_POLL: Duration = Duration::from_millis(100);

pub enum Event {
    /// From the connection of a generation.
    Rdp(u64, RdpOutputEvent),
    Certificate(Result<String, String>),
    /// A key the local system would have kept for itself: scancode, pressed.
    #[cfg(windows)]
    Key(u16, bool),
}

type Connect = dyn Fn(u16, u16, u32, CertificateCheck) -> anyhow::Result<Config>;

pub struct App {
    title: String,
    size: LogicalSize<f64>,
    fullscreen: bool,
    connect: Box<Connect>,
    certificate: CertificateCheck,
    waiting_for_certificate: bool,
    runtime: tokio::runtime::Handle,
    proxy: EventLoopProxy<Event>,
    input: Option<RdpInputSender>,
    /// Events of earlier connections, replaced by a reconnect, are ignored.
    generation: u64,
    /// The desktop size and density the current connection asked for.
    requested: (u16, u16, u32),
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    keys: Database,
    modifiers: ModifiersState,
    desktop: (u32, u32),
    dirty: bool,
    resize_at: Option<Instant>,
    scroll: (f64, f64),
    #[cfg(any(windows, target_os = "macos"))]
    clipboard: Option<Clipboard>,
    /// Each connection's input, for the location thread, which starts with
    /// the first connection that shares the location.
    #[cfg(windows)]
    location: Option<std::sync::mpsc::Sender<RdpInputSender>>,
    /// Take the keys Windows would keep for itself to the remote desktop.
    #[cfg(windows)]
    pub windows_key: bool,
    pub error: Option<String>,
}

impl App {
    pub fn new(
        title: String,
        size: LogicalSize<f64>,
        fullscreen: bool,
        runtime: tokio::runtime::Handle,
        proxy: EventLoopProxy<Event>,
        expected: Option<String>,
        connect: Box<Connect>,
    ) -> Self {
        Self {
            title,
            size,
            fullscreen,
            connect,
            certificate: CertificateCheck { expected, ..Default::default() },
            waiting_for_certificate: false,
            runtime,
            proxy,
            input: None,
            generation: 0,
            requested: (0, 0, 0),
            window: None,
            renderer: None,
            keys: Database::new(),
            modifiers: ModifiersState::empty(),
            desktop: (0, 0),
            dirty: false,
            resize_at: None,
            scroll: (0.0, 0.0),
            #[cfg(any(windows, target_os = "macos"))]
            clipboard: None,
            #[cfg(windows)]
            location: None,
            #[cfg(windows)]
            windows_key: true,
            error: None,
        }
    }

    fn send(&self, operations: impl IntoIterator<Item = Operation>, keys: &mut Database) {
        let events = keys.apply(operations);
        if !events.is_empty() {
            if let Some(input) = &self.input {
                let _ = input.try_send(RdpInputEvent::FastPath(events));
            }
        }
    }

    fn operate(&mut self, operations: impl IntoIterator<Item = Operation>) {
        let mut keys = std::mem::take(&mut self.keys);
        self.send(operations, &mut keys);
        self.keys = keys;
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        self.error = Some(error);
        event_loop.exit();
    }

    fn connection_failed(&mut self, event_loop: &ActiveEventLoop, error: String) {
        let Some((step, seen)) = self.certificate.rejected.get() else {
            return self.fail(event_loop, error);
        };
        if matches!(step, CertificateStep::Refuse) {
            return self.fail(event_loop, format!(
                "The remote desktop certificate changed. This may be a different computer. Certificate SHA-256: {seen}"
            ));
        }

        let fingerprint = seen.clone();
        self.waiting_for_certificate = true;
        if let Some(window) = &self.window {
            window.set_visible(false);
        }
        let proxy = self.proxy.clone();
        let worker = std::thread::Builder::new().name("certificate".into()).spawn(move || {
            let result = writeln!(std::io::stdout(), "rdp-certificate {fingerprint}")
                .and_then(|_| std::io::stdout().flush())
                .map_err(|error| error.to_string())
                .and_then(|_| {
                    confirm_host_key(&mut std::io::stdin().lock(), &fingerprint)
                        .map_err(|_| "The remote desktop certificate was not confirmed.".to_owned())
                });
            let _ = proxy.send_event(Event::Certificate(result.map(|_| fingerprint)));
        });
        if let Err(error) = worker {
            self.fail(event_loop, error.to_string());
        }
    }

    /// The remote desktop at the window's pixels, with even sides, and its
    /// density, so text is as sharp as on the local screen.
    fn desktop_size(window: &Window) -> (u16, u16, u32) {
        let size = window.inner_size();
        let width = size.width.clamp(640, 8192) & !1;
        let height = size.height.clamp(480, 8192) & !1;
        let scale = (window.scale_factor() * 100.0).round() as u32;
        (width as u16, height as u16, scale)
    }

    /// Connect at the window's size. A new size reconnects instead of asking
    /// the session to resize: the IronRDP client only completes a resize by
    /// reactivation, and Yu OS resizes through the graphics pipeline.
    fn start(&mut self, window: &Window) -> anyhow::Result<()> {
        let requested = Self::desktop_size(window);
        let (width, height, scale) = requested;
        self.certificate.rejected = Default::default();
        let config = (self.connect)(width, height, scale, self.certificate.clone())?;
        #[cfg(any(windows, target_os = "macos"))]
        let share_clipboard = matches!(config.channels().clipboard, ironrdp::client::config::ClipboardType::Enable);
        #[cfg(windows)]
        let share_location = config.channels().location;
        if let Some(input) = self.input.take() {
            let _ = input.try_send(RdpInputEvent::Close);
        }
        self.generation += 1;
        self.requested = requested;
        let (sender, mut receiver) = output_channel(64);
        let client = RdpClient::new(config, sender).with_desktop_updates();
        #[cfg(any(windows, target_os = "macos"))]
        let client = {
            self.clipboard = None;
            if share_clipboard {
                match Clipboard::new(ClipboardProxy(client.input_sender())) {
                    Ok(clipboard) => {
                        let factory = clipboard.backend_factory();
                        self.clipboard = Some(clipboard);
                        client.with_cliprdr_backend_factory(factory)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the clipboard is not shared");
                        client
                    }
                }
            } else {
                client
            }
        };
        self.input = Some(client.input_sender());
        #[cfg(windows)]
        if share_location {
            let _ = self.location.get_or_insert_with(crate::location::start).send(client.input_sender());
        }
        let (proxy, generation) = (self.proxy.clone(), self.generation);
        self.runtime.spawn(async move {
            while let Some(event) = receiver.recv().await {
                if proxy.send_event(Event::Rdp(generation, event)).is_err() {
                    break;
                }
            }
        });
        // The client's future is not Send; it gets a thread of its own.
        let runtime = self.runtime.clone();
        std::thread::Builder::new().name("rdp".into()).spawn(move || runtime.block_on(client.run()))?;
        Ok(())
    }

    /// The remote repeats held keys itself, as Wayland clients do; a local
    /// repeat would release and press the key again, breaking held shortcuts.
    fn key(&mut self, code: u16, pressed: bool) {
        let code = Scancode::from_u16(code);
        if pressed && self.keys.is_key_pressed(code) {
            return;
        }
        self.operate([if pressed { Operation::KeyPressed(code) } else { Operation::KeyReleased(code) }]);
    }

    fn position(&self, x: f64, y: f64) -> MousePosition {
        let Some(window) = &self.window else { return MousePosition { x: 0, y: 0 } };
        let size = window.inner_size();
        let (width, height) = self.desktop;
        let scale = |value: f64, window: u32, desktop: u32| {
            (value * f64::from(desktop) / f64::from(window.max(1))).clamp(0.0, f64::from(desktop.saturating_sub(1))) as u16
        };
        MousePosition { x: scale(x, size.width, width), y: scale(y, size.height, height) }
    }

    fn toggle_fullscreen(&self) {
        if let Some(window) = &self.window {
            let fullscreen = window.fullscreen().is_none().then_some(Fullscreen::Borderless(None));
            window.set_fullscreen(fullscreen);
        }
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let icon = Icon::from_rgba(include_bytes!("../icon.rgba").to_vec(), 64, 64).ok();
        let mut attributes =
            Window::default_attributes().with_title(&self.title).with_inner_size(self.size).with_window_icon(icon.clone());
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes.with_taskbar_icon(icon);
        }
        if self.fullscreen {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => return self.fail(event_loop, format!("open the window: {error}")),
        };
        match Renderer::new(window.clone()) {
            Ok(renderer) => self.renderer = Some(renderer),
            Err(error) => return self.fail(event_loop, format!("graphics: {error:#}")),
        }
        if let Err(error) = self.start(&window) {
            return self.fail(event_loop, format!("{error:#}"));
        }
        #[cfg(windows)]
        if self.windows_key {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw()) {
                let proxy = self.proxy.clone();
                crate::capture::install(handle.hwnd.get(), move |code, pressed| {
                    let _ = proxy.send_event(Event::Key(code, pressed));
                });
            }
        }
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if let Some(input) = &self.input {
                    let _ = input.try_send(RdpInputEvent::Close);
                }
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
                self.dirty = true;
                self.resize_at = Some(Instant::now() + RESIZE_DELAY);
            }
            WindowEvent::ScaleFactorChanged { mut inner_size_writer, .. } => {
                // Windows would resize the window to keep its size in points as
                // it crosses to a screen of another density. Mid-drag that pulls
                // it back across the border, and the two screens fight over it;
                // keeping its pixels keeps it where it is.
                if cfg!(windows) {
                    if let Some(window) = &self.window {
                        let _ = inner_size_writer.request_inner_size(window.inner_size());
                    }
                }
                self.resize_at = Some(Instant::now() + RESIZE_DELAY);
            }
            WindowEvent::RedrawRequested => self.dirty = true,
            WindowEvent::Focused(false) => {
                let events = self.keys.release_all();
                if let Some(input) = &self.input {
                    let _ = input.try_send(RdpInputEvent::FastPath(events));
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                let pressed = event.state == ElementState::Pressed;
                if pressed
                    && code == KeyCode::Enter
                    && self.modifiers.control_key()
                    && self.modifiers.alt_key()
                {
                    self.toggle_fullscreen();
                    return;
                }
                if let Some(code) = keys::scancode(code) {
                    self.key(code, pressed);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let position = self.position(position.x, position.y);
                self.operate([Operation::MouseMove(position)]);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    WinitButton::Left => MouseButton::Left,
                    WinitButton::Right => MouseButton::Right,
                    WinitButton::Middle => MouseButton::Middle,
                    WinitButton::Back => MouseButton::X1,
                    WinitButton::Forward => MouseButton::X2,
                    WinitButton::Other(_) => return,
                };
                self.operate([match state {
                    ElementState::Pressed => Operation::MouseButtonPressed(button),
                    ElementState::Released => Operation::MouseButtonReleased(button),
                }]);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // One wheel notch is 120 units; touchpads scroll in pixels.
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (f64::from(x) * 120.0, f64::from(y) * 120.0),
                    MouseScrollDelta::PixelDelta(delta) => (delta.x * 3.0, delta.y * 3.0),
                };
                self.scroll.0 += x;
                self.scroll.1 += y;
                let mut operations = Vec::new();
                for (is_vertical, amount) in [(true, &mut self.scroll.1), (false, &mut self.scroll.0)] {
                    let units = amount.trunc().clamp(-32767.0, 32767.0);
                    if units != 0.0 {
                        *amount -= units;
                        let units = if is_vertical { units } else { -units };
                        operations.push(Operation::WheelRotations(WheelRotations { is_vertical, rotation_units: units as i16 }));
                    }
                }
                self.operate(operations);
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        let event = match event {
            #[cfg(windows)]
            Event::Key(code, pressed) => return self.key(code, pressed),
            Event::Certificate(Err(error)) => return self.fail(event_loop, error),
            Event::Certificate(Ok(fingerprint)) => {
                self.certificate.expected = Some(fingerprint);
                self.waiting_for_certificate = false;
                if let Some(window) = self.window.clone() {
                    window.set_visible(true);
                    if let Err(error) = self.start(&window) {
                        self.fail(event_loop, format!("{error:#}"));
                    }
                }
                return;
            }
            Event::Rdp(generation, event) if generation == self.generation && !self.waiting_for_certificate => event,
            Event::Rdp(..) => return,
        };
        match event {
            RdpOutputEvent::DesktopUpdate(update) => {
                let (pixels, width, height, region) = update.into_parts();
                let (width, height) = (u32::from(width.get()), u32::from(height.get()));
                self.desktop = (width, height);
                if let Some(renderer) = &mut self.renderer {
                    let (x, y) = (u32::from(region.left), u32::from(region.top));
                    let (w, h) = (u32::from(region.right) - x + 1, u32::from(region.bottom) - y + 1);
                    renderer.update(width, height, x, y, w, h, &pixels);
                    self.dirty = true;
                }
            }
            RdpOutputEvent::Image { buffer, width, height } => {
                let (width, height) = (u32::from(width.get()), u32::from(height.get()));
                self.desktop = (width, height);
                if let Some(renderer) = &mut self.renderer {
                    renderer.update(width, height, 0, 0, width, height, &buffer);
                    self.dirty = true;
                }
            }
            RdpOutputEvent::DesktopSize(size) => self.desktop = (u32::from(size.width), u32::from(size.height)),
            RdpOutputEvent::Connected => {
                let mut stdout = std::io::stdout().lock();
                let _ = writeln!(stdout, "connected");
                let _ = stdout.flush();
            }
            RdpOutputEvent::PointerHidden => {
                if let Some(window) = &self.window {
                    window.set_cursor_visible(false);
                }
            }
            RdpOutputEvent::PointerDefault => {
                if let Some(window) = &self.window {
                    window.set_cursor(CursorIcon::Default);
                    window.set_cursor_visible(true);
                }
            }
            RdpOutputEvent::PointerBitmap(pointer) => {
                if let (Some(window), Ok(cursor)) = (
                    &self.window,
                    CustomCursor::from_rgba(
                        pointer.bitmap_data.clone(),
                        pointer.width,
                        pointer.height,
                        pointer.hotspot_x,
                        pointer.hotspot_y,
                    ),
                ) {
                    window.set_cursor(event_loop.create_custom_cursor(cursor));
                    window.set_cursor_visible(true);
                }
            }
            RdpOutputEvent::ConnectionFailure(error) => self.connection_failed(event_loop, error.to_string()),
            RdpOutputEvent::Terminated(result) => match result {
                Err(error) => self.connection_failed(event_loop, error.to_string()),
                Ok(_) => event_loop.exit(),
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.waiting_for_certificate {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if let Some(at) = self.resize_at {
            if Instant::now() >= at {
                self.resize_at = None;
                // Windows reports the size once as the window opens; only a
                // different size or density needs a new connection. A
                // minimized window has no size and keeps its desktop.
                if let Some(window) = self.window.clone() {
                    let size = window.inner_size();
                    if size.width > 0 && size.height > 0 && Self::desktop_size(&window) != self.requested {
                        if let Err(error) = self.start(&window) {
                            return self.fail(event_loop, format!("{error:#}"));
                        }
                    }
                }
            }
        }
        // Everything that arrived is applied; show it now.
        if std::mem::take(&mut self.dirty) {
            if let Some(renderer) = &mut self.renderer {
                if let Err(error) = renderer.present() {
                    return self.fail(event_loop, format!("{error:#}"));
                }
            }
        }
        #[cfg(target_os = "macos")]
        let poll_at = self.clipboard.as_mut().map(|clipboard| {
            clipboard.poll();
            Instant::now() + if clipboard.needs_poll() { Duration::from_millis(10) } else { PASTEBOARD_POLL }
        });
        #[cfg(not(target_os = "macos"))]
        let poll_at = None;
        event_loop.set_control_flow(match self.resize_at.into_iter().chain(poll_at).min() {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

/// Hands what the system clipboard produces to the connection.
#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug)]
struct ClipboardProxy(RdpInputSender);

#[cfg(any(windows, target_os = "macos"))]
impl ironrdp_cliprdr::backend::ClipboardMessageProxy for ClipboardProxy {
    fn send_clipboard_message(&self, message: ironrdp_cliprdr::backend::ClipboardMessage) {
        let _ = self.0.send_clipboard(message);
    }
}

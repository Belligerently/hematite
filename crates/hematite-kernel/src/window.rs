// SPDX-License-Identifier: GPL-3.0-or-later
//! The host window behind a title's `CoreWindow`.
//!
//! A winit window on the guest's UI thread. Nothing runs it in the
//! background: the title's own loop calls `CoreDispatcher::ProcessEvents`,
//! which pumps the host event loop here and gets back what happened, in
//! UWP terms. Without a display (CI, a headless shell) everything still
//! works, just with no window.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::PhysicalKey;

use crate::keys::{self, WinKey};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{Window, WindowId};

/// The default client size in device-independent pixels (a 720p view).
pub(crate) const DEFAULT_SIZE: (f32, f32) = (1280.0, 720.0);

/// What happened to the window, in UWP terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Event {
    Closed,
    /// New client size in DIPs.
    Resized(f32, f32),
    Visible(bool),
    Focused(bool),
    Key {
        key: WinKey,
        down: bool,
        repeat: bool,
    },
    /// Text typed (a UTF-16 unit per event, as `CharacterReceived` wants).
    Char(u32),
    Pointer(Pointer),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PointerKind {
    Entered,
    Exited,
    Moved,
    Pressed,
    Released,
    Wheel,
}

/// Mouse buttons held (`Pointer::buttons`).
pub(crate) mod buttons {
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const MIDDLE: u8 = 4;
    pub const X1: u8 = 8;
    pub const X2: u8 = 16;
}

/// A mouse or touch event, in DIPs from the client area's top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pointer {
    pub kind: PointerKind,
    pub x: f32,
    pub y: f32,
    /// Buttons held after this event.
    pub buttons: u8,
    /// The button that changed (for Pressed/Released).
    pub changed: u8,
    /// Wheel movement in Windows units (120 per notch).
    pub wheel: i32,
    pub horizontal: bool,
    pub touch: bool,
    pub id: u32,
}

/// `HEMATITE_INPUT="2000:Down,2500:Enter,3000:click=460;330"`: input to
/// play, in milliseconds after the window opened. Steps are key names (held
/// for 60 ms), `move=x;y`, `click=x;y` (left button, held 60 ms) and
/// `wheel=n` (notches; negative scrolls down), with coordinates in DIPs. For
/// testing titles without someone at the keyboard.
struct Script {
    start: Instant,
    /// (when, events), in time order.
    steps: Vec<(Duration, Vec<Event>)>,
}

/// One step's events at `ms` (and `ms + 60` for releases).
fn script_step(ms: u64, step: &str) -> Option<Vec<(u64, Vec<Event>)>> {
    let pointer = |kind, x, y, buttons, changed, wheel| {
        Event::Pointer(Pointer {
            kind,
            x,
            y,
            buttons,
            changed,
            wheel,
            horizontal: false,
            touch: false,
            id: 1,
        })
    };
    let xy = |v: &str| -> Option<(f32, f32)> {
        let (x, y) = v.split_once(';')?;
        Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
    };
    if let Some(v) = step.strip_prefix("move=") {
        let (x, y) = xy(v)?;
        return Some(vec![(ms, vec![pointer(PointerKind::Moved, x, y, 0, 0, 0)])]);
    }
    if let Some(v) = step.strip_prefix("click=") {
        let (x, y) = xy(v)?;
        let l = buttons::LEFT;
        return Some(vec![
            (
                ms,
                vec![
                    pointer(PointerKind::Moved, x, y, 0, 0, 0),
                    pointer(PointerKind::Pressed, x, y, l, l, 0),
                ],
            ),
            (ms + 60, vec![pointer(PointerKind::Released, x, y, 0, l, 0)]),
        ]);
    }
    if let Some(v) = step.strip_prefix("wheel=") {
        let notches: i32 = v.trim().parse().ok()?;
        return Some(vec![(
            ms,
            vec![pointer(PointerKind::Wheel, -1.0, -1.0, 0, 0, notches * 120)],
        )]);
    }
    let key = keys::from_name(step)?;
    let mut down = vec![Event::Key {
        key,
        down: true,
        repeat: false,
    }];
    if let Some(c) = typed_char(key) {
        down.push(Event::Char(c));
    }
    Some(vec![
        (ms, down),
        (
            ms + 60,
            vec![Event::Key {
                key,
                down: false,
                repeat: false,
            }],
        ),
    ])
}

impl Script {
    fn from_env() -> Option<Script> {
        let spec = std::env::var("HEMATITE_INPUT").ok()?;
        let mut steps = Vec::new();
        for item in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let parsed = item
                .split_once(':')
                .and_then(|(t, s)| script_step(t.trim().parse::<u64>().ok()?, s.trim()));
            match parsed {
                Some(events) => steps.extend(events.into_iter().map(|(ms, e)| (Duration::from_millis(ms), e))),
                None => eprintln!("hematite: HEMATITE_INPUT: can't read {item:?} (want ms:Key or ms:click=x;y)"),
            }
        }
        steps.sort_by_key(|s| s.0);
        Some(Script {
            start: Instant::now(),
            steps,
        })
    }

    fn due(&mut self) -> Vec<Event> {
        let now = self.start.elapsed();
        let n = self.steps.iter().take_while(|s| s.0 <= now).count();
        self.steps.drain(..n).flat_map(|(_, e)| e).collect()
    }
}

/// The character a scripted key types (letters, digits, Enter, Backspace...).
fn typed_char(key: WinKey) -> Option<u32> {
    match key.vk {
        0x30..=0x39 | 0x20 | 0x0D | 0x08 | 0x09 | 0x1B => Some(key.vk as u32),
        0x41..=0x5A => Some(key.vk as u32 + 0x20),
        _ => None,
    }
}

struct Host {
    title: String,
    window: Option<Window>,
    events: Vec<Event>,
    /// Last cursor position (DIPs) and the mouse buttons held.
    cursor: (f32, f32),
    buttons: u8,
}

impl Host {
    fn pointer(&mut self, kind: PointerKind, changed: u8, wheel: i32, horizontal: bool) {
        self.events.push(Event::Pointer(Pointer {
            kind,
            x: self.cursor.0,
            y: self.cursor.1,
            buttons: self.buttons,
            changed,
            wheel,
            horizontal,
            touch: false,
            id: 1,
        }));
    }
}

impl ApplicationHandler for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let attrs = Window::default_attributes()
                .with_title(self.title.clone())
                .with_inner_size(LogicalSize::new(DEFAULT_SIZE.0 as f64, DEFAULT_SIZE.1 as f64));
            match event_loop.create_window(attrs) {
                Ok(w) => self.window = Some(w),
                Err(e) => eprintln!("hematite: could not create a window: {e}"),
            }
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        match event {
            WindowEvent::CloseRequested => self.events.push(Event::Closed),
            WindowEvent::Resized(size) => {
                let logical = size.to_logical::<f64>(scale);
                self.events
                    .push(Event::Resized(logical.width as f32, logical.height as f32));
            }
            WindowEvent::Occluded(hidden) => self.events.push(Event::Visible(!hidden)),
            WindowEvent::Focused(focused) => self.events.push(Event::Focused(focused)),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                let Some(key) = keys::from_keycode(code) else { return };
                let down = event.state == ElementState::Pressed;
                self.events.push(Event::Key {
                    key,
                    down,
                    repeat: event.repeat,
                });
                if down {
                    for unit in event.text.iter().flat_map(|t| t.encode_utf16()) {
                        self.events.push(Event::Char(unit as u32));
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f64>(scale);
                self.cursor = (p.x as f32, p.y as f32);
                self.pointer(PointerKind::Moved, 0, 0, false);
            }
            WindowEvent::CursorEntered { .. } => self.pointer(PointerKind::Entered, 0, 0, false),
            WindowEvent::CursorLeft { .. } => self.pointer(PointerKind::Exited, 0, 0, false),
            WindowEvent::MouseInput { state, button, .. } => {
                use winit::event::MouseButton;
                let bit = match button {
                    MouseButton::Left => buttons::LEFT,
                    MouseButton::Right => buttons::RIGHT,
                    MouseButton::Middle => buttons::MIDDLE,
                    MouseButton::Back => buttons::X1,
                    MouseButton::Forward => buttons::X2,
                    MouseButton::Other(_) => return,
                };
                let pressed = state == ElementState::Pressed;
                if pressed {
                    self.buttons |= bit;
                } else {
                    self.buttons &= !bit;
                }
                let kind = if pressed {
                    PointerKind::Pressed
                } else {
                    PointerKind::Released
                };
                self.pointer(kind, bit, 0, false);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                use winit::event::MouseScrollDelta;
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => ((x * 120.0) as i32, (y * 120.0) as i32),
                    MouseScrollDelta::PixelDelta(p) => (p.x as i32, p.y as i32),
                };
                if dy != 0 {
                    self.pointer(PointerKind::Wheel, 0, dy, false);
                }
                if dx != 0 {
                    self.pointer(PointerKind::Wheel, 0, dx, true);
                }
            }
            WindowEvent::Touch(t) => {
                use winit::event::TouchPhase;
                let p = t.location.to_logical::<f64>(scale);
                let kind = match t.phase {
                    TouchPhase::Started => PointerKind::Pressed,
                    TouchPhase::Moved => PointerKind::Moved,
                    TouchPhase::Ended | TouchPhase::Cancelled => PointerKind::Released,
                };
                let held = if kind == PointerKind::Released {
                    0
                } else {
                    buttons::LEFT
                };
                self.events.push(Event::Pointer(Pointer {
                    kind,
                    x: p.x as f32,
                    y: p.y as f32,
                    buttons: held,
                    changed: buttons::LEFT,
                    wheel: 0,
                    horizontal: false,
                    touch: true,
                    // Pointer ids for touch start above the mouse's.
                    id: 2 + t.id as u32,
                }));
            }
            _ => {}
        }
    }
}

struct State {
    event_loop: EventLoop<()>,
    host: Host,
    script: Option<Script>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Open the window (once per thread). Returns false without a display.
pub(crate) fn open(title: &str) -> bool {
    STATE.with(|s| {
        if s.borrow().is_some() {
            return true;
        }
        let mut builder = EventLoop::builder();
        // The guest's UI thread isn't necessarily the process's main thread.
        winit::platform::x11::EventLoopBuilderExtX11::with_any_thread(&mut builder, true);
        let event_loop = match builder.build() {
            Ok(l) => l,
            Err(e) => {
                eprintln!("hematite: no window (no display available: {e})");
                return false;
            }
        };
        let mut state = State {
            event_loop,
            host: Host {
                title: title.to_string(),
                window: None,
                events: Vec::new(),
                cursor: (0.0, 0.0),
                buttons: 0,
            },
            script: Script::from_env(),
        };
        // The first pump creates the window.
        let _ = state.event_loop.pump_app_events(Some(Duration::ZERO), &mut state.host);
        *s.borrow_mut() = Some(state);
        true
    })
}

/// Handle pending host events, waiting up to `wait` for the first one.
pub(crate) fn pump(wait: Duration) -> Vec<Event> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else {
            std::thread::sleep(wait);
            return Vec::new();
        };
        let _ = state.event_loop.pump_app_events(Some(wait), &mut state.host);
        let mut events = std::mem::take(&mut state.host.events);
        if let Some(script) = state.script.as_mut() {
            events.extend(script.due());
        }
        events
    })
}

/// The window's client size in DIPs.
pub(crate) fn size() -> (f32, f32) {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|st| st.host.window.as_ref())
            .map(|w| {
                let l = w.inner_size().to_logical::<f64>(w.scale_factor());
                (l.width as f32, l.height as f32)
            })
            .unwrap_or(DEFAULT_SIZE)
    })
}

/// The window's client size in physical pixels (what a GL surface needs).
pub(crate) fn physical_size() -> (u32, u32) {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|st| st.host.window.as_ref())
            .map(|w| {
                let p = w.inner_size();
                (p.width.max(1), p.height.max(1))
            })
            .unwrap_or((DEFAULT_SIZE.0 as u32, DEFAULT_SIZE.1 as u32))
    })
}

/// Native handles for rendering into the window.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Native {
    Wayland {
        display: usize,
        surface: usize,
    },
    /// `visual`: the window's X visual ID (what an EGL config must match).
    Xlib {
        display: usize,
        window: u64,
        visual: u64,
    },
}

/// The X screen's default visual (what a window created with
/// `CopyFromParent` uses), through libX11 loaded at run time.
fn default_x_visual(display: usize) -> u64 {
    extern "C" {
        fn dlopen(name: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
        fn dlsym(handle: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    }
    unsafe {
        let lib = dlopen(c"libX11.so.6".as_ptr(), 2);
        if lib.is_null() || display == 0 {
            return 0;
        }
        let screen = dlsym(lib, c"XDefaultScreen".as_ptr());
        let visual = dlsym(lib, c"XDefaultVisual".as_ptr());
        let id = dlsym(lib, c"XVisualIDFromVisual".as_ptr());
        if screen.is_null() || visual.is_null() || id.is_null() {
            return 0;
        }
        let screen: unsafe extern "C" fn(usize) -> i32 = std::mem::transmute(screen);
        let visual: unsafe extern "C" fn(usize, i32) -> usize = std::mem::transmute(visual);
        let id: unsafe extern "C" fn(usize) -> u64 = std::mem::transmute(id);
        id(visual(display, screen(display)))
    }
}

pub(crate) fn native() -> Option<Native> {
    use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    STATE.with(|s| {
        let s = s.borrow();
        let w = s.as_ref()?.host.window.as_ref()?;
        let display = w.display_handle().ok()?.as_raw();
        let window = w.window_handle().ok()?.as_raw();
        match (display, window) {
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(h)) => Some(Native::Wayland {
                display: d.display.as_ptr() as usize,
                surface: h.surface.as_ptr() as usize,
            }),
            (RawDisplayHandle::Xlib(d), RawWindowHandle::Xlib(h)) => {
                let display = d.display.map_or(0, |p| p.as_ptr() as usize);
                let visual = if h.visual_id != 0 {
                    h.visual_id
                } else {
                    default_x_visual(display)
                };
                Some(Native::Xlib {
                    display,
                    window: h.window,
                    visual,
                })
            }
            _ => None,
        }
    })
}

/// Show or hide the mouse cursor over the window (`CoreWindow::PointerCursor`).
pub(crate) fn set_cursor_visible(visible: bool) {
    STATE.with(|s| {
        if let Some(w) = s.borrow().as_ref().and_then(|st| st.host.window.as_ref()) {
            w.set_cursor_visible(visible);
        }
    })
}

/// Close the window (the title called `CoreWindow::Close` or is exiting).
pub(crate) fn close() {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.host.window = None;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_steps() {
        let click = script_step(100, "click=12.5;30").unwrap();
        assert_eq!(click.len(), 2);
        assert_eq!(click[1].0, 160);
        let Event::Pointer(p) = click[0].1[1] else { panic!() };
        assert_eq!(
            (p.kind, p.x, p.y, p.buttons),
            (PointerKind::Pressed, 12.5, 30.0, buttons::LEFT)
        );
        let wheel = script_step(0, "wheel=-2").unwrap();
        let Event::Pointer(w) = wheel[0].1[0] else { panic!() };
        assert_eq!(w.wheel, -240);
        let key = script_step(0, "Enter").unwrap();
        assert_eq!(key[0].1.len(), 2, "Enter also types a character");
        assert!(script_step(0, "click=nope").is_none());
    }
}

//! Platform features winit lacks, behind one interface for the event loop.

#[cfg(target_os = "android")]
pub(crate) mod android;
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(any(windows, test))]
mod badge_icon;
#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
mod linux;
mod time;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;
#[cfg(windows)]
mod windows;

pub(crate) use time::Instant;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use time::local_date;
#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
pub(crate) use time::user_id;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::local_date;

// System clipboard text, with newlines unchanged.
#[cfg(target_os = "android")]
use android::{clipboard_text as system_text, set_clipboard_text as set_system_text};
#[cfg(target_vendor = "apple")]
use apple::{clipboard_text as system_text, set_clipboard_text as set_system_text};
#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
use linux::{set_text as set_system_text, text as system_text};
#[cfg(target_arch = "wasm32")]
use web::{clipboard_text as system_text, set_clipboard_text as set_system_text};
#[cfg(windows)]
use windows::{set_text as set_system_text, text as system_text};

#[cfg(windows)]
pub(crate) use windows::raise_file_dialog;

use std::path::PathBuf;
use std::sync::Arc;

use cpui_render::{Color, DesktopTextSettings, Rect};
#[cfg(not(target_os = "macos"))]
use winit::event::KeyEvent;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::Window;

use crate::file_dialog::FileDialog;
use crate::input::Input;
use crate::window::Attention;

/// Clipboard text with `\n` newlines; a pasted `\r` would stay invisible in inputs.
pub(crate) fn clipboard_text() -> Option<String> {
    system_text().map(unix_newlines)
}

/// Writes `\r\n` newlines on Windows.
pub(crate) fn set_clipboard_text(text: &str) {
    if cfg!(windows) {
        set_system_text(&windows_newlines(text));
    } else {
        set_system_text(text);
    }
}

fn unix_newlines(text: String) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    }
}

fn windows_newlines(text: &str) -> String {
    unix_newlines(text.to_owned()).replace('\n', "\r\n")
}

/// Receives the chosen paths of a file dialog, `None` if cancelled.
pub(crate) type Done = Box<dyn FnOnce(Option<Vec<PathBuf>>) + Send>;

/// Shows a file dialog without blocking. Unsupported platforms report `None` at once.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn show_file_dialog(window: &Window, dialog: FileDialog, done: Done) {
    #[cfg(target_os = "macos")]
    apple::show_file_dialog(dialog, done);
    #[cfg(windows)]
    windows::show_file_dialog(window, dialog, done);
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    linux::show_file_dialog(dialog, done);
    #[cfg(any(target_os = "ios", target_os = "android", target_arch = "wasm32"))]
    done(None);
}

pub(crate) fn system_dark(window: &Window) -> bool {
    #[cfg(target_os = "android")]
    {
        let _ = window;
        android::night_mode()
    }
    // winit does not know it on X11, and on Wayland only what the app set: ask the portal.
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    {
        let asked = linux::portal::dark();
        asked.unwrap_or_else(|| window.theme() == Some(winit::window::Theme::Dark))
    }
    // winit's value goes stale once a theme is set: read the registry.
    #[cfg(windows)]
    {
        let _ = window;
        windows::appearance::dark()
    }
    // In a browser winit reads `prefers-color-scheme`.
    #[cfg(any(target_vendor = "apple", target_arch = "wasm32"))]
    {
        window.theme() == Some(winit::window::Theme::Dark)
    }
}

/// The system's text size as a scale of the platform's sizes: Windows' text size, GNOME's text
/// scaling factor on Wayland, Android's font size and the text size of iOS. 1 elsewhere: macOS has
/// none, and on X11 and the web it is already in the display scale that winit reports.
pub(crate) fn text_scale(window: &Window) -> f32 {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    {
        match linux::is_wayland(window) {
            true => linux::portal::text_scale().unwrap_or(1.0),
            false => 1.0,
        }
    }
    #[cfg(windows)]
    {
        let _ = window;
        windows::appearance::text_scale()
    }
    #[cfg(target_os = "android")]
    {
        let _ = window;
        android::font_scale()
    }
    #[cfg(target_os = "ios")]
    {
        let _ = window;
        apple::text_scale()
    }
    #[cfg(any(target_os = "macos", target_arch = "wasm32"))]
    {
        let _ = window;
        1.0
    }
}

/// Appearance known without a window: the desktop portal on Linux and other Unix desktops, and
/// the registry on Windows.
pub(crate) fn system_dark_hint() -> Option<bool> {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    {
        linux::portal::dark()
    }
    #[cfg(windows)]
    {
        Some(windows::appearance::dark())
    }
    #[cfg(not(any(
        windows,
        all(unix, not(any(target_vendor = "apple", target_os = "android")))
    )))]
    {
        None
    }
}

/// Follows appearance changes where winit does not report them (Linux and other Unix desktops,
/// and Windows, where windows are given a theme).
#[cfg_attr(
    not(any(
        windows,
        all(unix, not(any(target_vendor = "apple", target_os = "android")))
    )),
    allow(unused_variables)
)]
pub(crate) fn watch_appearance(changed: impl Fn() + Send + 'static) {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    linux::portal::watch(changed);
    #[cfg(windows)]
    windows::appearance::watch(changed);
}

/// The desktop's text settings for `window`: on Linux and other Unix desktops, GNOME's from the
/// portal on Wayland, and XSETTINGS or the X resources on X11, as the desktop's own applications
/// read them. None elsewhere.
pub(crate) fn desktop_text(window: &Window) -> DesktopTextSettings {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    {
        let settings = match linux::is_wayland(window) {
            true => linux::portal::fonts(),
            false => linux::xsettings::fonts(),
        };
        settings.unwrap_or_default()
    }
    #[cfg(not(all(unix, not(any(target_vendor = "apple", target_os = "android")))))]
    {
        let _ = window;
        DesktopTextSettings::default()
    }
}

/// Follows the X11 text settings once an X11 `window` exists; the portal's come with the
/// appearance. Connecting to X from Wayland could start `XWayland` for nothing.
#[cfg_attr(
    not(all(unix, not(any(target_vendor = "apple", target_os = "android")))),
    allow(unused_variables)
)]
pub(crate) fn watch_desktop_text(window: &Window, changed: impl Fn() + Send + 'static) {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    if !linux::is_wayland(window) {
        linux::xsettings::watch(changed);
    }
}

/// Brings `window` to the front with the keyboard, restoring it if minimized. Wayland lets a
/// window take focus only from the user's own action, so there it asks for attention instead.
#[cfg_attr(
    any(target_os = "ios", target_os = "android", target_arch = "wasm32"),
    allow(unused_variables)
)]
pub(crate) fn focus_window(window: &Window) {
    #[cfg(not(any(target_os = "ios", target_os = "android", target_arch = "wasm32")))]
    {
        window.set_minimized(false);
        // A window comes forward only in the active application.
        #[cfg(target_os = "macos")]
        apple::dock::activate();
        window.focus_window();
        #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
        if linux::is_wayland(window) {
            window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
    }
}

/// Whether a window created transparent shows what is behind it: not on Wayland, whose window
/// buffers have no alpha here, nor on X11 without a compositing manager, nor on the web or mobile.
#[cfg_attr(
    not(all(unix, not(any(target_vendor = "apple", target_os = "android")))),
    allow(unused_variables)
)]
pub(crate) fn shows_alpha(event_loop: &winit::event_loop::ActiveEventLoop) -> bool {
    #[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
    {
        use winit::platform::wayland::ActiveEventLoopExtWayland;
        !event_loop.is_wayland() && linux::composited()
    }
    #[cfg(not(all(unix, not(any(target_vendor = "apple", target_os = "android")))))]
    {
        cfg!(any(windows, target_os = "macos"))
    }
}

/// Lets the pointer through `window` to what is behind it, or stops doing so. `transparent`
/// tells whether the window keeps alpha.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn set_click_through(window: &Window, click_through: bool, transparent: bool) {
    // Unsupported on the web and mobile, where the error is the answer.
    let _ = window.set_cursor_hittest(!click_through);
    #[cfg(windows)]
    if click_through && !transparent {
        windows::show_layered(window);
    }
}

/// Asks for attention for `window`, or stops asking (except on Wayland, where only focus ends a
/// request).
#[cfg_attr(
    any(target_vendor = "apple", target_os = "android", target_arch = "wasm32"),
    allow(unused_variables)
)]
pub(crate) fn request_attention(window: &Window, attention: Option<Attention>) {
    // winit cannot cancel a request on macOS.
    #[cfg(target_os = "macos")]
    apple::dock::request_attention(attention);
    #[cfg(not(any(target_vendor = "apple", target_os = "android", target_arch = "wasm32")))]
    window.request_user_attention(attention.map(|attention| match attention {
        Attention::Informational => winit::window::UserAttentionType::Informational,
        Attention::Critical => winit::window::UserAttentionType::Critical,
    }));
}

/// Shows `text` as the application badge, on its icon or on the taskbar buttons of `targets`,
/// drawn in `ink` on `fill` where CPUI draws it (Windows); `None` removes it.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn set_badge<'a>(
    targets: impl Iterator<Item = &'a Window>,
    text: Option<&str>,
    fill: Color,
    ink: Color,
) {
    #[cfg(target_os = "macos")]
    apple::dock::set_badge(text);
    #[cfg(windows)]
    windows::badge::set(
        targets,
        text.map(|text| windows::badge::Badge {
            text: text.to_owned(),
            fill,
            ink,
        }),
    );
}

/// Prepares a new window to show the application badge.
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn attach_badge(window: &Window) {
    #[cfg(windows)]
    windows::badge::attach(window);
}

/// Calls `quit` when the user quits the application rather than closing a window: the Quit menu
/// item, Command + Q or the Dock; and `reopen` when the user opens the running application again,
/// such as from the Dock (macOS). Elsewhere quitting closes the windows.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub(crate) fn handle_app_events(
    quit: impl Fn() + Send + Sync + 'static,
    reopen: impl Fn() + Send + Sync + 'static,
) {
    #[cfg(target_os = "macos")]
    apple::handle_app_events(quit, reopen);
}

/// Where the window buttons of an integrated title bar are (macOS); zero elsewhere.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub(crate) fn title_bar_insets(window: &Window) -> crate::window::TitleBarInsets {
    #[cfg(target_os = "macos")]
    return apple::title_bar_insets(window);
    #[cfg(not(target_os = "macos"))]
    crate::window::TitleBarInsets::default()
}

/// Does what a double click on the title bar does: on macOS what System Settings choose (zoom,
/// minimize or nothing), elsewhere maximize or restore.
pub(crate) fn title_bar_double_click(window: &Window) {
    #[cfg(target_os = "macos")]
    match apple::title_bar_double_click() {
        apple::DoubleClick::Zoom => {}
        apple::DoubleClick::Minimize => return window.set_minimized(true),
        apple::DoubleClick::Nothing => return,
    }
    window.set_maximized(!window.is_maximized());
}

/// Whether keys follow Apple's conventions. A page in a browser follows the machine it runs on.
pub(crate) fn apple_keys() -> bool {
    #[cfg(target_arch = "wasm32")]
    return web::apple();
    #[cfg(not(target_arch = "wasm32"))]
    cfg!(target_vendor = "apple")
}

/// Command exists only on Apple platforms; the Windows key does not count.
pub(crate) fn mods(modifiers: ModifiersState) -> crate::Mods {
    crate::Mods {
        cmd: apple_keys() && modifiers.super_key(),
        ctrl: modifiers.control_key(),
        alt: modifiers.alt_key(),
        shift: modifiers.shift_key(),
    }
}

/// The key a shortcut names: on a layout whose letters are not Latin, such as Cyrillic or Greek,
/// the Latin letter or digit at the key's place on a US layout, so Control + C copies wherever C
/// is. Only with Control or Command, as keys typed alone keep their own character.
pub(crate) fn shortcut_char(c: char, physical: PhysicalKey, command: bool) -> char {
    if c.is_ascii() || !command {
        return c;
    }
    let PhysicalKey::Code(code) = physical else {
        return c;
    };
    match code {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        _ => c,
    }
}

/// Lowercase key without modifiers (Option + S on macOS types ß but is still S).
#[cfg(not(any(target_os = "ios", target_os = "android", target_arch = "wasm32")))]
pub(crate) fn shortcut_key(event: &winit::event::KeyEvent) -> Option<char> {
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    match event.key_without_modifiers() {
        winit::keyboard::Key::Character(c) => c.chars().next().map(|c| c.to_ascii_lowercase()),
        _ => None,
    }
}

/// Lowercase key; mobile and the browser have no unmodified character, so use the typed one.
#[cfg(any(target_os = "ios", target_os = "android", target_arch = "wasm32"))]
pub(crate) fn shortcut_key(event: &winit::event::KeyEvent) -> Option<char> {
    match &event.logical_key {
        winit::keyboard::Key::Character(c) => c.chars().next().map(|c| c.to_ascii_lowercase()),
        _ => None,
    }
}

/// The surface is destroyed on suspend: release and rebuild the window and renderer.
pub(crate) const SURFACE_LOST_ON_SUSPEND: bool = cfg!(target_os = "android");

/// The first frame can be drawn without waiting for a redraw request.
///
/// Windows sends no `WM_PAINT` to a hidden window, so it must draw before the window is shown.
pub(crate) const DRAW_ON_CREATE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// Windows fill the screen and need safe area insets.
pub(crate) const MOBILE: bool = cfg!(any(target_os = "ios", target_os = "android"));

/// Platform features of one window.
pub(crate) struct Native {
    /// Requests a redraw on each display refresh while running. `None` if creation failed.
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    clock: Option<FrameClock>,
}

#[cfg(target_os = "android")]
use android::FrameClock;
#[cfg(target_vendor = "apple")]
use apple::DisplayLink as FrameClock;

impl Native {
    /// The frame clock requests a redraw on each refresh (Apple platforms and Android).
    #[cfg_attr(
        not(any(target_vendor = "apple", target_os = "android")),
        allow(unused_variables)
    )]
    pub(crate) fn attach(window: &Arc<Window>) -> Native {
        #[cfg(target_os = "macos")]
        {
            apple::capture_inserted_text(window);
            apple::keep_window_drags(window);
        }
        Native {
            #[cfg(target_vendor = "apple")]
            clock: {
                let tick = Arc::clone(window);
                FrameClock::new(window, move || tick.request_redraw())
            },
            #[cfg(target_os = "android")]
            clock: FrameClock::new(window),
        }
    }

    /// Without it the caller animates on a timer.
    pub(crate) fn has_frame_clock(&self) -> bool {
        #[cfg(any(target_vendor = "apple", target_os = "android"))]
        return self.clock.is_some();
        #[cfg(not(any(target_vendor = "apple", target_os = "android")))]
        false
    }

    #[cfg_attr(
        not(any(target_vendor = "apple", target_os = "android")),
        allow(unused_variables)
    )]
    pub(crate) fn set_animating(&mut self, animating: bool) {
        #[cfg(any(target_vendor = "apple", target_os = "android"))]
        if let Some(clock) = &mut self.clock {
            clock.set_running(animating);
        }
    }
}

/// Adds text the input method inserted directly to a key event (macOS).
#[cfg(target_os = "macos")]
pub(crate) use apple::with_inserted_text as key_event;

/// No-op: winit provides the text here.
#[cfg(not(target_os = "macos"))]
pub(crate) fn key_event(event: KeyEvent) -> KeyEvent {
    event
}

/// Text input from a system control (iOS, Android).
#[cfg(any(target_os = "ios", target_os = "android"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TextEvent {
    Commit(String),
    /// Composing text; empty ends composition.
    Preedit(String),
    /// Backspace in an empty control.
    Backspace,
    Enter,
}

/// Syncs the system text control and returns true, where one handles input (iOS, and `CpuiActivity`
/// on Android). It shows or hides the keyboard by focus and resets when focus switches inputs. On
/// false the caller toggles the IME through winit.
#[cfg_attr(not(target_os = "ios"), allow(unused_variables))]
pub(crate) fn sync_text_field(
    window: &Arc<Window>,
    focused: bool,
    area: Option<Rect>,
    switched: bool,
) -> bool {
    #[cfg(target_os = "ios")]
    {
        apple::focus_text_field(window, focused, area, switched);
        true
    }
    #[cfg(target_os = "android")]
    {
        android::sync_text_input(focused, switched)
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        false
    }
}

/// Merges system control input into `input` (iOS, Android); `trace` logs to stderr.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn take_text(input: &mut Input, trace: bool) {
    use crate::input::Key;
    #[cfg(target_os = "ios")]
    let events = apple::take_text_events();
    #[cfg(target_os = "android")]
    let events = android::take_text_events();
    for event in events {
        if trace {
            eprintln!("cpui: text {event:?}");
        }
        match event {
            TextEvent::Commit(text) => input.text.push_str(&text),
            TextEvent::Preedit(text) => (input.preedit, input.preedit_cursor) = (text, None),
            TextEvent::Backspace => input.push_key(Key::Backspace),
            TextEvent::Enter => input.push_key(Key::Enter),
        }
    }
}

/// No system text control here.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn take_text(_input: &mut Input, _trace: bool) {}

#[cfg(test)]
mod tests;

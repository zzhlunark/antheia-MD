//! Windows: identity, opening and closing, the title bar, focus, asking for attention, and the
//! application badge.

use std::fmt::Display;
use std::hash::Hash;

use crate::app::Options;
use crate::id::Id;
use crate::style::Length;
use crate::ui::Ui;

/// Where the window buttons of an [integrated title bar](Options::integrated_title_bar) are, in
/// logical pixels; returned by [`Ui::title_bar_insets`].
///
/// Keep the controls of a bar at the top of the window [`left`](Self::left) and
/// [`right`](Self::right) clear of the buttons, and make the bar at least [`height`](Self::height)
/// tall so that its contents line up with them. All are zero with the system title bar and in
/// full screen.
///
/// # Examples
///
/// ```
/// use cpui::TitleBarInsets;
///
/// let insets = TitleBarInsets::new(78.0, 0.0, 28.0);
/// assert_eq!((insets.left, insets.right, insets.height), (78.0, 0.0, 28.0));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct TitleBarInsets {
    /// The width the window buttons take at the left, with their margins.
    pub left: f32,
    /// The width the window buttons take at the right, with their margins.
    pub right: f32,
    /// The height of the title bar.
    pub height: f32,
}

impl TitleBarInsets {
    /// Insets of `left`, `right` and `height`, as a host sets with
    /// [`Context::set_title_bar_insets`](crate::Context::set_title_bar_insets).
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::TitleBarInsets;
    ///
    /// let insets = TitleBarInsets::new(72.0, 0.0, 28.0);
    /// assert_eq!(insets.height, 28.0);
    /// ```
    pub const fn new(left: f32, right: f32, height: f32) -> TitleBarInsets {
        TitleBarInsets {
            left,
            right,
            height,
        }
    }
}

/// A window of the application.
///
/// The main window opened by [`run`](crate::run) is [`Window::MAIN`]. Other windows are opened by
/// name with [`Ui::open_window`], or with [`AppControl::open_window`](crate::AppControl::open_window)
/// when no window is being built.
///
/// All windows share one [`App`](crate::App): every window calls [`App::ui`](crate::App::ui) when
/// it draws a frame, and [`Ui::window`] tells which window is being built.
///
/// # Examples
///
/// ```
/// use cpui::{App, Options, Ui, Window};
///
/// #[derive(Default)]
/// struct Notes {
///     autosave: bool,
/// }
///
/// impl App for Notes {
///     fn ui(&mut self, ui: &mut Ui<'_>) {
///         if ui.window() == Window::named("settings") {
///             ui.switch(&mut self.autosave, "Autosave");
///             return;
///         }
///         if ui.button("Settings…").clicked() {
///             ui.open_window(Window::named("settings"), Options::new("Settings").size(360, 240));
///         }
///     }
/// }
/// # cpui::doctest::run(Notes::default());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Window(Id);

impl Window {
    /// The main window: the one opened by [`run`](crate::run).
    pub const MAIN: Window = Window(Id::ROOT);

    /// Returns the window named `key`. The same name is always the same window.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::Window;
    ///
    /// assert_eq!(Window::named("settings"), Window::named("settings"));
    /// assert_ne!(Window::named("settings"), Window::MAIN);
    /// // Several windows of the same kind can be told apart by number.
    /// assert_ne!(Window::named(("document", 1)), Window::named(("document", 2)));
    /// ```
    pub fn named(key: impl Hash) -> Window {
        Window(Id::ROOT.with(("window", key)))
    }
}

impl Ui<'_> {
    /// Returns the window being built.
    ///
    /// # Examples
    ///
    /// ```
    /// # use cpui::Window;
    /// # cpui::doctest::show(move |ui| {
    /// if ui.window() == Window::MAIN {
    ///     ui.title("Main window");
    /// } else {
    ///     ui.title("Settings");
    /// }
    /// # });
    /// ```
    pub fn window(&self) -> Window {
        self.ctx.window
    }

    /// Opens `window` after this frame, or raises it if open.
    ///
    /// The settings of the window itself in `options` apply to the new window, such as its title,
    /// size, position and decorations. All windows share the theme, appearance, fonts, keymap and
    /// locale, and these settings in `options` are ignored. iOS and Android have a single window,
    /// and the request is ignored there.
    ///
    /// # Examples
    ///
    /// ```
    /// # use cpui::{Options, Window};
    /// # cpui::doctest::show(move |ui| {
    /// if ui.button("About").clicked() {
    ///     let options = Options::new("About").size(320, 200).resizable(false);
    ///     ui.open_window(Window::named("about"), options);
    /// }
    /// # });
    /// ```
    pub fn open_window(&mut self, window: Window, options: Options) {
        self.ctx.open_windows.push((window, options));
    }

    /// Closes this window after the frame without asking
    /// [`App::close_requested`](crate::App::close_requested). After the last one, the app quits
    /// unless [`App::update`](crate::App::update) keeps it running.
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// if ui.button("Done").clicked() {
    ///     ui.close_window();
    /// }
    /// # });
    /// ```
    pub fn close_window(&mut self) {
        self.ctx.close_window = true;
    }

    /// Minimizes the window (antheia patch).
    pub fn minimize_window(&mut self) {
        self.ctx.window_command = 1;
    }

    /// Maximizes the window, or restores it when maximized (antheia patch).
    pub fn toggle_maximize(&mut self) {
        self.ctx.window_command = 2;
    }

    /// Whether the window is maximized (antheia patch).
    pub fn is_maximized(&self) -> bool {
        self.ctx.maximized
    }

    /// The window's outer position and size in logical pixels, when known (antheia patch).
    pub fn window_geometry(&self) -> Option<(f32, f32, f32, f32)> {
        self.ctx.outer
    }

    /// Returns whether the window `window` is open.
    ///
    /// # Examples
    ///
    /// ```
    /// # use cpui::{Button, Options, Window};
    /// # cpui::doctest::show(move |ui| {
    /// let settings = Window::named("settings");
    /// let open = ui.is_window_open(settings);
    /// if ui.button("Settings…").disabled(open).clicked() {
    ///     ui.open_window(settings, Options::new("Settings"));
    /// }
    /// # });
    /// ```
    pub fn is_window_open(&self, window: Window) -> bool {
        self.ctx.windows.contains(&window)
    }

    /// Where the window buttons of an [integrated title bar](Options::integrated_title_bar) are.
    /// All are zero with the system title bar and in full screen.
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// let bar = ui.title_bar_insets();
    /// ui.row().min_h(bar.height).pl(bar.left).pr(bar.right).drag_window().children(|ui| {
    ///     ui.text("Notes");
    /// });
    /// # });
    /// ```
    pub fn title_bar_insets(&self) -> TitleBarInsets {
        self.ctx.title_bar_insets
    }

    /// Returns where the window is on the screen: its top left corner, with the title bar, in
    /// logical pixels, as [`Options::position`] takes it. Keep it to open the window at the same
    /// place the next time. `None` where the system does not tell: on Wayland, the web and mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # let mut saved = None;
    /// # cpui::doctest::show(move |ui| {
    /// if let Some(position) = ui.window_position() {
    ///     saved = Some((position, ui.window_size()));
    /// }
    /// # });
    /// ```
    pub fn window_position(&self) -> Option<(f32, f32)> {
        self.ctx.position_read.set(true);
        self.ctx.window_position
    }

    /// Moves the window after the frame, so that its top left corner is at (`x`, `y`) on the
    /// screen, in logical pixels. Ignored on Wayland, where a window cannot place itself, and on
    /// mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// if ui.button("Move to the corner").clicked() {
    ///     ui.set_window_position(24, 24);
    /// }
    /// # });
    /// ```
    pub fn set_window_position(&mut self, x: impl Length, y: impl Length) {
        self.ctx.move_window = Some((x.px(), y.px()));
    }

    /// Resizes the window after the frame, so that its content is `width` × `height` logical
    /// pixels, within its minimum and maximum size. Ignored on mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # let mut compact = false;
    /// # cpui::doctest::show(move |ui| {
    /// if ui.checkbox(&mut compact, "Compact").changed() {
    ///     let (width, height) = if compact { (240, 120) } else { (560, 460) };
    ///     ui.set_window_size(width, height);
    /// }
    /// # });
    /// ```
    pub fn set_window_size(&mut self, width: impl Length, height: impl Length) {
        self.ctx.resize_window = Some((width.px(), height.px()));
    }

    /// Lets the pointer through the window to what is behind it, or stops doing so; see
    /// [`Options::click_through`]. A window the pointer goes through gets no clicks to turn this
    /// off with: do it from another window, a shortcut or a timer, through the state the windows
    /// share. Ignored on the web and mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # use cpui::Window;
    /// # let mut locked = false;
    /// # cpui::doctest::show(move |ui| {
    /// if ui.window() == Window::named("overlay") {
    ///     ui.set_click_through(locked);
    /// } else {
    ///     ui.switch(&mut locked, "Lock the overlay");
    /// }
    /// # });
    /// ```
    pub fn set_click_through(&mut self, click_through: bool) {
        self.ctx.click_through = Some(click_through);
    }

    /// Moves the window with the pointer while it is held down, as dragging a title bar does. Call
    /// it when a press on a drawn handle starts; for a container, use
    /// [`Container::drag_window`](crate::Container::drag_window). Mobile and the web ignore it.
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// let handle = ui.canvas(200, 28).paint(|_| {});
    /// if handle.pressed() {
    ///     ui.drag_window();
    /// }
    /// # });
    /// ```
    pub fn drag_window(&mut self) {
        self.ctx.drag_window = true;
    }

    /// Brings this window to the front and gives it the keyboard after the frame, restoring it if
    /// it is minimized: for example when the user picks a notification about it. Call it once,
    /// when that happens.
    ///
    /// Wayland lets a window take focus only from the user's own action, so there the window
    /// asks for attention instead, as with [`Attention::Informational`]. Ignored on the web and
    /// mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # let mut picked_notification = true;
    /// # cpui::doctest::show(move |ui| {
    /// if std::mem::take(&mut picked_notification) {
    ///     ui.focus_window();
    /// }
    /// # });
    /// ```
    pub fn focus_window(&mut self) {
        self.ctx.focus_window = true;
    }

    /// Asks for the user's attention without taking focus, for example while waiting for their
    /// approval. See [`Attention`] for what each system shows. The request ends when the window
    /// is focused or with [`Self::cancel_attention`].
    ///
    /// Asking again while a request is on does not restart it, so it can be asked every frame
    /// while waiting; once the window has been focused, asking again makes a new request. A
    /// focused window does not ask. Ignored on the web and mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # use cpui::Attention;
    /// # let waiting = true;
    /// # cpui::doctest::show(move |ui| {
    /// if waiting {
    ///     ui.request_attention(Attention::Critical);
    /// }
    /// # });
    /// ```
    pub fn request_attention(&mut self, attention: Attention) {
        self.ctx.attention = Some(Some(attention));
    }

    /// Stops asking for attention, as requested with [`Self::request_attention`]. Wayland ends a
    /// request only when the window is focused.
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// if ui.button("Approve").clicked() {
    ///     ui.cancel_attention();
    /// }
    /// # });
    /// ```
    pub fn cancel_attention(&mut self) {
        self.ctx.attention = Some(None);
    }

    /// Shows `text`, such as a count of unread items, on the application's icon after the frame:
    /// in the Dock on macOS, and over each window's taskbar button on Windows, where it fits
    /// about two characters. The badge stays until changed or [`Self::clear_badge`]. Setting the
    /// same text again, as every frame may, costs nothing. Ignored on Linux, which has no common
    /// badge, on the web and on mobile.
    ///
    /// # Examples
    ///
    /// ```
    /// # let unread = 3;
    /// # cpui::doctest::show(move |ui| {
    /// if unread > 0 {
    ///     ui.set_badge(unread);
    /// } else {
    ///     ui.clear_badge();
    /// }
    /// # });
    /// ```
    pub fn set_badge(&mut self, text: impl Display) {
        self.ctx.badge.set(text);
    }

    /// Removes the badge shown with [`Self::set_badge`].
    ///
    /// # Examples
    ///
    /// ```
    /// # cpui::doctest::show(move |ui| {
    /// if ui.button("Mark all as read").clicked() {
    ///     ui.clear_badge();
    /// }
    /// # });
    /// ```
    pub fn clear_badge(&mut self) {
        self.ctx.badge.clear();
    }
}

/// How a window asks for attention with [`Ui::request_attention`].
///
/// # Examples
///
/// ```
/// use cpui::Attention;
///
/// assert_ne!(Attention::Informational, Attention::Critical);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Attention {
    /// A passing signal: the Dock icon bounces once on macOS, and the taskbar button flashes on
    /// Windows. Linux marks the window as urgent.
    Informational,
    /// Until the user responds: the Dock icon bounces until the application is active on macOS,
    /// and the window and its taskbar button flash on Windows. Linux marks the window as urgent.
    Critical,
}

//! Translate the text selected in another application on a global shortcut
//! and show the result in a small window, the strip.
//!
//! The selection is read by `selection.rs` with all of its refusals. The
//! clipboard is never read. It is written only when Copy is pressed. Nothing
//! is written to the other application. See docs/shortcut-strip.md.
//!
//! The rules and the strip itself are the same on every system. Only the
//! shortcut is Windows-only. It lives in `strip/hotkey.rs`.

// Other systems build the strip and test it but have no shortcut to open it.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod hotkey;

use crate::preferences::language;
use crate::selection::{self, Outcome, Refusal};
use crate::{MainWindow, TranslationStrip};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use ut_core::CancelToken;
use ut_engine::QuickSession;

/// The keys, as written for people.
pub const SHORTCUT: &str = "Ctrl+Alt+T";

/// The size of the strip in logical pixels. `ui/strip.slint` uses the same.
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 170.0;
/// The gap between the strip and the bottom of the screen, in logical pixels.
/// It keeps the strip clear of a taskbar of the usual height.
const BOTTOM_GAP: f64 = 96.0;

const WORKING: &str = "Translating…";
const READING: &str = "Reading the selection…";
const BUSY: &str = "The app is working on something else. Try again when it has finished.";
const UNKNOWN_SOURCE: &str = "The language of the selection could not be identified. Choose Open in app and pick the source language.";
const NO_MODEL: &str = "No translation model is set up yet. Open the app to set one up.";
const EMPTY_RESULT: &str = "The translation came back empty.";

/// Whether the shortcut works, for the line in Help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    On,
    Off,
    Unavailable,
    Taken,
    Failed,
}

impl Availability {
    /// A stable name for the diagnostic file.
    pub fn code(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Unavailable => "unavailable",
            Self::Taken => "taken",
            Self::Failed => "failed",
        }
    }

    /// One or two plain sentences for the Help view.
    pub fn help_line(self) -> &'static str {
        match self {
            Self::On => {
                "Ctrl+Alt+T translates the text selected in another application and shows it in a small window. The shortcut is on. Start the app with --no-shortcut to turn it off."
            }
            Self::Off => {
                "The Ctrl+Alt+T selection shortcut is off for this session. Start the app without --no-shortcut to turn it on."
            }
            Self::Unavailable => "The selection shortcut is not available on this system.",
            Self::Taken => {
                "The Ctrl+Alt+T selection shortcut could not be registered because another program is using it. Close that program and start the app again."
            }
            Self::Failed => {
                "Windows did not accept the Ctrl+Alt+T selection shortcut, so it is off."
            }
        }
    }
}

/// Where one run of the shortcut stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is shown and nothing runs.
    Idle,
    /// The selection is being read. The strip is not opened yet.
    Reading,
    Translating,
    /// A translation is on screen.
    Shown,
    /// A reason is on screen and there is no translation.
    Refused,
}

/// The order of events for the shortcut. It holds no text and makes no calls,
/// so the same rules are tested on every system.
///
/// Each press that starts work gets a new run number. A result is used only
/// when it carries the current number and arrives in the phase that waits for
/// it, so the result of a run that was closed or replaced is dropped.
#[derive(Debug)]
pub struct Flow {
    phase: Phase,
    run: u64,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            run: 0,
        }
    }
}

impl Flow {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    fn current(&self, run: u64, phase: Phase) -> bool {
        self.run == run && self.phase == phase
    }

    /// A press of the shortcut. `None` while a run is reading or translating:
    /// that press is ignored. Otherwise a new run starts with its number.
    pub fn press(&mut self) -> Option<u64> {
        if matches!(self.phase, Phase::Reading | Phase::Translating) {
            return None;
        }
        self.run += 1;
        self.phase = Phase::Reading;
        Some(self.run)
    }

    /// The selection was read and will be translated.
    pub fn accepted(&mut self, run: u64) -> bool {
        let ok = self.current(run, Phase::Reading);
        if ok {
            self.phase = Phase::Translating;
        }
        ok
    }

    /// The run ends with a reason and no translation.
    pub fn refused(&mut self, run: u64) -> bool {
        let ok = self.current(run, Phase::Reading) || self.current(run, Phase::Translating);
        if ok {
            self.phase = Phase::Refused;
        }
        ok
    }

    /// The translation arrived.
    pub fn translated(&mut self, run: u64) -> bool {
        let ok = self.current(run, Phase::Translating);
        if ok {
            self.phase = Phase::Shown;
        }
        ok
    }

    /// The strip is closed. Returns whether a translation was still running
    /// and has to be stopped. Whatever that run delivers later is dropped.
    pub fn close(&mut self) -> bool {
        let running = self.phase == Phase::Translating;
        self.run += 1;
        self.phase = Phase::Idle;
        running
    }
}

/// Everything the strip shows. Built without a window so it can be tested.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub heading: String,
    pub translation: String,
    /// Shown in place of a translation.
    pub notice: String,
    pub warning: String,
    /// Whether Open in app has text to take over.
    pub can_open: bool,
    /// Whether the explicit opt-in Replace action can be attempted.
    pub can_replace: bool,
}

impl View {
    pub fn working(heading: String) -> Self {
        Self {
            heading,
            notice: WORKING.into(),
            ..Self::default()
        }
    }

    /// The reader's own sentence, as the main window shows it.
    pub fn refused(refusal: Refusal) -> Self {
        Self::notice(refusal.message())
    }

    pub fn notice(message: &str) -> Self {
        Self {
            notice: message.into(),
            ..Self::default()
        }
    }

    /// The text was read but there is no translation.
    pub fn failed(heading: String, message: String) -> Self {
        Self {
            heading,
            notice: message,
            can_open: true,
            ..Self::default()
        }
    }

    pub fn shown(heading: String, translation: String, warnings: &[String]) -> Self {
        let can_replace = !translation.is_empty();
        Self {
            heading,
            translation,
            warning: warning_line(warnings),
            can_open: true,
            can_replace,
            ..Self::default()
        }
    }
}

fn is_demo(backend: &str) -> bool {
    backend == "fake" || backend.starts_with("fake:")
}

/// The small line, such as "English to German". The demo backend is named so
/// that sample output is never mistaken for a translation.
pub fn heading(text: &str, source: &str, target: &str, backend: &str) -> String {
    let from = if source.eq_ignore_ascii_case("auto") {
        ut_core::identify_text(text)
            .source()
            .map(language)
            .unwrap_or("Original")
            .to_owned()
    } else {
        language(source).to_owned()
    };
    let demo = if is_demo(backend) { "Demo · " } else { "" };
    format!("{demo}{from} to {}", language(target))
}

/// All warnings in one plain line: the first one and how many more there are.
pub fn warning_line(warnings: &[String]) -> String {
    let Some(first) = warnings.first() else {
        return String::new();
    };
    let first = first.split_whitespace().collect::<Vec<_>>().join(" ");
    match warnings.len() - 1 {
        0 => first,
        1 => format!("{first} (and 1 more warning)"),
        n => format!("{first} (and {n} more warnings)"),
    }
}

/// The top-left corner that puts a window at the bottom centre of a screen.
/// All values are physical pixels. The window stays on the screen even when
/// it is larger than the screen.
pub fn bottom_centre(
    screen_origin: (i32, i32),
    screen_size: (u32, u32),
    window_size: (u32, u32),
    gap: u32,
) -> (i32, i32) {
    let free_x = i64::from(screen_size.0) - i64::from(window_size.0);
    let free_y = i64::from(screen_size.1) - i64::from(window_size.1) - i64::from(gap);
    let x = i64::from(screen_origin.0) + (free_x / 2).max(0);
    let y = i64::from(screen_origin.1) + free_y.max(0);
    (x as i32, y as i32)
}

fn apply(strip: &TranslationStrip, view: &View) {
    strip.set_heading(view.heading.as_str().into());
    strip.set_translation(view.translation.as_str().into());
    strip.set_notice(view.notice.as_str().into());
    strip.set_replacing(false);
    let content = if view.translation.is_empty() {
        &view.notice
    } else {
        &view.translation
    };
    strip.set_draft(content.as_str().into());
    strip.set_warning(view.warning.as_str().into());
    strip.set_can_open(view.can_open);
    strip.set_can_replace(view.can_replace);
    strip.set_replace_armed(false);
    strip.set_replaced(false);
    strip.set_copied(false);
}

/// Apply the result of an explicit opt-in Replace attempt on the strip.
/// On refusal, leaves `translation` and `can_open` intact so Copy/Open remain usable.
fn apply_replace_outcome(
    strip: &TranslationStrip,
    buffer: Option<&mut PreviewBuffer>,
    outcome: Result<(), selection::InsertGuardError>,
) {
    strip.set_replace_armed(false);
    strip.set_replacing(false);
    match outcome {
        Ok(()) => {
            if let Some(buf) = buffer {
                buf.target_writes += 1;
            }
            strip.set_replaced(true);
            strip.set_can_replace(false);
            strip.set_warning("".into());
        }
        Err(err) => {
            strip.set_replaced(false);
            strip.set_warning(format!("{} Use Copy or Open in app.", err.message()).into());
        }
    }
}

/// Replacement must not accidentally delete the selection, truncate a Win32
/// string at an embedded NUL, or bypass the selection length bound.
fn checked_draft(strip: &TranslationStrip) -> Option<String> {
    let draft = strip.get_draft();
    if strip.get_translation().is_empty()
        || draft.trim().is_empty()
        || draft.contains('\0')
        || draft.encode_utf16().count() > selection::MAX_UNITS
    {
        strip.set_warning("Enter a nonempty preview of up to 20,000 UTF-16 units.".into());
        return None;
    }
    Some(draft.to_string())
}

/// The settings of the Translate view at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Settings {
    project: String,
    source: String,
    target: String,
    formality: String,
    backend: String,
    glossary: String,
}

impl Settings {
    fn of(ui: &MainWindow) -> Self {
        Self {
            project: ui.get_project_id().to_string(),
            source: ui.get_source_lang().to_string(),
            target: ui.get_target_lang().to_string(),
            formality: ui.get_formality().to_string(),
            backend: ui.get_backend_spec().to_string(),
            glossary: ui.get_glossary_file().to_string(),
        }
    }

    fn heading(&self, text: &str) -> String {
        heading(text, &self.source, &self.target, &self.backend)
    }
}

/// What Open in app hands to the main window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub source: String,
    pub heading: String,
    pub translation: String,
    pub warning: String,
}

/// Read-only strip preview state proving translation preview never mutates target text
/// or clipboard, and requires explicit opt-in plus `verify_before_insert` before replacing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct PreviewBuffer {
    pub capture: selection::PreviewCapture,
    pub translation: String,
    pub explicit_insert_opt_in: bool,
    pub clipboard_writes: usize,
    pub target_writes: usize,
}

#[allow(dead_code)]
impl PreviewBuffer {
    /// Create a preview buffer from a non-mutating selection capture.
    pub fn new(capture: selection::PreviewCapture, translation: impl Into<String>) -> Self {
        Self {
            capture,
            translation: translation.into(),
            explicit_insert_opt_in: false,
            clipboard_writes: 0,
            target_writes: 0,
        }
    }

    /// Record an explicit user Copy action; never called automatically during preview.
    pub fn mark_copied(&mut self) {
        self.clipboard_writes += 1;
    }

    /// Build a preview-only plan without opting into target replacement.
    pub fn unopted_insert_plan(&self, project_id: impl Into<String>) -> selection::InsertPlan {
        self.capture
            .to_insert_plan(self.translation.clone(), project_id, false)
    }

    /// Explicitly opt in to prepare a focus-guarded replacement plan for the captured selection.
    pub fn opt_in_insert(&mut self, project_id: impl Into<String>) -> selection::InsertPlan {
        self.explicit_insert_opt_in = true;
        self.capture
            .to_insert_plan(self.translation.clone(), project_id, true)
    }

    /// Attempt guarded insertion through `selection::execute_guarded_insert`.
    /// Leaves target and clipboard untouched if verification fails.
    pub fn try_insert(
        &mut self,
        plan: &mut selection::InsertPlan,
        host: &mut dyn selection::InsertHost,
        project_locked: bool,
        cancel: &CancelToken,
    ) -> Result<(), selection::InsertGuardError> {
        selection::execute_guarded_insert(plan, host, project_locked, cancel)?;
        self.target_writes += 1;
        Ok(())
    }
}

/// Put the selection and its translation into the Translate view. The draft
/// that was there is replaced. Nothing is submitted.
pub fn fill_main(ui: &MainWindow, taken: &Taken) {
    // Drops an attached file and clears the old result.
    ui.invoke_compose_action("new".into());
    ui.set_task_mode("Translate".into());
    ui.set_active_tab(3);
    ui.set_selection_status("".into());
    ui.set_quick_source(taken.source.as_str().into());
    ui.set_quick_target(taken.translation.as_str().into());
    ui.set_quick_result_label(taken.heading.as_str().into());
    ui.set_quick_warnings_summary(taken.warning.as_str().into());
    ui.set_quick_details("".into());
    ui.set_quick_status(if taken.translation.is_empty() {
        "Brought in from the selection shortcut. Not translated yet.".into()
    } else {
        "Brought in from the selection shortcut.".into()
    });
}

/// The handle of the system window behind a Slint window, when there is one.
#[cfg(windows)]
fn system_handle(window: &slint::Window) -> Option<isize> {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .with_winit_window(|window| match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
        .flatten()
}

/// Put one of our windows in front so that Esc reaches it.
fn bring_forward(window: &slint::Window) {
    #[cfg(windows)]
    if let Some(handle) = system_handle(window) {
        hotkey::bring_forward(handle);
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Where the strip goes on the primary screen. `None` without a real window.
fn placement(window: &slint::Window) -> Option<slint::PhysicalPosition> {
    use slint::winit_030::WinitWindowAccessor;
    window
        .with_winit_window(|window| {
            let screen = window
                .primary_monitor()
                .or_else(|| window.current_monitor())?;
            let scale = screen.scale_factor();
            let px = |logical: f64| (logical * scale).round() as u32;
            let (x, y) = bottom_centre(
                (screen.position().x, screen.position().y),
                (screen.size().width, screen.size().height),
                (px(WIDTH), px(HEIGHT)),
                px(BOTTOM_GAP),
            );
            Some(slint::PhysicalPosition::new(x, y))
        })
        .flatten()
}

type CancelSlot = Arc<Mutex<Option<CancelToken>>>;

/// What a finished translation hands back to the window: the text and the
/// warning messages, or the error sentence.
type Translated = Result<(String, Vec<String>), String>;

struct Controller {
    ui: slint::Weak<MainWindow>,
    strip: TranslationStrip,
    flow: RefCell<Flow>,
    taken: RefCell<Option<Taken>>,
    capture: RefCell<Option<selection::PreviewCapture>>,
    preview: RefCell<Option<PreviewBuffer>>,
    origin: RefCell<Option<Settings>>,
    inserting: RefCell<Option<CancelToken>>,
    session: Arc<Mutex<QuickSession>>,
    cancel: CancelSlot,
    log: Option<PathBuf>,
}

thread_local! {
    /// The controller of the running app. Used on the window's thread only.
    static ACTIVE: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

/// Run `work` on the window's thread, if the app is still running.
fn on_ui(work: impl FnOnce(&Controller) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let controller = ACTIVE.with(|slot| slot.borrow().clone());
        if let Some(controller) = controller {
            work(&controller);
        }
    });
}

/// Add one line to the diagnostic file named by `--strip-log`.
fn append(path: &std::path::Path, event: &str, mut details: serde_json::Value) {
    details["event"] = event.into();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{details}");
    }
}

impl Controller {
    /// One line in the diagnostic file. It never contains selected or
    /// translated text, only a count and a digest.
    fn record(&self, event: &str, mut details: serde_json::Value) {
        if let Some(path) = &self.log {
            details["phase"] = format!("{:?}", self.flow.borrow().phase()).into();
            append(path, event, details);
        }
    }

    fn present(&self, event: &str, view: &View) {
        apply(&self.strip, view);
        if let Some(ui) = self.ui.upgrade() {
            self.strip.invoke_apply_theme(ui.get_appearance());
        }
        let window = self.strip.window();
        if !window.is_visible() {
            let position = self
                .ui
                .upgrade()
                .and_then(|ui| placement(ui.window()))
                .or_else(|| placement(window));
            if let Some(position) = position {
                window.set_position(position);
            }
            let _ = self.strip.show();
            // The first time, the system window exists only now.
            if let Some(position) = position.or_else(|| placement(window)) {
                window.set_position(position);
            }
            bring_forward(window);
        }
        self.record(
            event,
            serde_json::json!({
                "heading": view.heading,
                "chars": view.translation.chars().count(),
                "sha256": if view.translation.is_empty() {
                    String::new()
                } else {
                    ut_core::sha256_str(&view.translation).to_string()
                },
                "notice": view.notice,
                "has_warning": !view.warning.is_empty(),
                "can_open": view.can_open,
                "visible": window.is_visible(),
            }),
        );
    }

    fn refuse(&self, run: u64, event: &str, view: &View) {
        if self.flow.borrow_mut().refused(run) {
            self.present(event, view);
        }
    }

    /// The shortcut was pressed while `window` was in front.
    fn press(&self, window: isize) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(run) = self.flow.borrow_mut().press() else {
            self.record("ignored", serde_json::json!({}));
            return;
        };
        self.cancel_insert();
        *self.origin.borrow_mut() = Some(Settings::of(&ui));
        *self.taken.borrow_mut() = None;
        *self.capture.borrow_mut() = None;
        *self.preview.borrow_mut() = None;
        if ui.get_is_busy() || ui.get_selection_busy() {
            self.refuse(run, "busy", &View::notice(BUSY));
            return;
        }
        // An older result must not stay on screen as if it were the new one.
        // The strip is not opened here: the other window keeps the keyboard
        // until its selection has been read.
        if self.strip.window().is_visible() {
            apply(&self.strip, &View::notice(READING));
        }
        self.record("reading", serde_json::json!({}));
        let spawned = std::thread::Builder::new()
            .name("strip-selection".into())
            .spawn(move || {
                let outcome = if window == 0 {
                    Err(Refusal::NoWindow)
                } else {
                    selection::read_window_capture(window)
                };
                on_ui(move |controller| controller.read_capture(run, outcome));
            });
        if spawned.is_err() {
            self.refuse(run, "refused", &View::refused(Refusal::Failed));
        }
    }

    fn read_capture(&self, run: u64, capture: Result<selection::PreviewCapture, Refusal>) {
        if !self.flow.borrow().current(run, Phase::Reading) {
            return;
        }
        match capture {
            Ok(cap) => {
                let text = cap.selected_text.clone();
                let source = cap.source.clone();
                *self.capture.borrow_mut() = Some(cap);
                self.read(run, Outcome::Accepted { text, source });
            }
            Err(refusal) => {
                *self.capture.borrow_mut() = None;
                self.read(run, Outcome::Refused(refusal));
            }
        }
    }

    /// The read finished.
    fn read(&self, run: u64, outcome: Outcome) {
        let text = match outcome {
            Outcome::Accepted { text, .. } => text,
            Outcome::Refused(refusal) => {
                if self.flow.borrow_mut().refused(run) {
                    self.present("refused", &View::refused(refusal));
                    self.record("refusal", serde_json::json!({ "refusal": refusal.code() }));
                }
                return;
            }
        };
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        if ui.get_is_busy() {
            self.refuse(run, "busy", &View::notice(BUSY));
            return;
        }
        let settings = Settings::of(&ui);
        if self.origin.borrow().as_ref() != Some(&settings) {
            self.refuse(
                run,
                "changed",
                &View::notice("Translation settings changed. Select the text again."),
            );
            return;
        }
        let heading = settings.heading(&text);
        if settings.backend.trim().is_empty() {
            if self.flow.borrow_mut().refused(run) {
                *self.taken.borrow_mut() = Some(Taken {
                    source: text,
                    ..Taken::default()
                });
                self.present("no-model", &View::failed(heading, NO_MODEL.into()));
            }
            return;
        }
        if settings.source.eq_ignore_ascii_case("auto")
            && ut_core::identify_text(&text).source().is_err()
        {
            if self.flow.borrow_mut().refused(run) {
                *self.taken.borrow_mut() = Some(Taken {
                    source: text,
                    ..Taken::default()
                });
                self.present("failed", &View::failed(heading, UNKNOWN_SOURCE.into()));
            }
            return;
        }
        if !self.flow.borrow_mut().accepted(run) {
            return;
        }
        // One job at a time, as in the main window. Its Esc stops this too.
        ui.set_is_busy(true);
        let cancel = crate::register_cancel_token(&self.cancel);
        self.present("translating", &View::working(heading));
        let session = Arc::clone(&self.session);
        let job = (text.clone(), settings.clone(), cancel.clone());
        let spawned = std::thread::Builder::new()
            .name("strip-translate".into())
            .spawn(move || {
                let (text, settings, cancel) = job;
                let result: Translated = crate::quick_translate(
                    &session,
                    &settings.project,
                    &text,
                    &settings.source,
                    &settings.target,
                    &settings.backend,
                    &settings.formality,
                    &settings.glossary,
                    &cancel,
                )
                .map(|done| {
                    let warnings = done.warnings.into_iter().map(|w| w.message).collect();
                    (done.translation, warnings)
                })
                .map_err(|error| format!("Error: {error}"));
                on_ui(move |controller| controller.translated(run, text, settings, cancel, result));
            });
        if spawned.is_err() {
            self.translated(
                run,
                text,
                settings,
                cancel,
                Err("Error: the translation could not be started.".into()),
            );
        }
    }

    /// The translation finished, was stopped, or belongs to a closed run.
    fn translated(
        &self,
        run: u64,
        text: String,
        settings: Settings,
        cancel: CancelToken,
        result: Translated,
    ) {
        // This run set the busy flag, so it clears it, current or not.
        crate::clear_cancel_token(&self.cancel);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_is_busy(false);
        }
        if cancel.is_cancelled() {
            // Stopped from the main window. A closed strip is already idle.
            if self.flow.borrow_mut().refused(run) {
                self.close();
            }
            return;
        }
        let heading = settings.heading(&text);
        match result {
            Ok((translation, warnings)) if !translation.trim().is_empty() => {
                if !self.flow.borrow_mut().translated(run) {
                    self.record("dropped", serde_json::json!({}));
                    return;
                }
                let mut view = View::shown(heading, translation.clone(), &warnings);
                let cap_opt = self.capture.borrow().clone();
                if let Some(cap) = cap_opt {
                    *self.preview.borrow_mut() = Some(PreviewBuffer::new(cap, translation));
                    view.can_replace = true;
                } else {
                    *self.preview.borrow_mut() = None;
                    view.can_replace = false;
                }
                *self.taken.borrow_mut() = Some(Taken {
                    source: text,
                    heading: view.heading.clone(),
                    translation: view.translation.clone(),
                    warning: view.warning.clone(),
                });
                self.present("shown", &view);
            }
            other => {
                if !self.flow.borrow_mut().refused(run) {
                    self.record("dropped", serde_json::json!({}));
                    return;
                }
                *self.taken.borrow_mut() = Some(Taken {
                    source: text,
                    ..Taken::default()
                });
                let message = other.err().unwrap_or_else(|| EMPTY_RESULT.into());
                self.present("failed", &View::failed(heading, message));
            }
        }
    }

    fn cancel_insert(&self) {
        if let Some(token) = self.inserting.borrow_mut().take() {
            token.cancel();
        }
    }

    fn matches_origin(&self, ui: &MainWindow) -> bool {
        self.origin.borrow().as_ref() == Some(&Settings::of(ui))
    }

    /// Close or Esc. A running translation is stopped and its result dropped.
    fn close(&self) {
        self.cancel_insert();
        *self.origin.borrow_mut() = None;
        if self.flow.borrow_mut().close()
            && let Ok(slot) = self.cancel.lock()
            && let Some(cancel) = slot.as_ref()
        {
            cancel.cancel();
        }
        *self.taken.borrow_mut() = None;
        *self.capture.borrow_mut() = None;
        *self.preview.borrow_mut() = None;
        let _ = self.strip.hide();
        apply(&self.strip, &View::default());
        self.record("closed", serde_json::json!({}));
    }

    fn replace_selection(&self) {
        if !self.strip.get_replace_armed()
            || !self.strip.get_can_replace()
            || self.inserting.borrow().is_some()
        {
            return;
        }
        let Some(ui) = self.ui.upgrade() else {
            self.strip.set_replace_armed(false);
            return;
        };
        self.strip.set_replace_armed(false);
        let Some(draft) = checked_draft(&self.strip) else {
            return;
        };
        self.strip.set_can_replace(false);
        if !self.matches_origin(&ui) || ui.get_is_busy() {
            self.strip.set_warning(
                "Project or settings changed, or the app is busy. Select the text again.".into(),
            );
            return;
        }
        let run = self.flow.borrow().run;
        let project_id = ui.get_project_id().to_string();
        let project_locked = ui.get_project_locked();
        let mut plan = {
            let mut guard = self.preview.borrow_mut();
            let Some(buffer) = guard.as_mut() else {
                self.strip.set_replace_armed(false);
                return;
            };
            buffer.translation = draft;
            buffer.opt_in_insert(project_id)
        };
        self.strip.set_replacing(true);
        let cancel = CancelToken::new();
        *self.inserting.borrow_mut() = Some(cancel.clone());
        let spawned = std::thread::Builder::new()
            .name("strip-replace".into())
            .spawn(move || {
                let outcome = selection::replace_with_plan(&mut plan, project_locked, &cancel);
                on_ui(move |controller| {
                    if !controller.flow.borrow().current(run, Phase::Shown) {
                        return;
                    }
                    controller.inserting.borrow_mut().take();
                    let mut guard = controller.preview.borrow_mut();
                    apply_replace_outcome(&controller.strip, guard.as_mut(), outcome);
                    match outcome {
                        Ok(()) => controller.record(
                            "replaced",
                            serde_json::json!({
                                "allowed": true,
                                "mutated_target": true,
                                "clipboard_touched": false,
                            }),
                        ),
                        Err(err) => controller.record(
                            "replace-refused",
                            serde_json::json!({
                                "allowed": false,
                                "error": err.code(),
                                "mutated_target": false,
                                "clipboard_touched": false,
                            }),
                        ),
                    }
                });
            });
        if spawned.is_err() {
            self.cancel_insert();
            let mut guard = self.preview.borrow_mut();
            apply_replace_outcome(
                &self.strip,
                guard.as_mut(),
                Err(selection::InsertGuardError::Cancelled),
            );
        }
    }

    fn open_in_app(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(mut taken) = self.taken.borrow().clone() else {
            return;
        };
        if ui.get_is_busy() {
            self.strip.set_warning(BUSY.into());
            return;
        }
        if !self.matches_origin(&ui) {
            self.strip
                .set_warning("Project or settings changed. Select the text again.".into());
            return;
        }
        let Some(draft) = checked_draft(&self.strip) else {
            return;
        };
        if draft != taken.translation {
            taken.translation = draft;
            taken.warning = "Edited preview. Check the wording before use.".into();
        }
        fill_main(&ui, &taken);
        self.close();
        ui.window().set_minimized(false);
        let _ = ui.show();
        bring_forward(ui.window());
        self.record("opened", serde_json::json!({}));
    }
}

/// Keeps the shortcut registered. Dropping it unregisters the shortcut and
/// lets go of the strip.
pub struct Shortcut {
    #[cfg(windows)]
    _hotkey: Option<hotkey::Hotkey>,
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        if let Some(controller) = ACTIVE.with(|slot| slot.borrow_mut().take()) {
            controller.cancel_insert();
        }
    }
}

/// Register the shortcut and say whether that worked.
#[cfg(windows)]
fn register() -> (Availability, Option<hotkey::Hotkey>) {
    let pressed = |window| on_ui(move |controller| controller.press(window));
    match hotkey::register(hotkey::control_alt_t(), pressed) {
        Ok(hotkey) => (Availability::On, Some(hotkey)),
        Err(hotkey::Failure::Taken) => (Availability::Taken, None),
        Err(hotkey::Failure::Other) => (Availability::Failed, None),
    }
}

/// What Help says when the shortcut is not registered by choice or by system.
/// `None` means it should be registered now.
pub fn without_registering(supported: bool, off: bool, windowed: bool) -> Option<Availability> {
    if !supported {
        Some(Availability::Unavailable)
    } else if off || !windowed {
        Some(Availability::Off)
    } else {
        None
    }
}

fn argument(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

/// Set up the shortcut and the strip. `windowed` is false when the app only
/// draws a screenshot. `--no-shortcut` turns the shortcut off. Keep the
/// returned value for as long as the app runs.
pub fn install(
    ui: &MainWindow,
    args: &[String],
    session: Arc<Mutex<QuickSession>>,
    cancel: CancelSlot,
    windowed: bool,
) -> Shortcut {
    let off = args.iter().any(|a| a == "--no-shortcut");
    let fixed = without_registering(cfg!(windows), off, windowed);
    #[cfg(windows)]
    let (availability, hotkey) = match fixed {
        Some(availability) => (availability, None),
        None => register(),
    };
    #[cfg(not(windows))]
    let availability = fixed.unwrap_or(Availability::Unavailable);
    ui.set_shortcut_help(availability.help_line().into());
    // A diagnostic for scripts/test-shortcut-strip.ps1.
    let log = argument(args, "--strip-log").map(PathBuf::from);
    if let Some(path) = &log {
        append(
            path,
            "shortcut",
            serde_json::json!({ "state": availability.code(), "keys": SHORTCUT }),
        );
    }

    // The strip is made only when something can open it.
    if availability == Availability::On
        && let Ok(strip) = TranslationStrip::new()
    {
        let controller = Rc::new(Controller {
            ui: ui.as_weak(),
            strip,
            flow: RefCell::new(Flow::default()),
            taken: RefCell::new(None),
            capture: RefCell::new(None),
            preview: RefCell::new(None),
            origin: RefCell::new(None),
            inserting: RefCell::new(None),
            session,
            cancel,
            log,
        });
        let weak = Rc::downgrade(&controller);
        controller.strip.on_close_clicked({
            let weak = weak.clone();
            move || {
                if let Some(controller) = weak.upgrade() {
                    controller.close();
                }
            }
        });
        controller.strip.on_open_clicked({
            let weak = weak.clone();
            move || {
                if let Some(controller) = weak.upgrade() {
                    controller.open_in_app();
                }
            }
        });
        controller.strip.on_replace_clicked({
            let weak = weak.clone();
            move || {
                if let Some(controller) = weak.upgrade() {
                    controller.replace_selection();
                }
            }
        });
        controller.strip.on_copy_clicked(move || {
            if let Some(controller) = weak.upgrade() {
                controller.record("copied", serde_json::json!({}));
            }
        });
        ACTIVE.with(|slot| *slot.borrow_mut() = Some(controller));
    }
    Shortcut {
        #[cfg(windows)]
        _hotkey: hotkey,
    }
}

/// `--render-strip <png>`: draw the strip to a new file without opening a
/// window and without the shortcut. With `--text` the text is translated
/// through the same call as the shortcut uses. `--refusal <code>` draws a
/// refusal instead, `--working` the waiting state, and `--warning <text>`
/// adds a warning line. Returns the exit code.
pub fn render_command(args: &[String]) -> Option<i32> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    const SCALE: f32 = 1.5;
    let out = PathBuf::from(argument(args, "--render-strip")?);
    if out.exists() {
        crate::render_error("Choose a new screenshot filename");
    }
    let width = (WIDTH as f32 * SCALE) as u32;
    let height = (HEIGHT as f32 * SCALE) as u32;
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    surface.set_size(slint::PhysicalSize::new(width, height));
    surface.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: SCALE,
    });
    let (events, _inbox) = std::sync::mpsc::channel();
    slint::platform::set_platform(Box::new(crate::HeadlessShotPlatform {
        window: Rc::clone(&surface),
        events,
    }))
    .expect("install headless software platform");

    let source = argument(args, "--from").unwrap_or_else(|| "auto".into());
    let target = argument(args, "--to").unwrap_or_else(|| "de".into());
    // No backend is assumed. Without one the strip says that none is set up.
    let backend = argument(args, "--backend").unwrap_or_default();
    let view = if let Some(code) = argument(args, "--refusal") {
        let Some(refusal) = selection::ALL_REFUSALS
            .into_iter()
            .find(|refusal| refusal.code() == code)
        else {
            crate::render_error("Choose a refusal code from docs/selection.md");
        };
        View::refused(refusal)
    } else {
        let Some(text) = argument(args, "--text") else {
            crate::render_error("Choose --text or --refusal with --render-strip");
        };
        let heading = heading(&text, &source, &target, &backend);
        if backend.trim().is_empty() {
            View::failed(heading, NO_MODEL.into())
        } else if args.iter().any(|a| a == "--working") {
            View::working(heading)
        } else {
            match crate::quick_translate(
                &Mutex::new(QuickSession::default()),
                "default",
                &text,
                &source,
                &target,
                &backend,
                &argument(args, "--formality").unwrap_or_else(|| "default".into()),
                "",
                &CancelToken::new(),
            ) {
                Ok(done) => {
                    let mut warnings: Vec<String> =
                        done.warnings.into_iter().map(|w| w.message).collect();
                    warnings.extend(argument(args, "--warning"));
                    View::shown(heading, done.translation, &warnings)
                }
                Err(error) => View::failed(heading, format!("Error: {error}")),
            }
        }
    };

    let strip = TranslationStrip::new().expect("failed to make the strip");
    let theme = match argument(args, "--theme") {
        Some(name) if name.eq_ignore_ascii_case("dark") => "Dark",
        Some(name) if name.eq_ignore_ascii_case("light") => "Light",
        Some(name) if name.eq_ignore_ascii_case("system") => "System",
        Some(_) => crate::render_error("Choose --theme system, light or dark."),
        None => "System",
    };
    strip.invoke_apply_theme(theme.into());
    apply(&strip, &view);
    strip.show().expect("show headless strip");
    if let Err(error) =
        crate::write_software_screenshot_png(&surface, &out, width as usize, height as usize)
    {
        crate::render_error(&format!("Cannot save screenshot: {error}"));
    }
    println!(
        "{}",
        serde_json::json!({
            "heading": view.heading,
            "chars": view.translation.chars().count(),
            "result_sha256": ut_core::sha256_str(&view.translation).to_string(),
            "notice": view.notice,
            "warning": view.warning,
            "can_open": view.can_open,
            "dark": strip.get_dark(),
        })
    );
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
    use slint::platform::{Key, WindowEvent};
    use std::cell::Cell;

    #[test]
    fn a_run_goes_from_idle_through_reading_and_translating_to_shown() {
        let mut flow = Flow::default();
        assert_eq!(flow.phase(), Phase::Idle);
        let run = flow.press().expect("a press starts a run");
        assert_eq!(flow.phase(), Phase::Reading);
        assert!(flow.accepted(run));
        assert_eq!(flow.phase(), Phase::Translating);
        assert!(flow.translated(run));
        assert_eq!(flow.phase(), Phase::Shown);
        assert!(!flow.close(), "nothing is left to stop");
        assert_eq!(flow.phase(), Phase::Idle);
    }

    #[test]
    fn a_refused_read_ends_the_run_without_translating() {
        let mut flow = Flow::default();
        let run = flow.press().expect("run");
        assert!(flow.refused(run));
        assert_eq!(flow.phase(), Phase::Refused);
        // Nothing of that run is accepted afterwards.
        assert!(!flow.accepted(run));
        assert!(!flow.translated(run));
        assert_eq!(flow.phase(), Phase::Refused);
    }

    #[test]
    fn a_failed_translation_ends_the_run_with_a_reason() {
        let mut flow = Flow::default();
        let run = flow.press().expect("run");
        assert!(flow.accepted(run));
        assert!(flow.refused(run));
        assert_eq!(flow.phase(), Phase::Refused);
    }

    #[test]
    fn a_second_press_while_busy_is_ignored() {
        let mut flow = Flow::default();
        let run = flow.press().expect("run");
        assert_eq!(flow.press(), None, "ignored while reading");
        assert_eq!(flow.phase(), Phase::Reading);
        assert!(flow.accepted(run));
        assert_eq!(flow.press(), None, "ignored while translating");
        assert_eq!(flow.phase(), Phase::Translating);
        // The first run is untouched and still delivers.
        assert!(flow.translated(run));
        assert_eq!(flow.phase(), Phase::Shown);
    }

    #[test]
    fn a_press_after_a_result_or_a_refusal_starts_a_new_run() {
        let mut flow = Flow::default();
        let first = flow.press().expect("first");
        assert!(flow.accepted(first));
        assert!(flow.translated(first));
        let second = flow.press().expect("a shown result can be replaced");
        assert_ne!(first, second);
        assert_eq!(flow.phase(), Phase::Reading);
        assert!(flow.refused(second));
        let third = flow.press().expect("a refusal can be replaced");
        assert_ne!(second, third);
        // Late news from the earlier runs is not taken for the new one.
        assert!(!flow.accepted(first));
        assert!(!flow.refused(second));
        assert_eq!(flow.phase(), Phase::Reading);
    }

    #[test]
    fn closing_stops_a_running_translation_and_drops_its_result() {
        let mut flow = Flow::default();
        let run = flow.press().expect("run");
        assert!(flow.accepted(run));
        assert!(flow.close(), "the translation has to be stopped");
        assert_eq!(flow.phase(), Phase::Idle);
        assert!(!flow.translated(run), "a stale result is dropped");
        assert!(!flow.refused(run), "a stale error is dropped");
        assert_eq!(flow.phase(), Phase::Idle);
        // The next press starts cleanly and the old run cannot finish it.
        let next = flow.press().expect("next");
        assert!(flow.accepted(next));
        assert!(!flow.translated(run));
        assert_eq!(flow.phase(), Phase::Translating);
        assert!(flow.translated(next));
    }

    #[test]
    fn a_result_is_taken_only_in_the_phase_that_waits_for_it() {
        let mut flow = Flow::default();
        assert!(!flow.accepted(0));
        assert!(!flow.translated(0));
        assert!(!flow.refused(0));
        let run = flow.press().expect("run");
        assert!(!flow.translated(run), "not before the text was read");
        assert!(flow.accepted(run));
        assert!(!flow.accepted(run), "the text is taken once");
        assert!(flow.translated(run));
        assert!(!flow.translated(run));
        assert!(!flow.refused(run), "a shown result is not withdrawn");
        assert_eq!(flow.phase(), Phase::Shown);
    }

    #[test]
    fn the_heading_names_both_languages_and_marks_the_demo() {
        let text = "The train leaves at 09:30 from platform 4. Please bring the tickets.";
        assert_eq!(heading(text, "en", "de", "index:q4"), "English to German");
        assert_eq!(heading(text, "auto", "de", "index:q4"), "English to German");
        assert_eq!(
            heading(text, "en", "de", "fake"),
            "Demo · English to German"
        );
        assert_eq!(
            heading(text, "EN", "fr-CA", "fake:slow"),
            "Demo · English to French (Canada)"
        );
        // Only the demo backend is called a demo. No backend is not one.
        assert_eq!(heading(text, "en", "de", ""), "English to German");
        assert_eq!(
            heading(text, "en", "de", "ollama:qwen2.5:14b"),
            "English to German"
        );
        for view in [
            View::failed(heading(text, "auto", "de", ""), NO_MODEL.into()),
            View::working(heading(text, "auto", "de", "index:q4")),
            View::refused(Refusal::NoSelection),
        ] {
            let words = format!("{} {} {}", view.heading, view.notice, view.warning).to_lowercase();
            assert!(
                !words.contains("demo") && !words.contains("sample"),
                "{words}"
            );
        }
        // Too little to tell the language from.
        assert_eq!(heading("7", "auto", "de", "index:q4"), "Original to German");
    }

    #[test]
    fn warnings_become_one_plain_line() {
        assert_eq!(warning_line(&[]), "");
        assert_eq!(
            warning_line(&["A number\n changed.".into()]),
            "A number changed."
        );
        assert_eq!(
            warning_line(&["First.".into(), "Second.".into()]),
            "First. (and 1 more warning)"
        );
        assert_eq!(
            warning_line(&["First.".into(), "Second.".into(), "Third.".into()]),
            "First. (and 2 more warnings)"
        );
    }

    #[test]
    fn a_refusal_view_carries_the_readers_sentence_and_nothing_to_use() {
        for refusal in selection::ALL_REFUSALS {
            let view = View::refused(refusal);
            assert_eq!(view.notice, refusal.message());
            assert!(view.translation.is_empty());
            assert!(!view.can_open, "{refusal:?}");
        }
        let failed = View::failed("English to German".into(), "Error: no model".into());
        assert!(failed.translation.is_empty());
        assert!(
            failed.can_open,
            "the text that was read can still be opened"
        );
        let working = View::working("English to German".into());
        assert_eq!(working.notice, "Translating…");
        assert!(!working.can_open);
    }

    #[test]
    fn the_strip_sits_at_the_bottom_centre_and_stays_on_the_screen() {
        assert_eq!(
            bottom_centre((0, 0), (1920, 1080), (720, 170), 96),
            (600, 814)
        );
        // A screen at 150 percent, placed to the left of the first one.
        assert_eq!(
            bottom_centre((-2560, 120), (2560, 1440), (1080, 255), 144),
            (-1820, 1161)
        );
        // Larger than the screen: start at the screen's corner.
        assert_eq!(
            bottom_centre((10, 20), (640, 200), (720, 170), 96),
            (10, 20)
        );
    }

    #[test]
    fn help_says_whether_the_shortcut_is_on_off_or_unavailable() {
        assert_eq!(without_registering(true, false, true), None);
        assert_eq!(
            without_registering(true, true, true),
            Some(Availability::Off)
        );
        assert_eq!(
            without_registering(true, false, false),
            Some(Availability::Off)
        );
        for off in [false, true] {
            assert_eq!(
                without_registering(false, off, true),
                Some(Availability::Unavailable)
            );
        }
        let all = [
            Availability::On,
            Availability::Off,
            Availability::Unavailable,
            Availability::Taken,
            Availability::Failed,
        ];
        let lines: std::collections::BTreeSet<_> = all.iter().map(|a| a.help_line()).collect();
        let codes: std::collections::BTreeSet<_> = all.iter().map(|a| a.code()).collect();
        assert_eq!(lines.len(), all.len());
        assert_eq!(codes.len(), all.len());
        assert!(Availability::On.help_line().contains("is on"));
        assert!(Availability::On.help_line().contains("--no-shortcut"));
        assert!(Availability::Off.help_line().contains("is off"));
        assert!(
            Availability::Unavailable
                .help_line()
                .contains("not available on this system")
        );
        assert!(
            Availability::Taken
                .help_line()
                .contains("another program is using it")
        );
        for availability in all {
            assert!(availability.help_line().ends_with('.'), "{availability:?}");
            assert!(!availability.help_line().contains('—'));
        }
    }

    fn start_platform() {
        // The platform can be set once per thread.
        thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    }

    #[test]
    fn preview_is_bound_to_original_project_and_language_pair() {
        start_platform();
        let ui = MainWindow::new().expect("window");
        ui.set_project_id("rail".into());
        ui.set_target_lang("de".into());
        let origin = Settings::of(&ui);
        ui.set_project_id("clinic".into());
        assert_ne!(origin, Settings::of(&ui));
        ui.set_project_id("rail".into());
        ui.set_target_lang("ja".into());
        assert_ne!(origin, Settings::of(&ui));
        ui.set_target_lang("de".into());
        assert_eq!(origin, Settings::of(&ui));
    }

    fn strip() -> TranslationStrip {
        start_platform();
        let strip = TranslationStrip::new().expect("strip");
        strip.show().expect("show");
        strip
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        strip
    }

    fn controls(strip: &TranslationStrip) -> Vec<ElementHandle> {
        ElementQuery::from_root(strip)
            .match_descendants()
            .match_predicate(|element| {
                matches!(
                    element.accessible_role(),
                    Some(
                        AccessibleRole::Button
                            | AccessibleRole::Checkbox
                            | AccessibleRole::Combobox
                            | AccessibleRole::Slider
                            | AccessibleRole::Spinbox
                            | AccessibleRole::Switch
                            | AccessibleRole::Tab
                            | AccessibleRole::TextInput
                    )
                )
            })
            .find_all()
    }

    /// The names of the buttons, in order. The query can list a control more
    /// than once, so repeats are dropped. `button` checks that each name
    /// belongs to one button only.
    fn buttons(strip: &TranslationStrip) -> Vec<String> {
        let mut names: Vec<String> = controls(strip)
            .iter()
            .filter(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .map(|element| element.accessible_label().unwrap_or_default().to_string())
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        names.retain(|name| seen.insert(name.clone()));
        names
    }

    fn button(strip: &TranslationStrip, label: &str) -> ElementHandle {
        let mut found: Vec<_> = ElementHandle::find_by_accessible_label(strip, label)
            .filter(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .collect();
        assert_eq!(found.len(), 1, "one button named {label}");
        found.remove(0)
    }

    fn count(
        strip: &TranslationStrip,
        connect: impl FnOnce(&TranslationStrip, Rc<Cell<u32>>),
    ) -> Rc<Cell<u32>> {
        let seen = Rc::new(Cell::new(0));
        connect(strip, seen.clone());
        seen
    }

    fn shown() -> View {
        View::shown(
            "Demo · English to German".into(),
            "Der Zug fährt um 09:30 von Gleis 4.".into(),
            &["The time format was kept.".into()],
        )
    }

    fn states() -> Vec<(&'static str, View)> {
        vec![
            ("empty", View::default()),
            ("working", View::working("English to German".into())),
            ("shown", shown()),
            ("refused", View::refused(Refusal::Password)),
            (
                "failed",
                View::failed("English to German".into(), "Error: no model".into()),
            ),
        ]
    }

    #[test]
    fn every_control_has_a_name_in_every_state_and_there_are_four_buttons() {
        let strip = strip();
        for (name, view) in states() {
            apply(&strip, &view);
            assert!(!strip.get_replace_armed(), "{name}: never auto-armed");
            assert!(!strip.get_replaced(), "{name}: never auto-replaced");
            let unnamed: Vec<_> = controls(&strip)
                .into_iter()
                .filter(|e| e.accessible_label().is_none_or(|l| l.trim().is_empty()))
                .map(|e| format!("{:?} at {:?}", e.accessible_role(), e.absolute_position()))
                .collect();
            assert!(unnamed.is_empty(), "{name}: without a name: {unnamed:#?}");
            assert_eq!(
                buttons(&strip),
                ["Copy", "Replace selection", "Open in app", "Close"],
                "{name}: exactly these buttons"
            );
            for label in ["Copy", "Replace selection", "Open in app", "Close"] {
                button(&strip, label);
            }
            let field = if view.translation.is_empty() {
                "Message"
            } else {
                "Translation"
            };
            assert_eq!(
                ElementHandle::find_by_accessible_label(&strip, field)
                    .filter(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
                    .count(),
                1,
                "{name}: one text area named {field}"
            );
        }
    }

    #[test]
    fn preview_edits_stay_local_and_clear_between_selections() {
        let strip = strip();
        apply(&strip, &shown());
        let original = strip.get_translation();
        strip.set_draft("Mein neuer Text".into());
        assert_eq!(checked_draft(&strip).as_deref(), Some("Mein neuer Text"));
        assert_eq!(strip.get_translation(), original);
        assert!(!strip.get_replace_armed());
        assert!(!strip.get_copied());
        for invalid in [
            " ".to_owned(),
            "x\0y".to_owned(),
            "a".repeat(selection::MAX_UNITS + 1),
        ] {
            strip.set_draft(invalid.into());
            assert_eq!(checked_draft(&strip), None);
        }
        apply(&strip, &View::default());
        assert!(strip.get_draft().is_empty());
        apply(&strip, &shown());
        assert_eq!(strip.get_draft(), original);
        assert!(checked_draft(&strip).is_some());
    }

    #[test]
    fn escape_closes_the_strip_in_every_state() {
        let strip = strip();
        let closed = count(&strip, |strip, seen| {
            strip.on_close_clicked(move || seen.set(seen.get() + 1));
        });
        let mut expected = 0;
        for (name, view) in states() {
            apply(&strip, &view);
            let window = strip.window();
            let text = slint::SharedString::from(Key::Escape);
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
            expected += 1;
            assert_eq!(closed.get(), expected, "{name}");
        }
    }

    #[test]
    fn copy_open_and_close_each_run_their_own_callback() {
        let strip = strip();
        apply(&strip, &shown());
        let copied = count(&strip, |strip, seen| {
            strip.on_copy_clicked(move || seen.set(seen.get() + 1));
        });
        let opened = count(&strip, |strip, seen| {
            strip.on_open_clicked(move || seen.set(seen.get() + 1));
        });
        let closed = count(&strip, |strip, seen| {
            strip.on_close_clicked(move || seen.set(seen.get() + 1));
        });
        let seen = || (copied.get(), opened.get(), closed.get());

        assert!(!strip.get_copied());
        button(&strip, "Copy").invoke_accessible_default_action();
        assert_eq!(seen(), (1, 0, 0));
        assert!(strip.get_copied(), "Copy says that it copied");
        button(&strip, "Open in app").invoke_accessible_default_action();
        assert_eq!(seen(), (1, 1, 0));
        button(&strip, "Close").invoke_accessible_default_action();
        assert_eq!(seen(), (1, 1, 1));
        // The translation is shown as it is and named for a screen reader.
        let text: Vec<_> = ElementHandle::find_by_accessible_label(&strip, "Translation").collect();
        assert_eq!(text.len(), 1);
        assert_eq!(
            text[0].accessible_value().as_deref(),
            Some("Der Zug fährt um 09:30 von Gleis 4.")
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&strip, "The time format was kept.").count(),
            1,
            "the warning is on screen"
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&strip, "Demo · English to German").count(),
            1,
            "the heading names the demo"
        );
    }

    #[test]
    fn a_refusal_shows_the_reason_and_no_translation() {
        let strip = strip();
        let copied = count(&strip, |strip, seen| {
            strip.on_copy_clicked(move || seen.set(seen.get() + 1));
        });
        let opened = count(&strip, |strip, seen| {
            strip.on_open_clicked(move || seen.set(seen.get() + 1));
        });
        let closed = count(&strip, |strip, seen| {
            strip.on_close_clicked(move || seen.set(seen.get() + 1));
        });
        // A result was on screen before. None of it may stay.
        apply(&strip, &shown());
        for refusal in [Refusal::Password, Refusal::NoSelection, Refusal::Elevated] {
            apply(&strip, &View::refused(refusal));
            assert_eq!(strip.get_translation(), "");
            assert_eq!(
                ElementHandle::find_by_accessible_label(&strip, "Translation").count(),
                0
            );
            let message: Vec<_> =
                ElementHandle::find_by_accessible_label(&strip, "Message").collect();
            assert_eq!(message.len(), 1);
            assert_eq!(
                message[0].accessible_value().as_deref(),
                Some(refusal.message()),
                "the same sentence as the main window"
            );
            assert_eq!(
                ElementHandle::find_by_accessible_label(&strip, "The time format was kept.")
                    .count(),
                0,
                "the old warning is gone"
            );
            // Nothing to copy and nothing to open.
            button(&strip, "Copy").invoke_accessible_default_action();
            button(&strip, "Open in app").invoke_accessible_default_action();
            assert_eq!((copied.get(), opened.get()), (0, 0), "{refusal:?}");
            assert!(!strip.get_copied());
        }
        button(&strip, "Close").invoke_accessible_default_action();
        assert_eq!(closed.get(), 1);
    }

    #[test]
    fn while_translating_only_close_does_anything() {
        let strip = strip();
        let copied = count(&strip, |strip, seen| {
            strip.on_copy_clicked(move || seen.set(seen.get() + 1));
        });
        let opened = count(&strip, |strip, seen| {
            strip.on_open_clicked(move || seen.set(seen.get() + 1));
        });
        apply(&strip, &View::working("English to German".into()));
        let message: Vec<_> = ElementHandle::find_by_accessible_label(&strip, "Message").collect();
        assert_eq!(message.len(), 1);
        assert_eq!(
            message[0].accessible_value().as_deref(),
            Some("Translating…")
        );
        button(&strip, "Copy").invoke_accessible_default_action();
        button(&strip, "Open in app").invoke_accessible_default_action();
        assert_eq!((copied.get(), opened.get()), (0, 0));
    }

    #[test]
    fn a_new_translation_resets_the_copied_note() {
        let strip = strip();
        apply(&strip, &shown());
        button(&strip, "Copy").invoke_accessible_default_action();
        assert!(strip.get_copied());
        apply(&strip, &View::refused(Refusal::NoSelection));
        assert!(!strip.get_copied());
    }

    #[test]
    fn open_in_app_fills_the_translate_view_and_submits_nothing() {
        start_platform();
        let ui = MainWindow::new().expect("window");
        ui.show().expect("show");
        ui.set_active_tab(7);
        ui.set_quick_source("An older draft".into());
        let submitted = Rc::new(Cell::new(0));
        let seen = submitted.clone();
        ui.on_translate_text_clicked(move || seen.set(seen.get() + 1));
        let taken = Taken {
            source: "The train leaves at 09:30.".into(),
            heading: "Demo · English to German".into(),
            translation: "Der Zug fährt um 09:30.".into(),
            warning: "The time format was kept.".into(),
        };
        fill_main(&ui, &taken);
        assert_eq!(ui.get_active_tab(), 3);
        assert_eq!(ui.get_quick_source(), "The train leaves at 09:30.");
        assert_eq!(ui.get_quick_target(), "Der Zug fährt um 09:30.");
        assert_eq!(ui.get_quick_result_label(), "Demo · English to German");
        assert_eq!(ui.get_quick_warnings_summary(), "The time format was kept.");
        assert_eq!(submitted.get(), 0);

        // Text that could not be translated arrives without a result.
        fill_main(
            &ui,
            &Taken {
                source: "7".into(),
                ..Taken::default()
            },
        );
        assert_eq!(ui.get_quick_source(), "7");
        assert_eq!(ui.get_quick_target(), "");
        assert!(ui.get_quick_status().contains("Not translated yet"));
        assert_eq!(submitted.get(), 0);
    }

    #[test]
    fn the_main_window_shows_the_help_line_it_is_given() {
        start_platform();
        let ui = MainWindow::new().expect("window");
        ui.show().expect("show");
        ui.set_active_tab(7);
        for availability in [
            Availability::On,
            Availability::Off,
            Availability::Unavailable,
            Availability::Taken,
        ] {
            ui.set_shortcut_help(availability.help_line().into());
            assert_eq!(
                ElementHandle::find_by_accessible_label(&ui, availability.help_line()).count(),
                1,
                "{availability:?}"
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_say_that_the_shortcut_is_not_available() {
        start_platform();
        let ui = MainWindow::new().expect("window");
        let _shortcut = install(
            &ui,
            &[],
            Arc::new(Mutex::new(QuickSession::default())),
            Arc::new(Mutex::new(None)),
            true,
        );
        assert_eq!(
            ui.get_shortcut_help(),
            Availability::Unavailable.help_line()
        );
        assert!(ACTIVE.with(|slot| slot.borrow().is_none()));
    }

    struct StripInsertHost {
        exists: bool,
        foreground: isize,
        facts: Result<selection::Facts, Refusal>,
        selection: Result<Vec<String>, Refusal>,
        after: Option<selection::Identity>,
        writes: Vec<String>,
    }

    impl StripInsertHost {
        fn matching(identity: selection::Identity, selected: &str) -> Self {
            Self {
                exists: true,
                foreground: identity.window,
                facts: Ok(selection::Facts {
                    identity: identity.clone(),
                    is_password: Some(false),
                    target_elevated: Some(false),
                    self_elevated: false,
                    is_own_process: false,
                    has_text_pattern: true,
                }),
                selection: Ok(vec![selected.into()]),
                after: Some(identity),
                writes: Vec::new(),
            }
        }
    }

    impl selection::InsertHost for StripInsertHost {
        fn window_exists(&self, _window: isize) -> bool {
            self.exists
        }
        fn foreground_window(&self) -> isize {
            self.foreground
        }
        fn facts(&mut self) -> Result<selection::Facts, Refusal> {
            self.facts.clone()
        }
        fn current_selection(&mut self) -> Result<Vec<String>, Refusal> {
            self.selection.clone()
        }
        fn identity_after(&mut self) -> Option<selection::Identity> {
            self.after.clone()
        }
        fn replace_selection(
            &mut self,
            replacement: &str,
        ) -> Result<(), selection::InsertGuardError> {
            self.writes.push(replacement.to_string());
            Ok(())
        }
    }

    #[test]
    fn strip_preview_keeps_target_and_clipboard_untouched_and_guards_explicit_insert() {
        let mut flow = Flow::default();
        let run = flow.press().expect("press");
        assert!(flow.accepted(run));
        assert!(flow.translated(run));
        assert_eq!(flow.phase(), Phase::Shown);

        let identity = selection::Identity {
            process_id: 77,
            window: 0x1234,
            runtime_id: vec![1, 2],
            control_type: 50004,
            class_name: "Edit".into(),
        };
        let capture = selection::PreviewCapture {
            backend: selection::SelectionBackend::WindowsUia,
            identity: identity.clone(),
            foreground_window: 0x1234,
            selected_text: "Train at 09:30".into(),
            source: "notepad".into(),
            clipboard_touched: false,
            target_mutated: false,
        };
        let mut preview = PreviewBuffer::new(capture, "Zug um 09:30");
        assert!(!preview.explicit_insert_opt_in);
        assert_eq!(preview.clipboard_writes, 0);
        assert_eq!(preview.target_writes, 0);

        // Preview-only plan cannot mutate target or clipboard.
        let mut unopted = preview.unopted_insert_plan("rail");
        let mut host = StripInsertHost::matching(identity.clone(), "Train at 09:30");
        let cancel = CancelToken::new();
        assert_eq!(
            preview.try_insert(&mut unopted, &mut host, false, &cancel),
            Err(selection::InsertGuardError::Cancelled)
        );
        assert!(host.writes.is_empty());
        assert_eq!(preview.clipboard_writes, 0);
        assert_eq!(preview.target_writes, 0);

        // Guarded opt-in insert still aborts on focus change, selection change, or project lock.
        let mut armed = preview.opt_in_insert("rail");
        host.foreground = 0x9999;
        assert_eq!(
            preview.try_insert(&mut armed, &mut host, false, &cancel),
            Err(selection::InsertGuardError::FocusChanged)
        );
        assert!(host.writes.is_empty());

        let mut armed = preview.opt_in_insert("rail");
        host.foreground = 0x1234;
        host.selection = Ok(vec!["Train at 10:30".into()]);
        assert_eq!(
            preview.try_insert(&mut armed, &mut host, false, &cancel),
            Err(selection::InsertGuardError::SelectionChanged)
        );
        assert!(host.writes.is_empty());

        let mut armed = preview.opt_in_insert("rail");
        host.selection = Ok(vec!["Train at 09:30".into()]);
        assert_eq!(
            preview.try_insert(&mut armed, &mut host, true, &cancel),
            Err(selection::InsertGuardError::ProjectLocked)
        );
        assert!(host.writes.is_empty());

        // Only when every precondition matches does explicit insert write once.
        let mut armed = preview.opt_in_insert("rail");
        assert_eq!(
            preview.try_insert(&mut armed, &mut host, false, &cancel),
            Ok(())
        );
        assert_eq!(armed.phase, selection::PreviewInsertPhase::Inserted);
        assert_eq!(host.writes, ["Zug um 09:30"]);
        assert_eq!(preview.target_writes, 1);
        assert_eq!(preview.clipboard_writes, 0);
    }

    #[test]
    fn strip_replace_button_arms_opt_in_and_falls_back_safely_on_refusal() {
        let strip = strip();
        apply(&strip, &shown());
        assert!(!strip.get_replace_armed());
        assert!(!strip.get_replaced());
        assert!(strip.get_can_replace());

        let replaced_clicks = count(&strip, |strip, seen| {
            strip.on_replace_clicked(move || seen.set(seen.get() + 1));
        });
        button(&strip, "Replace selection").invoke_accessible_default_action();
        assert_eq!(replaced_clicks.get(), 1);
        assert!(strip.get_replace_armed());

        let identity = selection::Identity {
            process_id: 77,
            window: 0x1234,
            runtime_id: vec![1, 2],
            control_type: 50004,
            class_name: "Edit".into(),
        };
        let capture = selection::PreviewCapture {
            backend: selection::SelectionBackend::WindowsUia,
            identity,
            foreground_window: 0x1234,
            selected_text: "Train at 09:30".into(),
            source: "notepad".into(),
            clipboard_touched: false,
            target_mutated: false,
        };
        let mut buffer = PreviewBuffer::new(capture, "Der Zug fährt um 09:30 von Gleis 4.");

        // On refusal (e.g. FocusChanged), translation and Copy/Open stay available.
        apply_replace_outcome(
            &strip,
            Some(&mut buffer),
            Err(selection::InsertGuardError::FocusChanged),
        );
        assert!(!strip.get_replace_armed());
        assert!(!strip.get_replaced());
        assert!(strip.get_can_open());
        assert_eq!(
            strip.get_translation(),
            "Der Zug fährt um 09:30 von Gleis 4."
        );
        assert!(strip.get_warning().contains("Use Copy or Open in app."));
        assert_eq!(buffer.target_writes, 0);
        assert_eq!(buffer.clipboard_writes, 0);

        // Copy still works as safe fallback.
        let copied = count(&strip, |strip, seen| {
            strip.on_copy_clicked(move || seen.set(seen.get() + 1));
        });
        button(&strip, "Copy").invoke_accessible_default_action();
        assert_eq!(copied.get(), 1);
        assert!(strip.get_copied());

        // On success, replaced flips true and target_writes increments without touching clipboard.
        apply_replace_outcome(&strip, Some(&mut buffer), Ok(()));
        assert!(strip.get_replaced());
        assert!(!strip.get_can_replace());
        assert_eq!(buffer.target_writes, 1);
        assert_eq!(buffer.clipboard_writes, 0);
    }
}

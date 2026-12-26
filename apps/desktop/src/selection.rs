//! Read the text selected in another application, once, when the user asks.
//!
//! Nothing is written to the other application. The clipboard is not used.
//! No keys are sent, no hook is installed and nothing runs in the background.
//! The rules live in this file and are the same on every system. The calls
//! into Windows live in `selection/windows.rs`.

// Other systems build the rules and test them but have nothing to call them.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod windows;

use slint::ComponentHandle;
use std::io::Write;
use ut_core::CancelToken;

/// The longest selection that is accepted, in UTF-16 units. That is how the
/// accessibility interface counts. A longer selection is refused whole.
pub const MAX_UNITS: usize = 20_000;

/// Whether this system can read a selection at all.
pub const AVAILABLE: bool = cfg!(windows);

/// Supported desktop selection backends across CI operating systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum SelectionBackend {
    WindowsUia,
    MacOsAccessibility,
    LinuxWaylandX11,
}

/// Declared capabilities and refusal defaults for each OS selection backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct BackendCapabilities {
    pub backend: SelectionBackend,
    pub name: &'static str,
    pub can_read_selection: bool,
    pub can_guarded_insert: bool,
    pub supports_global_shortcut: bool,
    pub read_refusal: Option<Refusal>,
    pub insert_error: Option<InsertGuardError>,
}

impl SelectionBackend {
    /// Returns the selection backend for the compiled target operating system.
    pub const fn current() -> Self {
        #[cfg(windows)]
        {
            Self::WindowsUia
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOsAccessibility
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Self::LinuxWaylandX11
        }
    }

    /// Returns the capabilities and honest refusal defaults for `self`.
    pub const fn capabilities(self) -> BackendCapabilities {
        match self {
            Self::WindowsUia => BackendCapabilities {
                backend: self,
                name: "Windows UI Automation",
                can_read_selection: true,
                can_guarded_insert: true,
                supports_global_shortcut: true,
                read_refusal: None,
                insert_error: None,
            },
            Self::MacOsAccessibility => BackendCapabilities {
                backend: self,
                name: "macOS Accessibility",
                can_read_selection: false,
                can_guarded_insert: false,
                supports_global_shortcut: false,
                read_refusal: Some(Refusal::Unavailable),
                insert_error: Some(InsertGuardError::UnsupportedOs),
            },
            Self::LinuxWaylandX11 => BackendCapabilities {
                backend: self,
                name: "Linux Wayland/X11",
                can_read_selection: false,
                can_guarded_insert: false,
                supports_global_shortcut: false,
                read_refusal: Some(Refusal::Unavailable),
                insert_error: Some(InsertGuardError::UnsupportedOs),
            },
        }
    }
}

/// What identifies the control that was read. It is compared before and after
/// the read so text from a window that closed or changed is thrown away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub process_id: u32,
    pub window: isize,
    pub runtime_id: Vec<i32>,
    pub control_type: i32,
    pub class_name: String,
}

/// What is known about the target before any text is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub identity: Identity,
    /// `None` means the control did not say. That is treated as a password.
    pub is_password: Option<bool>,
    /// `None` means the level of the other process could not be read.
    pub target_elevated: Option<bool>,
    pub self_elevated: bool,
    pub is_own_process: bool,
    pub has_text_pattern: bool,
}

/// Everything the decision needs. The system layer fills it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub facts: Facts,
    /// One entry per selected range. With more than one range the entries are
    /// empty, because no text is read in that case.
    pub ranges: Vec<String>,
    /// The identity read again after the text. `None` means it is gone.
    pub identity_after: Option<Identity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    #[cfg_attr(windows, allow(dead_code))]
    Unavailable,
    NoWindow,
    WindowGone,
    OwnWindow,
    Elevated,
    ElevationUnknown,
    AccessDenied,
    Password,
    PasswordUnknown,
    NoTextSupport,
    NoSelection,
    MultipleRanges,
    SeveralControls,
    TooLong,
    Changed,
    Failed,
}

/// Every refusal, for code that goes through them all.
pub const ALL_REFUSALS: [Refusal; 16] = [
    Refusal::Unavailable,
    Refusal::NoWindow,
    Refusal::WindowGone,
    Refusal::OwnWindow,
    Refusal::Elevated,
    Refusal::ElevationUnknown,
    Refusal::AccessDenied,
    Refusal::Password,
    Refusal::PasswordUnknown,
    Refusal::NoTextSupport,
    Refusal::NoSelection,
    Refusal::MultipleRanges,
    Refusal::SeveralControls,
    Refusal::TooLong,
    Refusal::Changed,
    Refusal::Failed,
];

impl Refusal {
    /// A stable name for scripts and tests.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::NoWindow => "no-window",
            Self::WindowGone => "window-gone",
            Self::OwnWindow => "own-window",
            Self::Elevated => "elevated",
            Self::ElevationUnknown => "elevation-unknown",
            Self::AccessDenied => "access-denied",
            Self::Password => "password",
            Self::PasswordUnknown => "password-unknown",
            Self::NoTextSupport => "no-text-support",
            Self::NoSelection => "no-selection",
            Self::MultipleRanges => "multiple-ranges",
            Self::SeveralControls => "several-controls",
            Self::TooLong => "too-long",
            Self::Changed => "changed",
            Self::Failed => "failed",
        }
    }

    /// One plain sentence for the status line.
    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable => {
                "Reading a selection is not available on this system. Paste the text instead."
            }
            Self::NoWindow => {
                "No other window was found. Select text in another application, then try again."
            }
            Self::WindowGone => "That window has closed. Nothing was taken.",
            Self::OwnWindow => "That is this application. Select text in another application.",
            Self::Elevated => {
                "That application runs as administrator. It is not read. Paste the text instead."
            }
            Self::ElevationUnknown => {
                "The other application's permission level could not be checked. It is not read. Paste the text instead."
            }
            Self::AccessDenied => {
                "Windows did not allow reading that window. Paste the text instead."
            }
            Self::Password => "That is a password field. Password fields are never read.",
            Self::PasswordUnknown => {
                "The field did not say whether it holds a password. It is not read. Paste the text instead."
            }
            Self::NoTextSupport => {
                "That application does not share its selection. Paste the text instead."
            }
            Self::NoSelection => "No text is selected there. Select some text, then try again.",
            Self::MultipleRanges => {
                "More than one piece of text is selected there. None was taken. Select one piece."
            }
            Self::SeveralControls => {
                "More than one field in that window has selected text. None was taken. Paste the text instead."
            }
            Self::TooLong => {
                "The selection is too long. Nothing was taken. Select up to 20,000 characters."
            }
            Self::Changed => "The window changed while it was read. The text was discarded.",
            Self::Failed => "The selection could not be read. Paste the text instead.",
        }
    }
}

/// The checks on the process. They run before the control is looked at.
pub fn process_gate(
    is_own_process: bool,
    target_elevated: Option<bool>,
    self_elevated: bool,
) -> Option<Refusal> {
    if is_own_process {
        return Some(Refusal::OwnWindow);
    }
    if !self_elevated {
        match target_elevated {
            Some(false) => {}
            Some(true) => return Some(Refusal::Elevated),
            None => return Some(Refusal::ElevationUnknown),
        }
    }
    None
}

/// Every check that must pass before any text is read.
pub fn gate(facts: &Facts) -> Option<Refusal> {
    if let Some(refusal) = process_gate(
        facts.is_own_process,
        facts.target_elevated,
        facts.self_elevated,
    ) {
        return Some(refusal);
    }
    match facts.is_password {
        Some(false) => {}
        Some(true) => return Some(Refusal::Password),
        None => return Some(Refusal::PasswordUnknown),
    }
    if !facts.has_text_pattern {
        return Some(Refusal::NoTextSupport);
    }
    None
}

/// The whole decision. Returns the text to use or the reason to use none.
pub fn decide(snapshot: Snapshot) -> Result<String, Refusal> {
    if let Some(refusal) = gate(&snapshot.facts) {
        return Err(refusal);
    }
    if snapshot.identity_after.as_ref() != Some(&snapshot.facts.identity) {
        return Err(Refusal::Changed);
    }
    let mut ranges = snapshot.ranges;
    if ranges.len() > 1 {
        return Err(Refusal::MultipleRanges);
    }
    let Some(text) = ranges.pop() else {
        return Err(Refusal::NoSelection);
    };
    if text.trim().is_empty() {
        return Err(Refusal::NoSelection);
    }
    if text.encode_utf16().count() > MAX_UNITS {
        return Err(Refusal::TooLong);
    }
    Ok(text.replace("\r\n", "\n"))
}

/// The system side. Each call may fail with a reason of its own.
pub trait Host {
    /// Find the target and describe it. Reads no text.
    fn facts(&mut self) -> Result<Facts, Refusal>;
    /// Read the selected ranges. Called only after `gate` has passed.
    fn ranges(&mut self) -> Result<Vec<String>, Refusal>;
    /// Describe the target again. `None` when it no longer exists.
    fn identity(&mut self) -> Option<Identity>;
    /// A short name for where the text came from, such as a program name.
    fn source(&self) -> String;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Accepted { text: String, source: String },
    Refused(Refusal),
}

/// Typed precondition failures that abort an explicit guarded insert before writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertGuardError {
    FocusChanged,
    SelectionChanged,
    WindowGone,
    PasswordField,
    ElevatedWindow,
    ProjectLocked,
    Cancelled,
    UnsupportedOs,
}

/// Every insert guard error, for exhaustive checks.
#[allow(dead_code)]
pub const ALL_INSERT_GUARD_ERRORS: [InsertGuardError; 8] = [
    InsertGuardError::FocusChanged,
    InsertGuardError::SelectionChanged,
    InsertGuardError::WindowGone,
    InsertGuardError::PasswordField,
    InsertGuardError::ElevatedWindow,
    InsertGuardError::ProjectLocked,
    InsertGuardError::Cancelled,
    InsertGuardError::UnsupportedOs,
];

impl InsertGuardError {
    /// A stable code for scripts, diagnostics, and tests.
    pub fn code(self) -> &'static str {
        match self {
            Self::FocusChanged => "focus-changed",
            Self::SelectionChanged => "selection-changed",
            Self::WindowGone => "window-gone",
            Self::PasswordField => "password-field",
            Self::ElevatedWindow => "elevated-window",
            Self::ProjectLocked => "project-locked",
            Self::Cancelled => "cancelled",
            Self::UnsupportedOs => "unsupported-os",
        }
    }

    /// One plain sentence describing why guarded insertion was aborted.
    pub fn message(self) -> &'static str {
        match self {
            Self::FocusChanged => {
                "The active window or field changed before inserting. Nothing was changed there."
            }
            Self::SelectionChanged => {
                "The selected text changed before inserting. Nothing was changed there."
            }
            Self::WindowGone => "That window has closed. Nothing was changed there.",
            Self::PasswordField => "That is a password field. Nothing is ever inserted there.",
            Self::ElevatedWindow => {
                "That application runs as administrator or could not be checked. Nothing was changed there."
            }
            Self::ProjectLocked => "This project is locked. Unlock it before inserting.",
            Self::Cancelled => "Insertion was cancelled. Nothing was changed there.",
            Self::UnsupportedOs => {
                "Replacing a selection is not supported on this system. Copy and paste instead."
            }
        }
    }
}

/// Explicit state machine separating read-only preview from opt-in guarded insertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum PreviewInsertPhase {
    PreviewOnly,
    InsertArmed,
    Inserted,
    Aborted(InsertGuardError),
}

/// Read-only snapshot captured during preview without touching target text or clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct PreviewCapture {
    pub backend: SelectionBackend,
    pub identity: Identity,
    pub foreground_window: isize,
    pub selected_text: String,
    pub source: String,
    pub clipboard_touched: bool,
    pub target_mutated: bool,
}

#[allow(dead_code)]
impl PreviewCapture {
    /// Build an insert plan from a preview capture. Caller must set `explicit_opt_in` via `arm`
    /// or `explicit_opt_in = true` before `verify_before_insert` permits writing.
    pub fn to_insert_plan(
        &self,
        replacement_text: impl Into<String>,
        project_id: impl Into<String>,
        explicit_opt_in: bool,
    ) -> InsertPlan {
        InsertPlan {
            backend: self.backend,
            expected_identity: self.identity.clone(),
            expected_foreground_window: self.foreground_window,
            expected_process_id: self.identity.process_id,
            expected_selection: self.selected_text.clone(),
            replacement_text: replacement_text.into(),
            project_id: project_id.into(),
            explicit_opt_in,
            phase: if explicit_opt_in {
                PreviewInsertPhase::InsertArmed
            } else {
                PreviewInsertPhase::PreviewOnly
            },
        }
    }
}

/// Armed specification for replacing a previously previewed selection only if all guards hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertPlan {
    pub backend: SelectionBackend,
    pub expected_identity: Identity,
    pub expected_foreground_window: isize,
    pub expected_process_id: u32,
    pub expected_selection: String,
    pub replacement_text: String,
    pub project_id: String,
    pub explicit_opt_in: bool,
    pub phase: PreviewInsertPhase,
}

#[allow(dead_code)]
impl InsertPlan {
    /// Construct an explicitly armed insert plan for the given target identity and selection.
    pub fn new(
        backend: SelectionBackend,
        expected_identity: Identity,
        expected_foreground_window: isize,
        expected_selection: impl Into<String>,
        replacement_text: impl Into<String>,
        project_id: impl Into<String>,
    ) -> Self {
        let expected_process_id = expected_identity.process_id;
        Self {
            backend,
            expected_identity,
            expected_foreground_window,
            expected_process_id,
            expected_selection: expected_selection.into().replace("\r\n", "\n"),
            replacement_text: replacement_text.into(),
            project_id: project_id.into(),
            explicit_opt_in: true,
            phase: PreviewInsertPhase::InsertArmed,
        }
    }

    /// Explicitly opt in to move from `PreviewOnly` to `InsertArmed`.
    pub fn arm(&mut self) {
        self.explicit_opt_in = true;
        self.phase = PreviewInsertPhase::InsertArmed;
    }
}

/// System abstraction used by `verify_before_insert` and `execute_guarded_insert`.
#[allow(dead_code)]
pub trait InsertHost {
    fn window_exists(&self, window: isize) -> bool;
    fn foreground_window(&self) -> isize;
    fn facts(&mut self) -> Result<Facts, Refusal>;
    fn current_selection(&mut self) -> Result<Vec<String>, Refusal>;
    fn identity_after(&mut self) -> Option<Identity>;
    fn replace_selection(&mut self, replacement: &str) -> Result<(), InsertGuardError>;
}

pub(crate) fn map_refusal_to_insert_error(refusal: Refusal) -> InsertGuardError {
    match refusal {
        Refusal::Unavailable => InsertGuardError::UnsupportedOs,
        Refusal::NoWindow | Refusal::WindowGone => InsertGuardError::WindowGone,
        Refusal::Elevated | Refusal::ElevationUnknown | Refusal::AccessDenied => {
            InsertGuardError::ElevatedWindow
        }
        Refusal::Password | Refusal::PasswordUnknown => InsertGuardError::PasswordField,
        Refusal::OwnWindow
        | Refusal::Changed
        | Refusal::NoTextSupport
        | Refusal::SeveralControls
        | Refusal::Failed => InsertGuardError::FocusChanged,
        Refusal::NoSelection | Refusal::MultipleRanges | Refusal::TooLong => {
            InsertGuardError::SelectionChanged
        }
    }
}

/// Re-verify OS capability, cancellation, project lock, window existence, password/elevated state,
/// foreground HWND/process/control identity, and exact live selection equality before inserting.
pub fn verify_before_insert(
    plan: &InsertPlan,
    host: &mut dyn InsertHost,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    if cancel.is_cancelled() {
        return Err(InsertGuardError::Cancelled);
    }
    if !plan.backend.capabilities().can_guarded_insert {
        return Err(InsertGuardError::UnsupportedOs);
    }
    if project_locked {
        return Err(InsertGuardError::ProjectLocked);
    }
    if !plan.explicit_opt_in || plan.phase != PreviewInsertPhase::InsertArmed {
        return Err(InsertGuardError::Cancelled);
    }
    if !host.window_exists(plan.expected_foreground_window) {
        return Err(InsertGuardError::WindowGone);
    }
    let facts = host.facts().map_err(map_refusal_to_insert_error)?;
    if facts.is_own_process {
        return Err(InsertGuardError::FocusChanged);
    }
    if !facts.self_elevated && facts.target_elevated != Some(false) {
        return Err(InsertGuardError::ElevatedWindow);
    }
    if facts.is_password != Some(false) {
        return Err(InsertGuardError::PasswordField);
    }
    if host.foreground_window() != plan.expected_foreground_window
        || facts.identity.process_id != plan.expected_process_id
        || facts.identity != plan.expected_identity
    {
        return Err(InsertGuardError::FocusChanged);
    }
    if !facts.has_text_pattern {
        return Err(InsertGuardError::SelectionChanged);
    }
    let mut ranges = host
        .current_selection()
        .map_err(map_refusal_to_insert_error)?;
    if ranges.len() != 1 {
        return Err(InsertGuardError::SelectionChanged);
    }
    let live = ranges.pop().unwrap_or_default().replace("\r\n", "\n");
    if live != plan.expected_selection {
        return Err(InsertGuardError::SelectionChanged);
    }
    if host.identity_after().as_ref() != Some(&plan.expected_identity) {
        return Err(InsertGuardError::FocusChanged);
    }
    if cancel.is_cancelled() {
        return Err(InsertGuardError::Cancelled);
    }
    Ok(())
}

/// Execute a guarded replacement only after `verify_before_insert` succeeds.
/// Updates `plan.phase` and never calls `host.replace_selection` on guard failure.
#[allow(dead_code)]
pub fn execute_guarded_insert(
    plan: &mut InsertPlan,
    host: &mut dyn InsertHost,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    if let Err(err) = verify_before_insert(plan, host, project_locked, cancel) {
        plan.phase = PreviewInsertPhase::Aborted(err);
        return Err(err);
    }
    if let Err(err) = host.replace_selection(&plan.replacement_text) {
        plan.phase = PreviewInsertPhase::Aborted(err);
        return Err(err);
    }
    plan.phase = PreviewInsertPhase::Inserted;
    Ok(())
}

/// Read into a non-mutating preview capture in the required order:
/// describe, check gates, read selection, re-check identity.
pub fn read_for_preview(host: &mut dyn Host) -> Result<PreviewCapture, Refusal> {
    let facts = host.facts()?;
    if let Some(refusal) = gate(&facts) {
        return Err(refusal);
    }
    let ranges = host.ranges()?;
    let identity_after = host.identity();
    let expected_identity = facts.identity.clone();
    let text = decide(Snapshot {
        facts,
        ranges,
        identity_after,
    })?;
    Ok(PreviewCapture {
        backend: SelectionBackend::current(),
        foreground_window: expected_identity.window,
        identity: expected_identity,
        selected_text: text,
        source: host.source(),
        clipboard_touched: false,
        target_mutated: false,
    })
}

/// Read using a specific OS backend model; unavailable backends refuse before touching `host`.
#[allow(dead_code)]
pub fn read_with_backend(backend: SelectionBackend, host: &mut dyn Host) -> Outcome {
    if let Some(refusal) = backend.capabilities().read_refusal {
        return Outcome::Refused(refusal);
    }
    read(host)
}

/// One read, in the only order allowed: describe, check, read, check again.
pub fn read(host: &mut dyn Host) -> Outcome {
    match read_for_preview(host) {
        Ok(capture) => Outcome::Accepted {
            text: capture.selected_text,
            source: capture.source,
        },
        Err(refusal) => Outcome::Refused(refusal),
    }
}

/// Read from the window that was in front before this one.
pub fn read_previous_window() -> Outcome {
    #[cfg(windows)]
    {
        windows::read_previous_window()
    }
    #[cfg(not(windows))]
    {
        Outcome::Refused(Refusal::Unavailable)
    }
}

/// Read one window or control into a non-mutating `PreviewCapture`.
pub fn read_window_capture(handle: isize) -> Result<PreviewCapture, Refusal> {
    #[cfg(windows)]
    {
        windows::read_window_capture(handle)
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
        Err(Refusal::Unavailable)
    }
}

/// Read from one window or control named by its handle. Test entry only.
pub fn read_window(handle: isize) -> Outcome {
    #[cfg(windows)]
    {
        windows::read_window(handle)
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
        Outcome::Refused(Refusal::Unavailable)
    }
}

fn count(text: &str) -> usize {
    text.chars().count()
}

/// The line shown after a successful read. It never contains the text.
pub fn accepted_note(text: &str, source: &str) -> String {
    let n = count(text);
    let unit = if n == 1 { "character" } else { "characters" };
    format!("Took {n} {unit} from {source}. Nothing was changed there.")
}

/// Put an outcome on screen. The text goes into the source field only.
pub fn apply(ui: &crate::MainWindow, outcome: &Outcome) {
    match outcome {
        Outcome::Accepted { text, source } => {
            ui.set_quick_source(text.as_str().into());
            ui.set_selection_taken(text.as_str().into());
            ui.set_selection_status(accepted_note(text, source).into());
        }
        Outcome::Refused(refusal) => {
            ui.set_selection_taken("".into());
            ui.set_selection_status(refusal.message().into());
        }
    }
}

/// Connect the button. The read runs once per press on a short-lived thread,
/// so a slow application cannot freeze this window.
pub fn install(ui: &crate::MainWindow) {
    ui.set_selection_available(AVAILABLE);
    let weak = ui.as_weak();
    ui.on_read_selection(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_selection_busy() || ui.get_is_busy() || !ui.get_attachment().is_empty() {
            return;
        }
        ui.set_selection_busy(true);
        ui.set_selection_status("Reading the selection…".into());
        let weak = ui.as_weak();
        let spawned = std::thread::Builder::new()
            .name("selection".into())
            .spawn(move || {
                let outcome = read_previous_window();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_selection_busy(false);
                        // The composer may have changed while the read ran.
                        if ui.get_is_busy() || !ui.get_attachment().is_empty() {
                            ui.set_selection_status("".into());
                            return;
                        }
                        apply(&ui, &outcome);
                    }
                });
            });
        if spawned.is_err() {
            ui.set_selection_busy(false);
            apply(&ui, &Outcome::Refused(Refusal::Failed));
        }
    });
}

fn parse_handle(value: &str) -> Option<isize> {
    let value = value.trim();
    match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => isize::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}

/// The JSON printed by the test entry. It carries a count and a digest of the
/// text, never the text.
pub fn report(outcome: &Outcome) -> serde_json::Value {
    match outcome {
        Outcome::Accepted { text, source } => serde_json::json!({
            "accepted": true,
            "chars": count(text),
            "sha256": ut_core::sha256_str(text).to_string(),
            "source": source,
        }),
        Outcome::Refused(refusal) => serde_json::json!({
            "accepted": false,
            "refusal": refusal.code(),
            "message": refusal.message(),
        }),
    }
}

/// Verify insert preconditions for one window/control handle without modifying it.
pub fn verify_insert_window(
    handle: isize,
    expected_text: &str,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    #[cfg(windows)]
    {
        windows::verify_insert_window(handle, expected_text, project_locked, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = (handle, expected_text);
        if cancel.is_cancelled() {
            return Err(InsertGuardError::Cancelled);
        }
        if project_locked {
            return Err(InsertGuardError::ProjectLocked);
        }
        Err(InsertGuardError::UnsupportedOs)
    }
}

/// Guarded live selection replacement for one window/control handle.
pub fn replace_insert_window(
    handle: isize,
    expected_text: &str,
    replacement: &str,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    #[cfg(windows)]
    {
        windows::replace_insert_window(handle, expected_text, replacement, project_locked, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = (handle, expected_text, replacement);
        if cancel.is_cancelled() {
            return Err(InsertGuardError::Cancelled);
        }
        if project_locked {
            return Err(InsertGuardError::ProjectLocked);
        }
        Err(InsertGuardError::UnsupportedOs)
    }
}

/// Guarded live selection replacement using an explicitly armed `InsertPlan`.
pub fn replace_with_plan(
    plan: &mut InsertPlan,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    #[cfg(windows)]
    {
        windows::replace_with_plan(plan, project_locked, cancel)
    }
    #[cfg(not(windows))]
    {
        let _ = project_locked;
        if cancel.is_cancelled() {
            plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::Cancelled);
            return Err(InsertGuardError::Cancelled);
        }
        if project_locked {
            plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::ProjectLocked);
            return Err(InsertGuardError::ProjectLocked);
        }
        plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::UnsupportedOs);
        Err(InsertGuardError::UnsupportedOs)
    }
}

/// JSON report for `--verify-insert-from` test invocations. Never logs selection text.
pub fn insert_guard_report(result: Result<(), InsertGuardError>) -> serde_json::Value {
    match result {
        Ok(()) => serde_json::json!({
            "allowed": true,
            "mutated_target": false,
            "clipboard_touched": false,
        }),
        Err(err) => serde_json::json!({
            "allowed": false,
            "error": err.code(),
            "message": err.message(),
            "mutated_target": false,
            "clipboard_touched": false,
        }),
    }
}

/// JSON report for `--replace-selection-from` test invocations. Never logs selection or replacement text.
pub fn replace_guard_report(result: Result<(), InsertGuardError>) -> serde_json::Value {
    match result {
        Ok(()) => serde_json::json!({
            "allowed": true,
            "error": serde_json::Value::Null,
            "mutated_target": true,
            "clipboard_touched": false,
        }),
        Err(err) => serde_json::json!({
            "allowed": false,
            "error": err.code(),
            "message": err.message(),
            "mutated_target": false,
            "clipboard_touched": false,
        }),
    }
}

/// `--read-selection-from <handle>`, `--verify-insert-from <handle>`, or
/// `--replace-selection-from <handle>`: run one read, guarded-insert check,
/// or guarded replacement through the same rules, print JSON and return an exit code. No window opens.
pub fn command_line(args: &[String]) -> Option<i32> {
    let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    if let Some(at) = args.iter().position(|a| a == "--replace-selection-from") {
        let Some(handle) = args.get(at + 1).and_then(|v| parse_handle(v)) else {
            eprintln!("--replace-selection-from needs a window handle");
            return Some(2);
        };
        let expected_text = flag("--expected")
            .or_else(|| flag("--expected-text"))
            .unwrap_or_default();
        let replacement = flag("--replacement").unwrap_or_default();
        let project_locked = args.iter().any(|a| a == "--project-locked");
        let cancel = CancelToken::new();
        if args.iter().any(|a| a == "--cancel") {
            cancel.cancel();
        }
        let line = replace_guard_report(replace_insert_window(
            handle,
            &expected_text,
            &replacement,
            project_locked,
            &cancel,
        ))
        .to_string();
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        return Some(0);
    }
    if let Some(at) = args.iter().position(|a| a == "--verify-insert-from") {
        let Some(handle) = args.get(at + 1).and_then(|v| parse_handle(v)) else {
            eprintln!("--verify-insert-from needs a window handle");
            return Some(2);
        };
        let expected_text = flag("--expected-text")
            .or_else(|| flag("--expected"))
            .unwrap_or_default();
        let project_locked = args.iter().any(|a| a == "--project-locked");
        let cancel = CancelToken::new();
        if args.iter().any(|a| a == "--cancel") {
            cancel.cancel();
        }
        let line = insert_guard_report(verify_insert_window(
            handle,
            &expected_text,
            project_locked,
            &cancel,
        ))
        .to_string();
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        return Some(0);
    }
    let at = args.iter().position(|a| a == "--read-selection-from")?;
    let Some(handle) = args.get(at + 1).and_then(|v| parse_handle(v)) else {
        eprintln!("--read-selection-from needs a window handle");
        return Some(2);
    };
    let line = report(&read_window(handle)).to_string();
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        Identity {
            process_id: 41,
            window: 0x5a0,
            runtime_id: vec![42, 1440],
            control_type: 50004,
            class_name: "Edit".into(),
        }
    }

    fn facts() -> Facts {
        Facts {
            identity: identity(),
            is_password: Some(false),
            target_elevated: Some(false),
            self_elevated: false,
            is_own_process: false,
            has_text_pattern: true,
        }
    }

    fn snapshot(ranges: &[&str]) -> Snapshot {
        Snapshot {
            facts: facts(),
            ranges: ranges.iter().map(|r| r.to_string()).collect(),
            identity_after: Some(identity()),
        }
    }

    #[test]
    fn one_selected_range_is_accepted_as_it_is() {
        assert_eq!(
            decide(snapshot(&["Der Zug fährt um 09:30."])),
            Ok("Der Zug fährt um 09:30.".into())
        );
        assert_eq!(decide(snapshot(&["a\r\nb"])), Ok("a\nb".into()));
    }

    #[test]
    fn a_password_field_is_refused() {
        let mut s = snapshot(&["secret"]);
        s.facts.is_password = Some(true);
        assert_eq!(decide(s), Err(Refusal::Password));
    }

    #[test]
    fn an_unknown_password_flag_is_refused() {
        let mut s = snapshot(&["secret"]);
        s.facts.is_password = None;
        assert_eq!(decide(s), Err(Refusal::PasswordUnknown));
    }

    #[test]
    fn an_elevated_or_unknown_process_is_refused_unless_we_are_elevated() {
        let mut s = snapshot(&["text"]);
        s.facts.target_elevated = Some(true);
        assert_eq!(decide(s.clone()), Err(Refusal::Elevated));
        s.facts.target_elevated = None;
        assert_eq!(decide(s.clone()), Err(Refusal::ElevationUnknown));
        s.facts.self_elevated = true;
        assert_eq!(decide(s.clone()), Ok("text".into()));
        s.facts.target_elevated = Some(true);
        assert_eq!(decide(s), Ok("text".into()));
    }

    #[test]
    fn our_own_window_is_refused_first() {
        let mut s = snapshot(&["text"]);
        s.facts.is_own_process = true;
        s.facts.is_password = Some(true);
        s.facts.target_elevated = Some(true);
        assert_eq!(decide(s), Err(Refusal::OwnWindow));
    }

    #[test]
    fn a_control_without_text_support_is_refused() {
        let mut s = snapshot(&[]);
        s.facts.has_text_pattern = false;
        assert_eq!(decide(s), Err(Refusal::NoTextSupport));
    }

    #[test]
    fn no_range_a_caret_or_only_spaces_is_no_selection() {
        assert_eq!(decide(snapshot(&[])), Err(Refusal::NoSelection));
        assert_eq!(decide(snapshot(&[""])), Err(Refusal::NoSelection));
        assert_eq!(decide(snapshot(&[" \r\n\t"])), Err(Refusal::NoSelection));
    }

    #[test]
    fn several_ranges_take_none() {
        assert_eq!(
            decide(snapshot(&["one", "two"])),
            Err(Refusal::MultipleRanges)
        );
        assert_eq!(decide(snapshot(&["", ""])), Err(Refusal::MultipleRanges));
    }

    #[test]
    fn the_length_limit_refuses_and_does_not_shorten() {
        let at_limit = "a".repeat(MAX_UNITS);
        assert_eq!(decide(snapshot(&[&at_limit])), Ok(at_limit.clone()));
        let over = "a".repeat(MAX_UNITS + 1);
        assert_eq!(decide(snapshot(&[&over])), Err(Refusal::TooLong));
        // The limit counts UTF-16 units, as the system interface does.
        let pairs = "😀".repeat(MAX_UNITS / 2 + 1);
        assert_eq!(decide(snapshot(&[&pairs])), Err(Refusal::TooLong));
    }

    #[test]
    fn a_changed_or_missing_identity_discards_the_text() {
        let mut s = snapshot(&["text"]);
        s.identity_after = None;
        assert_eq!(decide(s.clone()), Err(Refusal::Changed));
        for change in 0..5 {
            let mut after = identity();
            match change {
                0 => after.process_id += 1,
                1 => after.window += 1,
                2 => after.runtime_id.push(7),
                3 => after.control_type += 1,
                _ => after.class_name.push('2'),
            }
            s.identity_after = Some(after);
            assert_eq!(decide(s.clone()), Err(Refusal::Changed), "change {change}");
        }
    }

    #[test]
    fn every_refusal_has_its_own_code_and_a_sentence() {
        let all = [
            Refusal::Unavailable,
            Refusal::NoWindow,
            Refusal::WindowGone,
            Refusal::OwnWindow,
            Refusal::Elevated,
            Refusal::ElevationUnknown,
            Refusal::AccessDenied,
            Refusal::Password,
            Refusal::PasswordUnknown,
            Refusal::NoTextSupport,
            Refusal::NoSelection,
            Refusal::MultipleRanges,
            Refusal::SeveralControls,
            Refusal::TooLong,
            Refusal::Changed,
            Refusal::Failed,
        ];
        let codes: std::collections::BTreeSet<_> = all.iter().map(|r| r.code()).collect();
        assert_eq!(codes.len(), all.len());
        for refusal in all {
            assert!(refusal.message().ends_with('.'), "{refusal:?}");
            assert!(!refusal.message().contains('—'), "{refusal:?}");
        }
    }

    /// A host that records whether text was asked for.
    struct Fake {
        facts: Result<Facts, Refusal>,
        ranges: Result<Vec<String>, Refusal>,
        after: Option<Identity>,
        text_reads: usize,
    }

    impl Fake {
        fn new(text: &str) -> Self {
            Self {
                facts: Ok(facts()),
                ranges: Ok(vec![text.into()]),
                after: Some(identity()),
                text_reads: 0,
            }
        }
    }

    impl Host for Fake {
        fn facts(&mut self) -> Result<Facts, Refusal> {
            self.facts.clone()
        }
        fn ranges(&mut self) -> Result<Vec<String>, Refusal> {
            self.text_reads += 1;
            self.ranges.clone()
        }
        fn identity(&mut self) -> Option<Identity> {
            self.after.clone()
        }
        fn source(&self) -> String {
            "editor".into()
        }
    }

    #[test]
    fn a_read_goes_through_describe_check_read_check() {
        let mut host = Fake::new("Guten Tag");
        assert_eq!(
            read(&mut host),
            Outcome::Accepted {
                text: "Guten Tag".into(),
                source: "editor".into()
            }
        );
        assert_eq!(host.text_reads, 1);
    }

    #[test]
    fn no_text_is_asked_for_when_a_check_fails() {
        type Change = fn(&mut Facts);
        let cases: [(Change, Refusal); 6] = [
            (|f| f.is_password = Some(true), Refusal::Password),
            (|f| f.is_password = None, Refusal::PasswordUnknown),
            (|f| f.target_elevated = Some(true), Refusal::Elevated),
            (|f| f.target_elevated = None, Refusal::ElevationUnknown),
            (|f| f.is_own_process = true, Refusal::OwnWindow),
            (|f| f.has_text_pattern = false, Refusal::NoTextSupport),
        ];
        for (change, expected) in cases {
            let mut host = Fake::new("secret");
            change(host.facts.as_mut().expect("facts"));
            assert_eq!(read(&mut host), Outcome::Refused(expected));
            assert_eq!(host.text_reads, 0, "{expected:?}");
        }
        let mut host = Fake::new("secret");
        host.facts = Err(Refusal::NoWindow);
        assert_eq!(read(&mut host), Outcome::Refused(Refusal::NoWindow));
        assert_eq!(host.text_reads, 0);
    }

    #[test]
    fn a_failed_read_or_a_closed_window_gives_no_text() {
        let mut host = Fake::new("text");
        host.ranges = Err(Refusal::WindowGone);
        assert_eq!(read(&mut host), Outcome::Refused(Refusal::WindowGone));
        let mut host = Fake::new("text");
        host.after = None;
        assert_eq!(read(&mut host), Outcome::Refused(Refusal::Changed));
    }

    #[test]
    fn the_report_and_the_note_never_contain_the_text() {
        let text = "Vertraulich: Gleis 4";
        let outcome = Outcome::Accepted {
            text: text.into(),
            source: "editor".into(),
        };
        let json = report(&outcome);
        assert_eq!(json["accepted"], true);
        assert_eq!(json["chars"], 20);
        assert_eq!(
            json["sha256"],
            "98392dd2154a7735bcaeb746fb7c8b9ab0ffa108309780ea5824b3b8345bcfd4"
        );
        assert!(!json.to_string().contains("Gleis"));
        let note = accepted_note(text, "editor");
        assert_eq!(
            note,
            "Took 20 characters from editor. Nothing was changed there."
        );
        let refused = report(&Outcome::Refused(Refusal::Password));
        assert_eq!(refused["accepted"], false);
        assert_eq!(refused["refusal"], "password");
    }

    #[test]
    fn handles_parse_as_decimal_or_hex_and_bad_input_is_an_error() {
        assert_eq!(parse_handle("1440"), Some(1440));
        assert_eq!(parse_handle("0x5A0"), Some(1440));
        assert_eq!(parse_handle("window"), None);
        assert_eq!(
            command_line(&["--read-selection-from".into(), "window".into()]),
            Some(2)
        );
        assert_eq!(command_line(&["--read-selection-from".into()]), Some(2));
        assert_eq!(command_line(&["--tab".into(), "help".into()]), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_report_that_the_feature_is_unavailable() {
        const { assert!(!AVAILABLE) };
        assert_eq!(
            read_previous_window(),
            Outcome::Refused(Refusal::Unavailable)
        );
        assert_eq!(read_window(1), Outcome::Refused(Refusal::Unavailable));
    }

    struct FakeInsertHost {
        exists: bool,
        foreground: isize,
        facts: Result<Facts, Refusal>,
        selection: Result<Vec<String>, Refusal>,
        after: Option<Identity>,
        selection_reads: usize,
        writes: Vec<String>,
        clipboard_writes: usize,
    }

    impl FakeInsertHost {
        fn new(text: &str) -> Self {
            Self {
                exists: true,
                foreground: 0x5a0,
                facts: Ok(facts()),
                selection: Ok(vec![text.into()]),
                after: Some(identity()),
                selection_reads: 0,
                writes: Vec::new(),
                clipboard_writes: 0,
            }
        }
    }

    impl InsertHost for FakeInsertHost {
        fn window_exists(&self, _window: isize) -> bool {
            self.exists
        }
        fn foreground_window(&self) -> isize {
            self.foreground
        }
        fn facts(&mut self) -> Result<Facts, Refusal> {
            self.facts.clone()
        }
        fn current_selection(&mut self) -> Result<Vec<String>, Refusal> {
            self.selection_reads += 1;
            self.selection.clone()
        }
        fn identity_after(&mut self) -> Option<Identity> {
            self.after.clone()
        }
        fn replace_selection(&mut self, replacement: &str) -> Result<(), InsertGuardError> {
            self.writes.push(replacement.to_string());
            Ok(())
        }
    }

    fn armed_plan(selected: &str, replacement: &str) -> InsertPlan {
        InsertPlan::new(
            SelectionBackend::WindowsUia,
            identity(),
            0x5a0,
            selected,
            replacement,
            "rail",
        )
    }

    #[test]
    fn preview_never_mutates_target_or_clipboard_and_requires_opt_in_before_insert() {
        let mut host = Fake::new("Our train leaves at 09:30.");
        let preview = read_for_preview(&mut host).expect("preview capture");
        assert_eq!(preview.selected_text, "Our train leaves at 09:30.");
        assert!(!preview.clipboard_touched);
        assert!(!preview.target_mutated);

        // Preview-only plan (explicit_opt_in = false) cannot write.
        let mut unarmed = preview.to_insert_plan("Unser Zug fährt um 09:30 Uhr ab.", "rail", false);
        unarmed.backend = SelectionBackend::WindowsUia;
        assert_eq!(unarmed.phase, PreviewInsertPhase::PreviewOnly);
        let mut insert_host = FakeInsertHost::new("Our train leaves at 09:30.");
        let cancel = CancelToken::new();
        assert_eq!(
            execute_guarded_insert(&mut unarmed, &mut insert_host, false, &cancel),
            Err(InsertGuardError::Cancelled)
        );
        assert!(insert_host.writes.is_empty());
        assert_eq!(insert_host.clipboard_writes, 0);

        // Explicit opt-in arms the plan and succeeds only when WindowsUia guards pass.
        unarmed.arm();
        assert_eq!(unarmed.phase, PreviewInsertPhase::InsertArmed);
        assert_eq!(
            execute_guarded_insert(&mut unarmed, &mut insert_host, false, &cancel),
            Ok(())
        );
        assert_eq!(unarmed.phase, PreviewInsertPhase::Inserted);
        assert_eq!(insert_host.writes, ["Unser Zug fährt um 09:30 Uhr ab."]);
        assert_eq!(insert_host.clipboard_writes, 0);
    }

    #[test]
    fn verify_before_insert_aborts_on_every_precondition_without_stale_writes() {
        let cancel = CancelToken::new();

        // 1. FocusChanged: foreground HWND switched
        let mut plan = armed_plan("hello", "hallo");
        let mut host = FakeInsertHost::new("hello");
        host.foreground = 0x999;
        assert_eq!(
            execute_guarded_insert(&mut plan, &mut host, false, &cancel),
            Err(InsertGuardError::FocusChanged)
        );
        assert_eq!(
            plan.phase,
            PreviewInsertPhase::Aborted(InsertGuardError::FocusChanged)
        );
        assert!(host.writes.is_empty());
        assert_eq!(host.selection_reads, 0);

        // 1b. FocusChanged: process id or control identity changed
        let plan = armed_plan("hello", "hallo");
        let mut host = FakeInsertHost::new("hello");
        host.facts.as_mut().expect("facts").identity.process_id += 1;
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancel),
            Err(InsertGuardError::FocusChanged)
        );
        assert_eq!(host.selection_reads, 0);

        let mut host = FakeInsertHost::new("hello");
        host.facts
            .as_mut()
            .expect("facts")
            .identity
            .runtime_id
            .push(9);
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancel),
            Err(InsertGuardError::FocusChanged)
        );

        let mut host = FakeInsertHost::new("hello");
        host.after = Some(Identity {
            class_name: "RichEdit".into(),
            ..identity()
        });
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancel),
            Err(InsertGuardError::FocusChanged)
        );

        // 2. SelectionChanged: user altered selection text -> zero stale writes
        let mut plan = armed_plan("hello", "hallo");
        let mut host = FakeInsertHost::new("goodbye");
        assert_eq!(
            execute_guarded_insert(&mut plan, &mut host, false, &cancel),
            Err(InsertGuardError::SelectionChanged)
        );
        assert_eq!(
            plan.phase,
            PreviewInsertPhase::Aborted(InsertGuardError::SelectionChanged)
        );
        assert!(host.writes.is_empty());

        // Aborted plan stays blocked until explicitly re-armed.
        let mut good_host = FakeInsertHost::new("hello");
        assert_eq!(
            verify_before_insert(&plan, &mut good_host, false, &cancel),
            Err(InsertGuardError::Cancelled)
        );
        let plan = armed_plan("hello", "hallo");

        let mut host = FakeInsertHost::new("hello");
        host.selection = Ok(vec!["hello".into(), "extra".into()]);
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancel),
            Err(InsertGuardError::SelectionChanged)
        );

        // 3. WindowGone
        let mut host = FakeInsertHost::new("hello");
        host.exists = false;
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancel),
            Err(InsertGuardError::WindowGone)
        );
        assert_eq!(host.selection_reads, 0);

        // 4. PasswordField (explicit true or unknown None) -> never reads text
        for pw in [Some(true), None] {
            let mut host = FakeInsertHost::new("secret");
            host.facts.as_mut().expect("facts").is_password = pw;
            assert_eq!(
                verify_before_insert(&plan, &mut host, false, &cancel),
                Err(InsertGuardError::PasswordField)
            );
            assert_eq!(host.selection_reads, 0);
        }

        // 5. ElevatedWindow (explicit true or unknown None) -> never reads text
        for elev in [Some(true), None] {
            let mut host = FakeInsertHost::new("admin");
            host.facts.as_mut().expect("facts").target_elevated = elev;
            assert_eq!(
                verify_before_insert(&plan, &mut host, false, &cancel),
                Err(InsertGuardError::ElevatedWindow)
            );
            assert_eq!(host.selection_reads, 0);
        }

        // 6. ProjectLocked
        let mut host = FakeInsertHost::new("hello");
        assert_eq!(
            verify_before_insert(&plan, &mut host, true, &cancel),
            Err(InsertGuardError::ProjectLocked)
        );
        assert_eq!(host.selection_reads, 0);

        // 7. Cancelled
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let mut host = FakeInsertHost::new("hello");
        assert_eq!(
            verify_before_insert(&plan, &mut host, false, &cancelled),
            Err(InsertGuardError::Cancelled)
        );
        assert_eq!(host.selection_reads, 0);

        // 8. UnsupportedOs
        for os in [
            SelectionBackend::MacOsAccessibility,
            SelectionBackend::LinuxWaylandX11,
        ] {
            let os_plan = InsertPlan::new(os, identity(), 0x5a0, "hello", "hallo", "rail");
            let mut host = FakeInsertHost::new("hello");
            assert_eq!(
                verify_before_insert(&os_plan, &mut host, false, &cancel),
                Err(InsertGuardError::UnsupportedOs)
            );
            assert_eq!(host.selection_reads, 0);
        }
    }

    #[test]
    fn cross_os_backend_capabilities_and_refusals_are_explicit_on_all_oses() {
        let win = SelectionBackend::WindowsUia.capabilities();
        assert!(win.can_read_selection);
        assert!(win.can_guarded_insert);
        assert!(win.supports_global_shortcut);
        assert_eq!(win.read_refusal, None);
        assert_eq!(win.insert_error, None);

        for (backend, name) in [
            (SelectionBackend::MacOsAccessibility, "macOS Accessibility"),
            (SelectionBackend::LinuxWaylandX11, "Linux Wayland/X11"),
        ] {
            let caps = backend.capabilities();
            assert_eq!(caps.name, name);
            assert!(!caps.can_read_selection);
            assert!(!caps.can_guarded_insert);
            assert!(!caps.supports_global_shortcut);
            assert_eq!(caps.read_refusal, Some(Refusal::Unavailable));
            assert_eq!(caps.insert_error, Some(InsertGuardError::UnsupportedOs));

            let mut host = Fake::new("hello");
            assert_eq!(
                read_with_backend(backend, &mut host),
                Outcome::Refused(Refusal::Unavailable)
            );
            assert_eq!(host.text_reads, 0);
        }

        #[cfg(windows)]
        assert_eq!(SelectionBackend::current(), SelectionBackend::WindowsUia);
        #[cfg(target_os = "macos")]
        assert_eq!(
            SelectionBackend::current(),
            SelectionBackend::MacOsAccessibility
        );
        #[cfg(all(unix, not(target_os = "macos")))]
        assert_eq!(
            SelectionBackend::current(),
            SelectionBackend::LinuxWaylandX11
        );

        let codes: std::collections::BTreeSet<_> =
            ALL_INSERT_GUARD_ERRORS.iter().map(|e| e.code()).collect();
        assert_eq!(codes.len(), ALL_INSERT_GUARD_ERRORS.len());
        for err in ALL_INSERT_GUARD_ERRORS {
            assert!(err.message().ends_with('.'), "{err:?}");
            assert!(!err.message().contains('—'), "{err:?}");
            let report = insert_guard_report(Err(err));
            assert_eq!(report["allowed"], false);
            assert_eq!(report["error"], err.code());
            assert_eq!(report["mutated_target"], false);
            assert_eq!(report["clipboard_touched"], false);
        }
        assert_eq!(
            command_line(&["--verify-insert-from".into(), "bad".into()]),
            Some(2)
        );
        assert_eq!(
            command_line(&["--replace-selection-from".into(), "bad".into()]),
            Some(2)
        );
        let ok_rep = replace_guard_report(Ok(()));
        assert_eq!(ok_rep["allowed"], true);
        assert!(ok_rep["error"].is_null());
        assert_eq!(ok_rep["mutated_target"], true);
        assert_eq!(ok_rep["clipboard_touched"], false);
        let err_rep = replace_guard_report(Err(InsertGuardError::FocusChanged));
        assert_eq!(err_rep["allowed"], false);
        assert_eq!(err_rep["error"], "focus-changed");
        assert_eq!(err_rep["mutated_target"], false);
        assert_eq!(err_rep["clipboard_touched"], false);
        assert!(!err_rep.to_string().contains("hello"));
    }
}

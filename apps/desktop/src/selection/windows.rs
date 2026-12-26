//! The Windows side of reading a selection. It uses UI Automation, the same
//! interface a screen reader uses. It only reads. It sends no keys and no
//! messages that change the other application, and it never opens the
//! clipboard. Every failure becomes a `Refusal`.

use super::{
    Facts, Host, Identity, InsertGuardError, InsertHost, InsertPlan, MAX_UNITS, Outcome,
    PreviewCapture, PreviewInsertPhase, Refusal, SelectionBackend, map_refusal_to_insert_error,
    process_gate,
};
use std::ffi::c_void;
use ut_core::CancelToken;
use windows::Win32::Foundation::{
    CloseHandle, E_ACCESSDENIED, HANDLE, HWND, LPARAM, RPC_E_CHANGED_MODE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::{VARIANT, VT_BOOL};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextRange, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    TreeScope_Descendants, TreeScope_Subtree, UIA_HasKeyboardFocusPropertyId,
    UIA_IsPasswordPropertyId, UIA_IsTextPatternAvailablePropertyId, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GUITHREADINFO, GW_HWNDNEXT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetGUIThreadInfo, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, SendMessageW, WS_DISABLED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{Interface, PWSTR};

/// The edit-control style bit that hides typed characters.
const ES_PASSWORD: u32 = 0x20;
/// The edit-control style bit that marks a control read-only.
const ES_READONLY: u32 = 0x0800;
/// Win32 edit message to read current selection `[start, end)` bounds.
const EM_GETSEL: u32 = 0x00B0;
/// Win32 edit message to replace ONLY the active selection (never touches clipboard).
const EM_REPLACESEL: u32 = 0x00C2;
/// How many text controls in one window are examined at most.
const MAX_CANDIDATES: i32 = 200;
/// How far up from the focused control a text container is looked for.
const MAX_CLIMB: usize = 32;
/// How many windows below ours are looked at before giving up.
const MAX_WINDOWS: usize = 400;

/// COM for the current thread. Dropped last, after every interface.
struct Com {
    uninitialize: bool,
}

impl Com {
    fn start() -> Option<Self> {
        // SAFETY: Plain call with no pointers. Balanced by `drop` on success.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_ok() {
            Some(Self { uninitialize: true })
        } else if result == RPC_E_CHANGED_MODE {
            // The thread already has COM in another mode. Use it as it is.
            Some(Self {
                uninitialize: false,
            })
        } else {
            None
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.uninitialize {
            // SAFETY: Pairs with the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// A kernel handle that is closed when dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: The handle was opened by this module and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut c_void)
}

fn exists(window: HWND) -> bool {
    // SAFETY: IsWindow accepts any value, including stale handles.
    unsafe { IsWindow(Some(window)) }.as_bool()
}

fn process_of(window: HWND) -> Option<u32> {
    let mut id = 0u32;
    // SAFETY: `id` is a valid place for the process id for the whole call.
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    (thread != 0 && id != 0).then_some(id)
}

fn own_process() -> u32 {
    // SAFETY: No arguments and no failure mode.
    unsafe { GetCurrentProcessId() }
}

fn class_of(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: The slice gives the buffer and its length together.
    let n = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..n.clamp(0, 256) as usize])
}

fn style(window: HWND, extended: bool) -> u32 {
    let index = if extended { GWL_EXSTYLE } else { GWL_STYLE };
    // SAFETY: Reads one value. A stale handle gives zero.
    (unsafe { GetWindowLongW(window, index) }) as u32
}

fn open_process(id: u32) -> Option<Owned> {
    // SAFETY: Asks for the least access. The handle is owned and closed.
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }
        .ok()
        .map(Owned)
}

/// Whether a process runs elevated. `None` when Windows will not say.
fn elevated(id: u32) -> Option<bool> {
    let process = open_process(id)?;
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid place for the handle for the whole call.
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) }.ok()?;
    let token = Owned(token);
    let mut value = TOKEN_ELEVATION::default();
    let mut written = 0u32;
    // SAFETY: The buffer is a TOKEN_ELEVATION and its exact size is passed.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut value).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut written,
        )
    }
    .ok()?;
    Some(value.TokenIsElevated != 0)
}

/// The program name without folder or extension. Never the window title,
/// which can hold a document name.
fn program_name(id: u32) -> Option<String> {
    let process = open_process(id)?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: The buffer and its length in characters are passed together.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]);
    std::path::Path::new(&path)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
}

fn cloaked(window: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: The buffer is a u32 and its exact size is passed.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut value).cast(),
            size_of::<u32>() as u32,
        )
    };
    read.is_ok() && value != 0
}

/// Whether a top-level window is one the user could have been working in.
fn candidate(window: HWND, own: u32) -> bool {
    // SAFETY: Both calls accept any handle and only read its state.
    let shown = unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
    if !shown || cloaked(window) {
        return false;
    }
    if style(window, true) & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return false;
    }
    if process_of(window).is_none_or(|id| id == own) {
        return false;
    }
    // The desktop and the taskbar are not applications.
    !matches!(
        class_of(window).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// The window the user was in before coming to ours.
///
/// When the button is pressed our window is in front. Windows keeps top-level
/// windows in front-to-back order, and the window that was active before ours
/// is the next ordinary window below it. That order is read once here. No
/// hook, no timer and no record of past windows is needed.
fn previous_window() -> Option<HWND> {
    let own = own_process();
    // SAFETY: No arguments. May return null, which is checked below.
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return None;
    }
    if process_of(front) != Some(own) {
        // The button was pressed without bringing us forward, for example by
        // an assistive tool. The window in front is the one the user means.
        return candidate(front, own).then_some(front);
    }
    let mut current = front;
    for _ in 0..MAX_WINDOWS {
        // SAFETY: Reads the next window in order. Fails at the end.
        current = unsafe { GetWindow(current, GW_HWNDNEXT) }.ok()?;
        if current.is_invalid() {
            return None;
        }
        if candidate(current, own) {
            return Some(current);
        }
    }
    None
}

/// Copy an array of integers out of a SAFEARRAY and free it.
fn integers(array: *mut SAFEARRAY) -> Vec<i32> {
    if array.is_null() {
        return Vec::new();
    }
    let mut values = Vec::new();
    // SAFETY: `array` is a live one-dimensional SAFEARRAY owned by us.
    let bounds = unsafe { (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1)) };
    if let (Ok(low), Ok(high)) = bounds {
        for index in low..=high.min(low.saturating_add(64)) {
            let mut value = 0i32;
            // SAFETY: The index is in bounds and `value` matches the element.
            if unsafe { SafeArrayGetElement(array, &index, (&raw mut value).cast()) }.is_ok() {
                values.push(value);
            }
        }
    }
    // SAFETY: We own the array and do not use it after this call.
    let _ = unsafe { SafeArrayDestroy(array) };
    values
}

/// The password flag as the control states it. A missing answer stays `None`.
fn states_password(element: &IUIAutomationElement) -> Option<bool> {
    // SAFETY: COM call on a live interface. `true` asks for no default value.
    let value: VARIANT =
        unsafe { element.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) }.ok()?;
    // SAFETY: The tag is read first and the field read matches the tag.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        (inner.vt == VT_BOOL).then(|| inner.Anonymous.boolVal.as_bool())
    }
}

/// The password flag with a second check for classic edit controls.
fn is_password(element: &IUIAutomationElement) -> Option<bool> {
    // SAFETY: COM call on a live interface.
    if let Ok(window) = unsafe { element.CurrentNativeWindowHandle() }
        && !window.is_invalid()
        && class_of(window).to_ascii_lowercase().contains("edit")
        && style(window, false) & ES_PASSWORD != 0
    {
        return Some(true);
    }
    states_password(element)
}

fn text_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationTextPattern> {
    // SAFETY: COM call on a live interface. A missing pattern is an error.
    unsafe { element.GetCurrentPatternAs(UIA_TextPatternId) }.ok()
}

/// Whether a range covers any text. Compares its ends. Reads no text.
fn covers_text(range: &IUIAutomationTextRange) -> bool {
    // SAFETY: COM call on a live interface, comparing a range with itself.
    unsafe {
        range.CompareEndpoints(
            TextPatternRangeEndpoint_Start,
            range,
            TextPatternRangeEndpoint_End,
        )
    }
    .is_ok_and(|order| order != 0)
}

/// Whether a control has a selection that covers text. Reads no text.
fn has_selection(pattern: &IUIAutomationTextPattern) -> bool {
    // SAFETY: COM calls on live interfaces. The index is within the length.
    unsafe {
        let Ok(ranges) = pattern.GetSelection() else {
            return false;
        };
        match ranges.Length() {
            Ok(1) => ranges.GetElement(0).is_ok_and(|range| covers_text(&range)),
            Ok(n) => n > 1,
            Err(_) => false,
        }
    }
}

struct Uia {
    automation: IUIAutomation,
    window: HWND,
    process_id: u32,
    element: Option<IUIAutomationElement>,
    pattern: Option<IUIAutomationTextPattern>,
    // Keep this last. Fields drop in order and COM must outlive the rest.
    _com: Com,
}

impl Uia {
    fn open(window: HWND) -> Result<Self, Refusal> {
        let com = Com::start().ok_or(Refusal::Failed)?;
        // SAFETY: COM is initialized on this thread for the object's life.
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                .map_err(|_| Refusal::Failed)?;
        if let Ok(newer) = automation.cast::<IUIAutomation2>() {
            // An application that does not answer must not hold us for long.
            // SAFETY: COM calls on a live interface with plain values.
            unsafe {
                let _ = newer.SetConnectionTimeout(2_000);
                let _ = newer.SetTransactionTimeout(4_000);
            }
        }
        Ok(Self {
            automation,
            window,
            process_id: 0,
            element: None,
            pattern: None,
            _com: com,
        })
    }

    fn failure(&self, error: &windows::core::Error) -> Refusal {
        if !exists(self.window) {
            Refusal::WindowGone
        } else if error.code() == E_ACCESSDENIED {
            Refusal::AccessDenied
        } else {
            Refusal::Failed
        }
    }

    /// The first control from `start` upward that offers text, staying
    /// inside the window. `start` itself when none does.
    fn text_container(
        &self,
        start: IUIAutomationElement,
        root: &IUIAutomationElement,
    ) -> IUIAutomationElement {
        if text_pattern(&start).is_some() {
            return start;
        }
        // SAFETY: COM call on a live interface.
        let Ok(walker) = (unsafe { self.automation.RawViewWalker() }) else {
            return start;
        };
        let mut current = start.clone();
        for _ in 0..MAX_CLIMB {
            // SAFETY: COM calls on live interfaces.
            let at_root = unsafe { self.automation.CompareElements(&current, root) }
                .map_or(true, |same| same.as_bool());
            if at_root {
                break;
            }
            // SAFETY: COM call on live interfaces.
            let Ok(parent) = (unsafe { walker.GetParentElement(&current) }) else {
                break;
            };
            // A password field is never climbed past.
            if is_password(&parent) != Some(false) {
                break;
            }
            if text_pattern(&parent).is_some() {
                return parent;
            }
            current = parent;
        }
        start
    }

    /// Choose the one control to read. Looks at flags and at where each
    /// selection starts and ends. Reads no text.
    fn locate(&self, root: &IUIAutomationElement) -> Result<IUIAutomationElement, Refusal> {
        // SAFETY: COM calls on live interfaces. The VARIANT outlives the call.
        let focused = unsafe {
            self.automation
                .CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &VARIANT::from(true))
                .and_then(|condition| root.FindFirst(TreeScope_Subtree, &condition))
        };
        if let Ok(focused) = focused {
            if is_password(&focused) != Some(false) {
                return Ok(focused);
            }
            let container = self.text_container(focused, root);
            if text_pattern(&container).is_some() {
                return Ok(container);
            }
            // Focus is on something without text, such as a button. Go on.
        }
        if text_pattern(root).is_some() {
            return Ok(root.clone());
        }
        // The window gave up focus when ours came forward, so no control
        // reports it. Look for the one control that holds a selection.
        // SAFETY: COM calls on live interfaces. The VARIANT outlives the call.
        let found = unsafe {
            self.automation
                .CreatePropertyCondition(UIA_IsTextPatternAvailablePropertyId, &VARIANT::from(true))
                .and_then(|condition| root.FindAll(TreeScope_Descendants, &condition))
        }
        .map_err(|error| self.failure(&error))?;
        // SAFETY: COM call on a live interface.
        let total = unsafe { found.Length() }.unwrap_or(0);
        let mut holders = Vec::new();
        let mut first_readable = None;
        let mut first_secret = None;
        for index in 0..total.min(MAX_CANDIDATES) {
            // SAFETY: COM call on a live interface. The index is in range.
            let Ok(element) = (unsafe { found.GetElement(index) }) else {
                continue;
            };
            if is_password(&element) != Some(false) {
                // Not even the selection of such a field is asked for.
                first_secret.get_or_insert(element);
                continue;
            }
            if text_pattern(&element).is_some_and(|pattern| has_selection(&pattern)) {
                holders.push(element);
            } else {
                first_readable.get_or_insert(element);
            }
        }
        if holders.len() > 1 {
            return Err(Refusal::SeveralControls);
        }
        Ok(holders
            .pop()
            .or(first_readable)
            .or(first_secret)
            .unwrap_or_else(|| root.clone()))
    }

    fn describe(&self, element: &IUIAutomationElement) -> Option<Identity> {
        if !exists(self.window) {
            return None;
        }
        let process_id = process_of(self.window)?;
        // SAFETY: COM calls on a live interface. Errors mean it is gone.
        unsafe {
            Some(Identity {
                process_id,
                window: self.window.0 as isize,
                runtime_id: integers(element.GetRuntimeId().ok()?),
                control_type: element.CurrentControlType().ok()?.0,
                class_name: element.CurrentClassName().ok()?.to_string(),
            })
        }
    }
}

impl Host for Uia {
    fn facts(&mut self) -> Result<Facts, Refusal> {
        if !exists(self.window) {
            return Err(Refusal::WindowGone);
        }
        self.process_id = process_of(self.window).ok_or(Refusal::WindowGone)?;
        let own = own_process();
        let is_own_process = self.process_id == own;
        let self_elevated = elevated(own).unwrap_or(false);
        let target_elevated = elevated(self.process_id);
        // Do not even open the window's tree when the process is off limits.
        if let Some(refusal) = process_gate(is_own_process, target_elevated, self_elevated) {
            return Err(refusal);
        }
        // SAFETY: COM call on a live interface with a checked window handle.
        let root = unsafe { self.automation.ElementFromHandle(self.window) }
            .map_err(|error| self.failure(&error))?;
        let element = self.locate(&root)?;
        let identity = self.describe(&element).ok_or(Refusal::WindowGone)?;
        let is_password = is_password(&element);
        // A password field is not asked for its text interface at all.
        self.pattern = (is_password == Some(false))
            .then(|| text_pattern(&element))
            .flatten();
        let has_text_pattern = self.pattern.is_some();
        self.element = Some(element);
        Ok(Facts {
            identity,
            is_password,
            target_elevated,
            self_elevated,
            is_own_process,
            has_text_pattern,
        })
    }

    fn ranges(&mut self) -> Result<Vec<String>, Refusal> {
        let pattern = self.pattern.as_ref().ok_or(Refusal::NoTextSupport)?;
        // SAFETY: COM calls on live interfaces. The index is within the
        // length and the text length is capped by the argument.
        let read = unsafe {
            pattern.GetSelection().and_then(|ranges| {
                let count = ranges.Length()?;
                if count != 1 {
                    // With several ranges none is read.
                    return Ok(vec![String::new(); count.max(0) as usize]);
                }
                let range = ranges.GetElement(0)?;
                if !covers_text(&range) {
                    return Ok(vec![String::new()]);
                }
                // One more than the limit shows that the selection is longer.
                let text = range.GetText(MAX_UNITS as i32 + 1)?;
                Ok(vec![text.to_string()])
            })
        };
        read.map_err(|error| self.failure(&error))
    }

    fn identity(&mut self) -> Option<Identity> {
        self.describe(self.element.as_ref()?)
    }

    fn source(&self) -> String {
        program_name(self.process_id).unwrap_or_else(|| "another application".into())
    }
}

pub fn read_window(handle: isize) -> Outcome {
    match Uia::open(hwnd(handle)) {
        Ok(mut host) => super::read(&mut host),
        Err(refusal) => Outcome::Refused(refusal),
    }
}

pub fn read_window_capture(handle: isize) -> Result<PreviewCapture, Refusal> {
    let mut host = Uia::open(hwnd(handle))?;
    let mut capture = super::read_for_preview(&mut host)?;
    capture.foreground_window = top_level_window(hwnd(capture.identity.window)).0 as isize;
    Ok(capture)
}

pub fn read_previous_window() -> Outcome {
    match previous_window() {
        Some(window) => read_window(window.0 as isize),
        None => Outcome::Refused(Refusal::NoWindow),
    }
}

fn top_level_window(window: HWND) -> HWND {
    // SAFETY: Accepts any HWND; returns null if invalid, in which case `window` is preserved.
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    if root.is_invalid() { window } else { root }
}

struct WindowsVerifyHost {
    uia: Uia,
}

impl InsertHost for WindowsVerifyHost {
    fn window_exists(&self, window: isize) -> bool {
        exists(hwnd(window))
    }

    fn foreground_window(&self) -> isize {
        // SAFETY: No arguments; returns null when no foreground window exists.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    fn facts(&mut self) -> Result<Facts, Refusal> {
        self.uia.facts()
    }

    fn current_selection(&mut self) -> Result<Vec<String>, Refusal> {
        self.uia.ranges()
    }

    fn identity_after(&mut self) -> Option<Identity> {
        self.uia.identity()
    }

    fn replace_selection(&mut self, _replacement: &str) -> Result<(), InsertGuardError> {
        // Pre-insert verification probes never write to target controls.
        Err(InsertGuardError::UnsupportedOs)
    }
}

pub fn verify_insert_window(
    handle: isize,
    expected_text: &str,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    if cancel.is_cancelled() {
        return Err(InsertGuardError::Cancelled);
    }
    if project_locked {
        return Err(InsertGuardError::ProjectLocked);
    }
    let target = hwnd(handle);
    if !exists(target) {
        return Err(InsertGuardError::WindowGone);
    }
    let mut uia = Uia::open(target).map_err(map_refusal_to_insert_error)?;
    let initial_facts = uia.facts().map_err(map_refusal_to_insert_error)?;
    let expected_foreground = top_level_window(target).0 as isize;
    let plan = InsertPlan::new(
        SelectionBackend::current(),
        initial_facts.identity,
        expected_foreground,
        expected_text,
        "",
        "default",
    );
    let mut host = WindowsVerifyHost { uia };
    super::verify_before_insert(&plan, &mut host, project_locked, cancel)
}

fn is_edit_hwnd(window: HWND) -> bool {
    let cls = class_of(window).to_ascii_lowercase();
    cls == "edit"
        || cls.starts_with("richedit")
        || cls.contains(".edit.")
        || cls.contains(".richedit")
}

/// Separate write-capable host used ONLY after explicit user opt-in (`InsertArmed`)
/// and full `verify_before_insert` guard verification. Never touches the clipboard.
struct WindowsReplaceHost {
    uia: Uia,
    root_window: HWND,
    cancel: CancelToken,
}

impl InsertHost for WindowsReplaceHost {
    fn window_exists(&self, window: isize) -> bool {
        exists(hwnd(window))
    }

    fn foreground_window(&self) -> isize {
        // SAFETY: No arguments; returns null when no foreground window exists.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    fn facts(&mut self) -> Result<Facts, Refusal> {
        self.uia.facts()
    }

    fn current_selection(&mut self) -> Result<Vec<String>, Refusal> {
        self.uia.ranges()
    }

    fn identity_after(&mut self) -> Option<Identity> {
        self.uia.identity()
    }

    fn replace_selection(&mut self, replacement: &str) -> Result<(), InsertGuardError> {
        if replacement.contains('\0') {
            return Err(InsertGuardError::UnsupportedOs);
        }
        if self.cancel.is_cancelled() {
            return Err(InsertGuardError::Cancelled);
        }
        if !exists(self.root_window) {
            return Err(InsertGuardError::WindowGone);
        }
        // SAFETY: Reads active foreground HWND without mutating window state.
        if unsafe { GetForegroundWindow() } != self.root_window {
            return Err(InsertGuardError::FocusChanged);
        }

        // SAFETY: `GetWindowThreadProcessId` accepts a valid HWND and optional out pointer.
        let tid = unsafe { GetWindowThreadProcessId(self.root_window, None) };
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `cbSize` is initialized to `size_of::<GUITHREADINFO>()` and `gui` is valid.
        let gui_focus = (tid != 0 && unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok())
            .then_some(gui.hwndFocus)
            .filter(|&h| !h.is_invalid() && exists(h) && top_level_window(h) == self.root_window);

        // SAFETY: COM call on live UIA element when present.
        let uia_native = self
            .uia
            .element
            .as_ref()
            .and_then(|el| unsafe { el.CurrentNativeWindowHandle() }.ok())
            .filter(|&h| !h.is_invalid() && exists(h) && top_level_window(h) == self.root_window);

        if let (Some(gh), Some(uh)) = (gui_focus, uia_native)
            && gh != uh
        {
            return Err(InsertGuardError::FocusChanged);
        }

        let edit_hwnd = gui_focus
            .filter(|&h| is_edit_hwnd(h))
            .or_else(|| uia_native.filter(|&h| is_edit_hwnd(h)))
            .ok_or(InsertGuardError::UnsupportedOs)?;

        if !exists(edit_hwnd) {
            return Err(InsertGuardError::WindowGone);
        }
        if process_of(edit_hwnd) != Some(self.uia.process_id) {
            return Err(InsertGuardError::FocusChanged);
        }
        // SAFETY: `IsWindowEnabled` reads window state only.
        if unsafe { !IsWindowEnabled(edit_hwnd).as_bool() }
            || (style(edit_hwnd, false) & WS_DISABLED.0) != 0
            || (style(edit_hwnd, false) & ES_READONLY) != 0
        {
            return Err(InsertGuardError::UnsupportedOs);
        }
        if (style(edit_hwnd, false) & ES_PASSWORD) != 0 {
            return Err(InsertGuardError::PasswordField);
        }

        let mut start: u32 = 0;
        let mut end: u32 = 0;
        // SAFETY: `start` and `end` are valid `u32` out pointers for `EM_GETSEL`.
        unsafe {
            SendMessageW(
                edit_hwnd,
                EM_GETSEL,
                Some(WPARAM((&raw mut start) as usize)),
                Some(LPARAM((&raw mut end) as isize)),
            );
        }
        if start >= end {
            return Err(InsertGuardError::SelectionChanged);
        }
        if self.cancel.is_cancelled() {
            return Err(InsertGuardError::Cancelled);
        }
        // SAFETY: Re-verify foreground right before dispatching `EM_REPLACESEL`.
        if unsafe { GetForegroundWindow() } != self.root_window {
            return Err(InsertGuardError::FocusChanged);
        }

        let wide_nul: Vec<u16> = replacement
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide_nul` is NUL-terminated UTF-16 valid for synchronous `SendMessageW`.
        // `WPARAM(1)` keeps the edit undoable; clipboard is never touched.
        unsafe {
            SendMessageW(
                edit_hwnd,
                EM_REPLACESEL,
                Some(WPARAM(1)),
                Some(LPARAM(wide_nul.as_ptr() as isize)),
            );
        }
        Ok(())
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
    if cancel.is_cancelled() {
        return Err(InsertGuardError::Cancelled);
    }
    if project_locked {
        return Err(InsertGuardError::ProjectLocked);
    }
    let target = hwnd(handle);
    if !exists(target) {
        return Err(InsertGuardError::WindowGone);
    }
    let mut uia = Uia::open(target).map_err(map_refusal_to_insert_error)?;
    let initial_facts = uia.facts().map_err(map_refusal_to_insert_error)?;
    let expected_foreground = top_level_window(target).0 as isize;
    let mut plan = InsertPlan::new(
        SelectionBackend::current(),
        initial_facts.identity,
        expected_foreground,
        expected_text,
        replacement,
        "default",
    );
    let mut host = WindowsReplaceHost {
        uia,
        root_window: hwnd(expected_foreground),
        cancel: cancel.clone(),
    };
    super::execute_guarded_insert(&mut plan, &mut host, project_locked, cancel)
}

/// Guarded live selection replacement using an explicitly armed `InsertPlan`.
pub fn replace_with_plan(
    plan: &mut InsertPlan,
    project_locked: bool,
    cancel: &CancelToken,
) -> Result<(), InsertGuardError> {
    if cancel.is_cancelled() {
        plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::Cancelled);
        return Err(InsertGuardError::Cancelled);
    }
    if !plan.backend.capabilities().can_guarded_insert {
        plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::UnsupportedOs);
        return Err(InsertGuardError::UnsupportedOs);
    }
    if project_locked {
        plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::ProjectLocked);
        return Err(InsertGuardError::ProjectLocked);
    }
    let target = hwnd(plan.expected_identity.window);
    if !exists(target) {
        plan.phase = PreviewInsertPhase::Aborted(InsertGuardError::WindowGone);
        return Err(InsertGuardError::WindowGone);
    }
    let uia = match Uia::open(target) {
        Ok(uia) => uia,
        Err(refusal) => {
            let err = map_refusal_to_insert_error(refusal);
            plan.phase = PreviewInsertPhase::Aborted(err);
            return Err(err);
        }
    };
    let mut host = WindowsReplaceHost {
        uia,
        root_window: hwnd(plan.expected_foreground_window),
        cancel: cancel.clone(),
    };
    super::execute_guarded_insert(plan, &mut host, project_locked, cancel)
}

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

/// The longest selection that is accepted, in UTF-16 units. That is how the
/// accessibility interface counts. A longer selection is refused whole.
pub const MAX_UNITS: usize = 20_000;

/// Whether this system can read a selection at all.
pub const AVAILABLE: bool = cfg!(windows);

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

/// One read, in the only order allowed: describe, check, read, check again.
pub fn read(host: &mut dyn Host) -> Outcome {
    let facts = match host.facts() {
        Ok(facts) => facts,
        Err(refusal) => return Outcome::Refused(refusal),
    };
    if let Some(refusal) = gate(&facts) {
        return Outcome::Refused(refusal);
    }
    let ranges = match host.ranges() {
        Ok(ranges) => ranges,
        Err(refusal) => return Outcome::Refused(refusal),
    };
    let identity_after = host.identity();
    match decide(Snapshot {
        facts,
        ranges,
        identity_after,
    }) {
        Ok(text) => Outcome::Accepted {
            text,
            source: host.source(),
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

/// `--read-selection-from <handle>`: run one read through the same rules as
/// the button, print the report and return an exit code. No window opens.
pub fn command_line(args: &[String]) -> Option<i32> {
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
}

//! Headless checks that every control has a name and the shortcuts work.
//! These run without a display, so they cover each platform in CI. They do not
//! show what a screen reader announces.

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, SharedString};

use crate::MainWindow as AppWindow;

const VIEWS: [(i32, &str); 10] = [
    (0, "Files"),
    (1, "Review"),
    (2, "Media"),
    (3, "Translate"),
    (4, "Jobs"),
    (5, "Models"),
    (6, "Discover"),
    (7, "Help"),
    (8, "Interpret"),
    (9, "Agent"),
];

fn window() -> AppWindow {
    // The platform can be set once per thread. A test may open several windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let app = AppWindow::new().expect("window");
    app.show().expect("show");
    app.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    app
}

fn interactive(element: &ElementHandle) -> bool {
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
}

fn unnamed(app: &AppWindow) -> Vec<String> {
    ElementQuery::from_root(app)
        .match_descendants()
        .match_predicate(interactive)
        .find_all()
        .into_iter()
        .filter(|e| e.accessible_label().is_none_or(|l| l.trim().is_empty()))
        .map(|e| {
            format!(
                "{:?} {} {:?} value {:?} at {:?}",
                e.accessible_role(),
                e.type_name().unwrap_or_default(),
                e.accessible_placeholder_text().unwrap_or_default(),
                e.accessible_value().unwrap_or_default(),
                e.absolute_position()
            )
        })
        .collect()
}

#[test]
fn every_control_in_every_view_has_a_name() {
    let app = window();
    for (tab, name) in VIEWS {
        app.set_active_tab(tab);
        let missing = unnamed(&app);
        assert!(
            missing.is_empty(),
            "{name}: controls without a name: {missing:#?}"
        );
        let named = ElementQuery::from_root(&app)
            .match_descendants()
            .match_predicate(interactive)
            .find_all()
            .len();
        assert!(named > 3, "{name}: expected controls, found {named}");
    }
}

#[test]
fn a_hidden_sidebar_and_a_busy_window_keep_their_names() {
    let app = window();
    app.set_active_tab(3);
    assert!(app.get_sidebar_open(), "the sidebar starts open");
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_sidebar_open(false);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_quick_source("Please wait at the station.".into());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_is_busy(true);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
}

fn press(app: &AppWindow, text: impl Into<SharedString>) {
    let text = text.into();
    let window = app.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn with_modifier(app: &AppWindow, modifier: Key, text: impl Into<SharedString>) {
    let modifier = SharedString::from(modifier);
    let window = app.window();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: modifier.clone(),
    });
    press(app, text);
    window.dispatch_event(WindowEvent::KeyReleased { text: modifier });
}

#[test]
fn alt_and_a_digit_opens_each_view() {
    let app = window();
    assert_eq!(app.get_active_tab(), 9, "starts on Agent Home");
    for digit in 1..=9 {
        with_modifier(&app, Key::Alt, digit.to_string());
        assert_eq!(app.get_active_tab(), digit - 1, "Alt+{digit}");
    }
    with_modifier(&app, Key::Alt, "0");
    assert_eq!(app.get_active_tab(), 9, "Alt+0 returns to Agent Home");
    app.set_active_tab(8);
    // A digit alone types into the page. It does not change the view.
    press(&app, "2");
    assert_eq!(app.get_active_tab(), 8);
}

#[test]
fn escape_cancels_a_running_job_and_leaves_the_sidebar_alone() {
    let app = window();
    press(&app, Key::Escape);
    assert!(app.get_sidebar_open());

    let canceled = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = canceled.clone();
    app.on_cancel_clicked(move || seen.set(seen.get() + 1));
    press(&app, Key::Escape);
    assert_eq!(canceled.get(), 0, "nothing is running");
    app.set_is_busy(true);
    press(&app, Key::Escape);
    assert_eq!(canceled.get(), 1);
}

#[test]
fn control_enter_submits_only_when_there_is_text() {
    let app = window();
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = actions.clone();
    app.on_compose_action(move |action| seen.borrow_mut().push(action.to_string()));
    app.set_active_tab(3);
    app.set_quick_source("".into());
    with_modifier(&app, Key::Control, Key::Return);
    assert!(actions.borrow().is_empty());
    app.set_quick_source("Please wait at the station.".into());
    with_modifier(&app, Key::Control, Key::Return);
    assert_eq!(*actions.borrow(), ["submit"]);
    // A running job blocks a second submission.
    app.set_is_busy(true);
    with_modifier(&app, Key::Control, Key::Return);
    assert_eq!(actions.borrow().len(), 1);
}

#[test]
fn a_named_button_runs_its_default_action() {
    let app = window();
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = actions.clone();
    app.on_compose_action(move |action| seen.borrow_mut().push(action.to_string()));
    app.set_active_tab(3);
    app.set_quick_source("Please wait at the station.".into());
    let found: Vec<_> = ElementHandle::find_by_accessible_label(&app, "New translation")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    assert_eq!(found.len(), 1, "one New translation button");
    found[0].invoke_accessible_default_action();
    assert_eq!(*actions.borrow(), ["new"]);
}

/// What happened after pressing Tab some number of times and then Enter.
fn outcome_after_tabs(tabs: usize) -> Vec<String> {
    let app = window();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions = seen.clone();
    app.on_compose_action(move |action| actions.borrow_mut().push(format!("action {action}")));
    app.on_refresh_jobs(|| {});
    app.set_active_tab(3);
    app.set_quick_source("Please wait at the station.".into());
    for _ in 0..tabs {
        press(&app, Key::Tab);
    }
    press(&app, Key::Return);
    let mut out = seen.borrow().clone();
    if !app.get_sidebar_open() {
        out.push("sidebar hidden".into());
    }
    if app.get_active_tab() != 3 {
        out.push(format!("view {}", app.get_active_tab()));
    }
    out
}

#[test]
fn tab_then_enter_reaches_the_sidebar_header_and_composer_buttons() {
    let reached: std::collections::BTreeSet<String> =
        (1..=30).flat_map(outcome_after_tabs).collect();
    for expected in [
        "action new",
        "view 4",
        "view 8",
        "sidebar hidden",
        "action pick",
        "action submit",
    ] {
        assert!(
            reached.contains(expected),
            "{expected} not reached: {reached:?}"
        );
    }
}

const SELECTION_BUTTON: &str = "Use selection from last window";

fn selection_buttons(app: &AppWindow) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(app, SELECTION_BUTTON)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .collect()
}

#[test]
fn the_selection_button_is_named_and_offered_only_where_it_works() {
    use crate::selection;
    let app = window();
    app.set_active_tab(3);
    app.set_quick_source("".into());
    selection::install(&app);
    assert_eq!(app.get_selection_available(), cfg!(windows));
    assert_eq!(selection_buttons(&app).len(), usize::from(cfg!(windows)));
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    // Shown on any system when switched on, so the control itself is checked
    // everywhere. The real read is replaced by a counter.
    app.set_selection_available(true);
    let pressed = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = pressed.clone();
    app.on_read_selection(move || seen.set(seen.get() + 1));
    let found = selection_buttons(&app);
    assert_eq!(found.len(), 1, "one selection button");
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    found[0].invoke_accessible_default_action();
    assert_eq!(pressed.get(), 1);
    // A read in progress blocks a second one.
    app.set_selection_busy(true);
    selection_buttons(&app)[0].invoke_accessible_default_action();
    assert_eq!(pressed.get(), 1);
    app.set_selection_busy(false);
    // It is offered for an empty composer only, so it never replaces typing.
    app.set_quick_source("Please wait at the station.".into());
    assert!(selection_buttons(&app).is_empty());
}

#[test]
fn an_accepted_selection_fills_the_source_and_does_not_translate() {
    use crate::selection::{self, Outcome};
    let app = window();
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = actions.clone();
    app.on_compose_action(move |action| seen.borrow_mut().push(action.to_string()));
    app.set_active_tab(3);
    let text = "Der Zug fährt um 09:30 von Gleis 4.";
    selection::apply(
        &app,
        &Outcome::Accepted {
            text: text.into(),
            source: "editor".into(),
        },
    );
    assert_eq!(app.get_quick_source(), text);
    assert_eq!(app.get_quick_target(), "");
    assert!(actions.borrow().is_empty(), "nothing is submitted");
    let status = app.get_selection_status().to_string();
    assert_eq!(
        status,
        "Took 35 characters from editor. Nothing was changed there."
    );
    assert!(!status.contains("Zug"), "the status never shows the text");
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, status.as_str()).count(),
        1,
        "the status line is on screen"
    );
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    // Editing the text retires the note about where it came from.
    app.set_quick_source("Der Zug".into());
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, status.as_str()).count(),
        0
    );
}

#[test]
fn a_refused_selection_leaves_the_source_alone_and_gives_the_reason() {
    use crate::selection::{self, Outcome, Refusal};
    let app = window();
    app.set_active_tab(3);
    app.set_quick_source("".into());
    for refusal in [
        Refusal::Password,
        Refusal::NoSelection,
        Refusal::Unavailable,
    ] {
        selection::apply(&app, &Outcome::Refused(refusal));
        assert_eq!(app.get_quick_source(), "");
        assert_eq!(app.get_selection_status(), refusal.message());
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, refusal.message()).count(),
            1,
            "{refusal:?} is on screen"
        );
    }
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
}

#[test]
fn a_recent_translation_is_a_named_button_that_puts_its_text_back() {
    let app = window();
    crate::recent::wire(&app);
    app.on_compose_action(|_| {});
    app.set_active_tab(8);
    crate::recent::remember(
        &app,
        "Where is the\nstation?",
        "Wo ist der Bahnhof?",
        "en",
        "de",
    );
    let found: Vec<_> =
        ElementHandle::find_by_accessible_label(&app, "Recent: Where is the station?").collect();
    assert_eq!(found.len(), 1);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_target_lang("fr".into());
    app.set_task_mode("Comedy".into());
    app.set_quick_target("Still editing".into());
    found[0].invoke_accessible_default_action();
    assert_eq!(app.get_quick_target(), "Still editing");
    app.set_quick_target("".into());
    found[0].invoke_accessible_default_action();
    assert_eq!(app.get_task_mode(), "Translate");
    assert_eq!(app.get_active_tab(), 3);
    assert_eq!(app.get_quick_source(), "Where is the\nstation?");
    assert_eq!(app.get_quick_target(), "Wo ist der Bahnhof?");
    assert_eq!(app.get_target_lang(), "de");
}

fn interpret_window(their: &str, yours: &str) -> AppWindow {
    use std::sync::{Arc, Mutex};
    let app = window();
    crate::interpret::wire(
        &app,
        Arc::new(Mutex::new(None)),
        Arc::new(Mutex::new(ut_engine::QuickSession::default())),
        std::rc::Rc::new(crate::voice::Session::default()),
    );
    app.set_active_tab(8);
    app.set_backend_spec("fake".into());
    app.set_source_lang(their.into());
    app.set_target_lang(yours.into());
    app
}

fn interpret_request(side: crate::interpret::Side, text: &str) -> crate::interpret::Request {
    crate::interpret::Request {
        side,
        text: text.into(),
        their: "de".into(),
        yours: "en".into(),
        backend: "fake".into(),
        project: String::new(),
        glossary: String::new(),
        formality: String::new(),
    }
}

fn interpret_done(translation: &str, warnings: &[&str]) -> crate::interpret::Done {
    crate::interpret::Done {
        translation: translation.into(),
        warnings: warnings.iter().map(|w| w.to_string()).collect(),
    }
}

/// A refused action adds no turn, starts no work and keeps what was typed.
fn assert_interpret_refused(app: &AppWindow, action: &str, reason: &str) {
    let typed = (app.get_interpret_a(), app.get_interpret_b());
    let turns = app.get_turns().row_count();
    app.invoke_interpret(action.into());
    let status = app.get_interpret_status();
    assert!(status.contains(reason), "{action}: {status}");
    assert!(!app.get_is_busy(), "{action} started work");
    assert_eq!(app.get_turns().row_count(), turns, "{action} added a turn");
    assert_eq!((app.get_interpret_a(), app.get_interpret_b()), typed);
    assert_eq!(
        ElementHandle::find_by_accessible_label(app, status.as_str()).count(),
        1,
        "the reason is on screen"
    );
}

#[test]
fn interpret_does_nothing_with_empty_words_except_say_so() {
    let app = interpret_window("de", "en");
    assert_interpret_refused(&app, "say-a", "Type what they said first.");
    app.set_interpret_b("   ".into());
    assert_interpret_refused(&app, "say-b", "Type what you want to say first.");
    assert_interpret_refused(&app, "read", "nothing to read");
    assert_interpret_refused(&app, "save", "nothing to save");
}

#[test]
fn interpret_refuses_a_reply_until_their_language_is_chosen() {
    let app = interpret_window("auto", "en");
    app.set_interpret_b("Platform 7.".into());
    assert_interpret_refused(&app, "say-b", "Choose their language");
    assert_eq!(app.get_interpret_b(), "Platform 7.");
}

#[test]
fn interpret_refuses_two_identical_languages() {
    let app = interpret_window("de", "de");
    app.set_interpret_a("Wo ist das Gleis?".into());
    app.set_interpret_b("Gleis 7.".into());
    assert_interpret_refused(&app, "say-a", "Both languages are the same");
    assert_interpret_refused(&app, "say-b", "Both languages are the same");
}

#[test]
fn interpret_ignores_actions_while_busy() {
    let app = interpret_window("de", "en");
    crate::interpret::complete(
        &app,
        &interpret_request(crate::interpret::Side::Them, "Wo ist das Gleis?"),
        false,
        false,
        Ok(interpret_done("Where is the platform?", &[])),
    );
    app.set_interpret_a("Danke.".into());
    app.set_interpret_status("Translating…".into());
    app.set_is_busy(true);
    for action in [
        "say-a", "say-b", "hear-a", "hear-b", "read", "save", "clear",
    ] {
        app.invoke_interpret(action.into());
        assert_eq!(app.get_interpret_status(), "Translating…", "{action}");
        assert_eq!(app.get_turns().row_count(), 1, "{action}");
        assert_eq!(app.get_interpret_a(), "Danke.", "{action}");
    }
}

#[test]
fn a_finished_interpret_turn_goes_first_and_clears_only_its_own_field() {
    use crate::interpret::{Side, complete};
    let app = interpret_window("de", "en");
    app.set_interpret_a("Wo ist das Gleis?".into());
    app.set_interpret_b("draft reply".into());
    app.set_is_busy(true);
    let first = interpret_request(Side::Them, "Wo ist das Gleis?");
    complete(
        &app,
        &first,
        false,
        false,
        Ok(interpret_done(
            "Where is the platform?",
            &["A number differs."],
        )),
    );
    assert!(!app.get_is_busy());
    assert_eq!(app.get_interpret_a(), "");
    assert_eq!(app.get_interpret_b(), "draft reply");
    app.set_interpret_b("Platform 7.".into());
    complete(
        &app,
        &interpret_request(Side::You, "Platform 7."),
        false,
        false,
        Ok(interpret_done("Gleis 7.", &[])),
    );
    assert_eq!(app.get_interpret_b(), "");
    let turns: Vec<_> = app.get_turns().iter().collect();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].who, "You said, in English");
    assert_eq!(turns[0].original, "Platform 7.");
    assert_eq!(turns[0].translation, "Gleis 7.");
    assert_eq!(turns[0].lang, "de");
    assert_eq!(turns[1].who, "They said, in German");
    assert_eq!(turns[1].lang, "en");
    // The demo backend is named on every turn, and warnings carry no codes.
    assert!(
        turns[0].note.contains("not a translation"),
        "{}",
        turns[0].note
    );
    assert!(
        turns[1].note.contains("A number differs."),
        "{}",
        turns[1].note
    );
    assert!(app.get_interpret_status().contains("Demo turn added"));
    for text in ["Gleis 7.", "Where is the platform?", "They said, in German"] {
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, text).count(),
            1,
            "{text} is on screen"
        );
    }
    // A real backend leaves the note empty when there are no warnings.
    let mut real = interpret_request(Side::Them, "Danke.");
    real.backend = "ollama:some-model".into();
    complete(
        &app,
        &real,
        false,
        false,
        Ok(interpret_done("Thanks.", &[])),
    );
    let newest = app.get_turns().row_data(0).expect("turn");
    assert_eq!(newest.note, "");
    assert_eq!(app.get_interpret_status(), "Turn added, German to English.");
}

#[test]
fn a_failed_or_stopped_interpret_turn_adds_nothing_and_keeps_the_words() {
    use crate::interpret::{Side, complete};
    let app = interpret_window("de", "en");
    let req = interpret_request(Side::Them, "Wo ist das Gleis?");
    app.set_interpret_a("Wo ist das Gleis?".into());
    app.set_is_busy(true);
    complete(
        &app,
        &req,
        false,
        false,
        Err("No turn was added. worker error: gone".into()),
    );
    assert!(!app.get_is_busy());
    assert_eq!(app.get_turns().row_count(), 0);
    assert_eq!(app.get_interpret_a(), "Wo ist das Gleis?");
    assert!(app.get_interpret_status().contains("No turn was added"));
    // Stopped: a result that arrived anyway is not shown.
    app.set_is_busy(true);
    app.set_status_line("Cancelling active worker…".into());
    complete(
        &app,
        &req,
        false,
        true,
        Ok(interpret_done("Where is the platform?", &[])),
    );
    assert_eq!(app.get_turns().row_count(), 0);
    assert_eq!(app.get_interpret_a(), "Wo ist das Gleis?");
    assert_eq!(app.get_interpret_status(), "Stopped. No turn was added.");
    assert_eq!(app.get_status_line(), "");
    // Words that were heard are put in the field so they can be corrected.
    app.set_interpret_a("".into());
    complete(
        &app,
        &req,
        true,
        false,
        Err("No turn was added. worker error: gone".into()),
    );
    assert_eq!(app.get_interpret_a(), "Wo ist das Gleis?");
    assert_eq!(app.get_turns().row_count(), 0);
}

#[test]
fn interpret_keeps_the_newest_two_hundred_turns_and_clear_removes_them() {
    use crate::interpret::{LIMIT, Side, complete};
    let app = interpret_window("de", "en");
    for n in 0..LIMIT + 3 {
        complete(
            &app,
            &interpret_request(Side::Them, &format!("Satz {n}")),
            false,
            false,
            Ok(interpret_done(&format!("Sentence {n}"), &[])),
        );
    }
    let turns = app.get_turns();
    assert_eq!(turns.row_count(), LIMIT);
    assert_eq!(
        turns.row_data(0).expect("newest").translation,
        format!("Sentence {}", LIMIT + 2)
    );
    assert_eq!(
        turns.row_data(LIMIT - 1).expect("oldest").original,
        "Satz 3"
    );
    app.set_interpret_a("still typing".into());
    app.invoke_interpret("clear".into());
    assert_eq!(app.get_turns().row_count(), 0);
    assert_eq!(app.get_interpret_a(), "still typing");
    assert_eq!(app.get_interpret_status(), "Cleared. Nothing was saved.");
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
}

#[test]
fn every_interpret_control_has_a_name_when_there_are_turns() {
    use crate::interpret::{Side, complete};
    let app = interpret_window("de", "en");
    for voice in [false, true] {
        app.set_voice_ready(voice);
        assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    }
    complete(
        &app,
        &interpret_request(Side::Them, "Wo ist das Gleis?"),
        false,
        false,
        Ok(interpret_done(
            "Where is the platform?",
            &["A number differs."],
        )),
    );
    for busy in [false, true] {
        app.set_is_busy(busy);
        assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    }
    app.set_is_busy(false);
    for name in [
        "Their language",
        "Your language",
        "What they said",
        "What you want to say",
        "Listen to them for five seconds",
        "Listen to me for five seconds",
        "Read aloud",
        "Save the conversation",
        "Clear the conversation",
    ] {
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, name)
                .filter(interactive)
                .count(),
            1,
            "{name}"
        );
    }
}

#[test]
fn comedy_controls_are_named_and_brief_edits_keep_the_set() {
    let app = window();
    app.set_active_tab(3);
    app.invoke_choose_task("Comedy".into());
    assert_eq!(app.get_task_mode(), "Comedy");
    app.set_voice_ready(true);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_quick_target("A: はい。\n[600] B: え？".into());
    app.set_quick_source("A new brief".into());
    app.set_comedy_format(2);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.invoke_choose_task("Translate".into());
    assert_eq!(app.get_task_mode(), "Comedy");
    assert!(app.get_quick_target().contains("[600]"));

    let check_buttons: Vec<_> = ElementHandle::find_by_accessible_label(&app, "Check script")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    assert_eq!(check_buttons.len(), 1);
    app.on_compose_action({
        let app_weak = app.as_weak();
        move |action| {
            if action == "check-script"
                && let Some(ui) = app_weak.upgrade()
            {
                let summary = crate::assistant::check_script(&ui);
                ui.set_quick_status(summary.into());
            }
        }
    });
    check_buttons[0].invoke_accessible_default_action();
    assert!(app.get_quick_details().contains("2 beats"));
}

fn selective_undo_fixture_transcript() -> ut_audio::Transcript {
    use ut_audio::asr::{TranscriptUnit, TranscriptUnitKind::Speech, UnitAlternative};
    ut_audio::Transcript {
        recording_sha256: None,
        demo: false,
        source_lang: "en".into(),
        duration_ms: 4000,
        warnings: vec![],
        units: vec![
            TranscriptUnit {
                id: "cue-1".into(),
                start_ms: 0,
                end_ms: 900,
                kind: Speech,
                text: "Take the bank.".into(),
                speaker: None,
                has_overlap: false,
                confidence: 0.9,
                words: vec![],
                alternatives: vec![UnitAlternative {
                    text: "Take the bag.".into(),
                    source: "earlier pass".into(),
                    confidence: Some(0.92),
                }],
            },
            TranscriptUnit {
                id: "cue-2".into(),
                start_ms: 1200,
                end_ms: 2500,
                kind: Speech,
                text: "Wait here. Look around.".into(),
                speaker: None,
                has_overlap: false,
                confidence: 0.9,
                words: vec![],
                alternatives: vec![],
            },
        ],
    }
}

#[test]
fn desktop_captions_selective_undo_controls_preserve_retiming_and_reject_conflicts() {
    let app = window();
    app.set_active_tab(2);
    app.set_track_mode(false);
    crate::captions::install_with_transcript(&app, selective_undo_fixture_transcript());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    let row0 = app.get_caption_rows().row_data(0).expect("cue 1");
    assert!(row0.can_suggest);
    assert_eq!(row0.suggestion_label, "Take the bag.");
    assert!(!row0.can_undo_suggestion);

    // Apply suggested reading, then independently retime the same cue and edit cue 2.
    app.invoke_cue_action("suggest".into(), 0);
    let after_suggest = app
        .get_caption_rows()
        .row_data(0)
        .expect("cue 1 after suggest");
    assert_eq!(after_suggest.source, "Take the bag.");
    assert!(after_suggest.can_undo_suggestion);
    assert!(app.get_audio_status().contains("Applied"));
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    app.invoke_cue_action("retime".into(), 0);
    assert_eq!(app.get_cue_panel(), "retime");
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_cue_start_ms("120".into());
    app.set_cue_end_ms("1050".into());
    app.invoke_cue_action("apply-retime".into(), 0);
    assert_eq!(app.get_cue_panel(), "");
    assert_eq!(
        app.get_caption_rows().row_data(0).expect("retimed").stamp,
        "[00:00.120 - 00:01.050] "
    );

    // Edit cue 2 manually to verify selective undo on cue 1 leaves cue 2 intact.
    app.invoke_edit_caption(1, "Wait right here. Look around.".into());

    // Preview selective undo, then cancel -> wording and timing stay as-is.
    app.invoke_cue_action("undo-preview".into(), 0);
    assert_eq!(app.get_cue_panel(), "undo-suggestion");
    assert!(app.get_cue_undo_can_apply());
    assert_eq!(app.get_cue_undo_before(), "Take the bag.");
    assert_eq!(app.get_cue_undo_after(), "Take the bank.");
    assert!(app.get_cue_undo_timing().contains("120 to 1050 ms"));
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.invoke_cue_action("close".into(), 0);
    assert_eq!(
        app.get_caption_rows()
            .row_data(0)
            .expect("cancel kept suggestion")
            .source,
        "Take the bag."
    );

    // Confirm selective undo -> restores cue 1 original wording while keeping retime and cue 2 edit.
    app.invoke_cue_action("undo-preview".into(), 0);
    app.invoke_cue_action("apply-undo-suggestion".into(), 0);
    assert_eq!(app.get_cue_panel(), "");
    let restored = app.get_caption_rows().row_data(0).expect("restored cue 1");
    assert_eq!(restored.source, "Take the bank.");
    assert_eq!(restored.stamp, "[00:00.120 - 00:01.050] ");
    assert!(!restored.can_undo_suggestion);
    assert_eq!(
        app.get_caption_rows().row_data(1).expect("cue 2").source,
        "Wait right here. Look around."
    );

    // Re-apply suggestion then edit away and back -> selective undo reports Conflict.
    app.invoke_cue_action("suggest".into(), 0);
    app.invoke_edit_caption(0, "Take the bench.".into());
    app.invoke_edit_caption(0, "Take the bag.".into());
    app.invoke_cue_action("undo-preview".into(), 0);
    assert_eq!(app.get_cue_panel(), "undo-suggestion");
    assert!(!app.get_cue_undo_can_apply());
    assert!(app.get_cue_undo_status().contains("Conflict"));
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.invoke_cue_action("close".into(), 0);

    // Splitting a cue retires any pending selective undo suggestion on the replaced unit.
    app.invoke_cue_action("split".into(), 0);
    assert_eq!(app.get_cue_panel(), "split");
    app.set_cue_time("500".into());
    app.invoke_cue_action("apply".into(), 0);
    assert_eq!(app.get_caption_rows().row_count(), 3);
    assert!(
        !app.get_caption_rows()
            .row_data(0)
            .expect("first half")
            .can_undo_suggestion
    );
    assert!(
        !app.get_caption_rows()
            .row_data(1)
            .expect("second half")
            .can_undo_suggestion
    );
}

#[test]
fn desktop_media_occurrence_button_is_named_and_shown_for_shared_signs() {
    let app = window();
    app.set_active_tab(2);
    app.set_track_mode(true);
    app.set_track_title("Visual captions / fixture".into());
    app.set_track_index(0);
    app.set_track_occurrence_count(3);
    app.set_track_occurrence_label("occ-sign-a".into());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    let buttons: Vec<_> =
        ElementHandle::find_by_accessible_label(&app, "Update occurrence occ-sign-a")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .collect();
    assert_eq!(buttons.len(), 1);
    let fired = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = fired.clone();
    app.on_track_action(move |action, _| {
        if action == "occurrence" {
            count.set(count.get() + 1);
        }
    });
    buttons[0].invoke_accessible_default_action();
    assert_eq!(fired.get(), 1);
}

#[test]
fn agent_chat_main_screen_checks_bindings_manages_tkg_and_gates_online() {
    use std::sync::{Arc, Mutex};
    let app = window();
    assert_eq!(app.get_active_tab(), 9);
    crate::agent::install(&app, Arc::new(Mutex::new(None)), false);

    // Every control stays named even with drawers, settings, and approval cards open.
    app.set_agent_drawer_open(true);
    app.set_agent_settings_open(true);
    app.set_agent_pending_id("apr-preview".into());
    app.set_agent_pending_summary("Allow lookup?".into());
    app.set_agent_pending_reason("Confirm first.".into());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    app.set_agent_pending_id("".into());
    app.set_agent_pending_summary("".into());
    app.set_agent_pending_reason("".into());

    // Wave 1 binding check works directly in chat
    app.invoke_agent_submit(
        "/check Mara paid 50 euros and Nora paid 80 euros. || Mara zahlte 80 Euro und Nora zahlte 50 Euro."
            .into(),
    );
    let last_idx = app.get_agent_messages().row_count() - 1;
    let last_msg = app.get_agent_messages().row_data(last_idx).expect("reply");
    assert!(
        last_msg.text.contains("BindingMismatch"),
        "{}",
        last_msg.text
    );

    // TKG remember & retract from drawer
    app.invoke_agent_remember("Platform".into(), "preferred_de".into(), "Gleis".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 1);
    let edge_id = app.get_agent_tkg_rows().row_data(0).expect("row").edge_id;
    app.invoke_agent_retract(edge_id);
    assert_eq!(app.get_agent_tkg_rows().row_count(), 0);

    // Offline blocks /lookup; Ask mode shows approval card and Deny resets orb to idle
    app.invoke_agent_submit("/lookup https://en.wiktionary.org/wiki/slang".into());
    let blk_idx = app.get_agent_messages().row_count() - 1;
    assert_eq!(
        app.get_agent_messages()
            .row_data(blk_idx)
            .expect("blk")
            .badge,
        "Refused"
    );

    app.invoke_agent_save_profile(
        "Kana".into(),
        "jade".into(),
        false,
        false,
        "ask".into(),
        "en.wiktionary.org".into(),
    );
    assert_eq!(app.get_agent_effective_name(), "Kana");
    app.invoke_agent_submit("/lookup https://en.wiktionary.org/wiki/slang".into());
    assert_eq!(app.get_agent_orb_state(), "awaiting_approval");
    assert!(!app.get_agent_pending_id().is_empty());
    app.invoke_agent_approve(false);
    assert_eq!(app.get_agent_orb_state(), "idle");
    assert_eq!(app.get_agent_pending_id(), "");

    // Paranoid ephemeral mode locks online back to offline
    app.invoke_agent_save_profile(
        "Kana".into(),
        "ocean".into(),
        true,
        true,
        "allowlist".into(),
        "en.wiktionary.org".into(),
    );
    assert!(app.get_agent_privacy_ephemeral());
    assert_eq!(app.get_agent_online_tier(), "offline");
}

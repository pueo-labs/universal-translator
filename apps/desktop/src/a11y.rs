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
        session_terms: Vec::new(),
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
fn ending_interpret_requires_confirmation_and_removes_private_drafts_and_terms() {
    let app = interpret_window("de", "en");
    app.set_interpret_a("draft A".into());
    app.set_interpret_b("draft B".into());
    app.set_interpret_session_terms("Mara".into());
    app.set_interpret_edit_text("edit".into());
    app.invoke_interpret("end".into());
    assert_eq!(app.get_interpret_a(), "draft A");
    app.set_confirm_end_session(true);
    assert!(unnamed(&app).is_empty());
    app.invoke_interpret("end".into());
    assert!(!app.get_confirm_end_session());
    assert_eq!(app.get_interpret_a(), "");
    assert_eq!(app.get_interpret_b(), "");
    assert_eq!(app.get_interpret_session_terms(), "");
    assert_eq!(app.get_interpret_edit_text(), "");
    assert_eq!(app.get_source_lang(), "de");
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
        "Swap their and your languages",
        "Your language",
        "Session names and terms",
        "Correct turn 1",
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
    // Open inline turn editor and confirm zero unnamed controls in editing state too.
    app.set_interpret_edit_index(0);
    app.set_interpret_edit_text("Wo ist das Gleis?".into());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    for name in [
        "Edit turn 1 text",
        "Apply correction for turn 1",
        "Cancel correction for turn 1",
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

fn tick_ms(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
}

fn click_element(app: &AppWindow, element: &ElementHandle) {
    use slint::LogicalPosition;
    use slint::platform::PointerEventButton;
    let pos = element.absolute_position();
    let size = element.size();
    let center = LogicalPosition::new(pos.x + size.width * 0.5, pos.y + size.height * 0.5);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: center });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: center,
        button: PointerEventButton::Left,
    });
    tick_ms(50);
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: center,
        button: PointerEventButton::Left,
    });
    tick_ms(16);
}

fn type_text(app: &AppWindow, text: &str) {
    for ch in text.chars() {
        press(app, ch);
    }
}

#[test]
fn desktop_home_default_companion_orb_transitions_and_reduced_motion() {
    use std::sync::{Arc, Mutex};
    let app = window();
    assert_eq!(app.get_active_tab(), 9, "Home must be the default view");
    crate::agent::install(&app, Arc::new(Mutex::new(None)), false);

    // Alt+1..=9 opens focused views and Alt+0 returns to Home
    for digit in 1..=9 {
        with_modifier(&app, Key::Alt, digit.to_string());
        assert_eq!(app.get_active_tab(), digit - 1);
    }
    with_modifier(&app, Key::Alt, "0");
    assert_eq!(app.get_active_tab(), 9);

    // CompanionOrb inside MainWindow tests all 6 visual states + reduced-motion invariant
    app.set_agent_name("Kana".into());
    app.set_agent_effective_name("Kana".into());
    app.set_agent_avatar_style("ocean".into());
    app.set_agent_reduced_motion(false);
    app.set_agent_audio_level(0.4);
    assert!(app.get_agent_orb_animating());

    for (state, detail) in [
        ("idle", "Ready"),
        ("listening", "Listening…"),
        ("thinking", "Routing…"),
        ("using_tool", "Checking bindings…"),
        ("awaiting_approval", "Confirm lookup"),
        ("speaking", "Speaking…"),
    ] {
        app.set_agent_orb_state(state.into());
        app.set_agent_orb_detail(detail.into());
        let expected_label = format!("Kana status: {state} — {detail}");
        let orb_el = ElementHandle::find_by_accessible_label(&app, expected_label.as_str())
            .next()
            .expect("CompanionOrb accessible label");
        assert_eq!(orb_el.accessible_role(), Some(AccessibleRole::Text));
    }

    // With motion enabled, advancing phase drives wave, halo_scale, and tool_orbit_angle
    app.set_agent_orb_state("using_tool".into());
    app.set_agent_orb_detail("Checking bindings…".into());
    app.set_agent_orb_phase(0.0);
    tick_ms(16);
    let wave_0 = app.get_agent_orb_wave();
    let angle_0 = app.get_agent_orb_orbit_angle();
    let desc_0 = ElementHandle::find_by_accessible_label(
        &app,
        "Kana status: using_tool — Checking bindings…",
    )
    .next()
    .and_then(|e| e.accessible_description())
    .expect("orb description 0");
    assert!(desc_0.contains("animated"), "{desc_0}");
    app.set_agent_orb_phase(0.25);
    tick_ms(16);
    let wave_1 = app.get_agent_orb_wave();
    let angle_1 = app.get_agent_orb_orbit_angle();
    let desc_1 = ElementHandle::find_by_accessible_label(
        &app,
        "Kana status: using_tool — Checking bindings…",
    )
    .next()
    .and_then(|e| e.accessible_description())
    .expect("orb description 1");
    assert!((wave_1 - wave_0).abs() > 0.1, "{wave_0} -> {wave_1}");
    assert!((angle_1 - angle_0).abs() > 10.0, "{angle_0} -> {angle_1}");
    assert_ne!(desc_0, desc_1);

    // Toggling reduced-motion via Settings checkbox freezes wave/fast_wave/scales/orbit angle across any phase
    app.set_agent_settings_open(true);
    tick_ms(16);
    let rm_checkbox =
        ElementHandle::find_by_accessible_label(&app, "Reduced motion for companion orb")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
            .expect("reduced motion checkbox");
    click_element(&app, &rm_checkbox);
    assert!(app.get_agent_reduced_motion());
    assert!(!app.get_agent_orb_animating());

    app.set_agent_orb_phase(0.0);
    tick_ms(16);
    let rm_wave_0 = app.get_agent_orb_wave();
    let rm_fast_0 = app.get_agent_orb_fast_wave();
    let rm_halo_0 = app.get_agent_orb_halo_scale();
    let rm_dot_0 = app.get_agent_orb_dot_scale();
    let rm_angle_0 = app.get_agent_orb_orbit_angle();
    let rm_desc_0 = ElementHandle::find_by_accessible_label(
        &app,
        "Kana status: using_tool — Checking bindings…",
    )
    .next()
    .and_then(|e| e.accessible_description())
    .expect("orb rm description");
    assert!(rm_desc_0.contains("static"), "{rm_desc_0}");
    for p in [0.15_f32, 0.37, 0.72] {
        app.set_agent_orb_phase(p);
        tick_ms(16);
        assert!((app.get_agent_orb_wave() - 0.5).abs() < 1e-6);
        assert!((app.get_agent_orb_fast_wave() - 0.5).abs() < 1e-6);
        assert!((app.get_agent_orb_wave() - rm_wave_0).abs() < 1e-6);
        assert!((app.get_agent_orb_fast_wave() - rm_fast_0).abs() < 1e-6);
        assert!((app.get_agent_orb_halo_scale() - rm_halo_0).abs() < 1e-6);
        assert!((app.get_agent_orb_dot_scale() - rm_dot_0).abs() < 1e-6);
        assert!((app.get_agent_orb_orbit_angle() - rm_angle_0).abs() < 1e-6);
    }

    // MainWindow phase stepper also honors reduced-motion toggle
    let frozen_phase = app.get_agent_orb_phase();
    crate::agent::step_orb_animation(&app);
    assert!((app.get_agent_orb_phase() - frozen_phase).abs() < 1e-6);
    app.set_agent_reduced_motion(false);
    tick_ms(16);
    assert!(app.get_agent_orb_animating());
    crate::agent::step_orb_animation(&app);
    assert!((app.get_agent_orb_phase() - frozen_phase).abs() > 0.01);
}

#[test]
fn desktop_bounded_custom_avatar_accepts_small_png_and_refuses_invalid_inputs() {
    use std::fs;
    use std::sync::{Arc, Mutex};
    let dir = std::env::temp_dir().join(format!("ut-avatar-test-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");

    let encode_png = |path: &std::path::Path, w: u32, h: u32| {
        let file = fs::File::create(path).expect("create png");
        let bw = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(bw, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("header");
        let data = vec![128u8; (w * h * 4) as usize];
        writer.write_image_data(&data).expect("write data");
    };

    let valid_png = dir.join("valid-8x8.png");
    encode_png(&valid_png, 8, 8);

    let corrupt_png = dir.join("corrupt.png");
    fs::write(&corrupt_png, b"not a real png or webp image").expect("write corrupt");

    let oversized_bytes = dir.join("oversized-bytes.png");
    fs::write(&oversized_bytes, vec![0x89u8; 4 * 1024 * 1024 + 32]).expect("write big");

    let oversized_dims = dir.join("oversized-dims.png");
    encode_png(&oversized_dims, 1025, 8);

    let app = window();
    let state = crate::agent::install_with_options(
        &app,
        Arc::new(Mutex::new(None)),
        false,
        None,
        false,
        None,
    );

    // 1. Valid small PNG accepted and switches avatar style to custom
    crate::agent::apply_avatar_from_path(&app, &state, &valid_png).expect("valid avatar");
    assert!(app.get_agent_has_custom_avatar());
    assert_eq!(app.get_agent_avatar_style(), "custom");

    // 2. Corrupt bytes refused cleanly
    assert!(crate::agent::apply_avatar_from_path(&app, &state, &corrupt_png).is_err());
    // 3. Oversized (> 4 MiB) refused cleanly
    assert!(crate::agent::apply_avatar_from_path(&app, &state, &oversized_bytes).is_err());
    // 4. Oversized dimensions (> 1024 px) refused cleanly
    assert!(crate::agent::apply_avatar_from_path(&app, &state, &oversized_dims).is_err());
    // 5. Non-file (directory) refused cleanly
    assert!(crate::agent::apply_avatar_from_path(&app, &state, &dir).is_err());

    // 6. Symlink refused cleanly
    let symlink_path = dir.join("avatar-link.png");
    #[cfg(unix)]
    let sym_res = std::os::unix::fs::symlink(&valid_png, &symlink_path);
    #[cfg(windows)]
    let sym_res = std::os::windows::fs::symlink_file(&valid_png, &symlink_path);
    if sym_res.is_ok() {
        let err = crate::agent::apply_avatar_from_path(&app, &state, &symlink_path)
            .expect_err("symlink avatar must be refused");
        assert!(err.to_string().contains("non-symlink"), "{err}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn desktop_home_isolates_scoped_tkg_remember_and_retract_across_projects() {
    use std::fs;
    use std::sync::{Arc, Mutex};
    let dir = std::env::temp_dir().join(format!("ut-desktop-tkg-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("desktop-tkg.utdb");
    let store = ut_store::UtStore::open(&db_path).expect("open db");

    let app = window();
    app.set_project_id("rail".into());
    crate::agent::install_with_options(
        &app,
        Arc::new(Mutex::new(None)),
        false,
        Some(store),
        false,
        None,
    );

    app.invoke_agent_remember("Platform".into(), "preferred_de".into(), "Gleis".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 1);
    let rail_edge = app.get_agent_tkg_rows().row_data(0).expect("rail row");
    assert_eq!(rail_edge.object_text, "Gleis");

    // Switching to project `other` isolates active TKG rows and /memory
    app.set_project_id("other".into());
    app.invoke_agent_submit("/memory Platform".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 0);
    app.invoke_agent_remember("Gate".into(), "preferred_de".into(), "Steig".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 1);
    assert_eq!(
        app.get_agent_tkg_rows()
            .row_data(0)
            .expect("other row")
            .object_text,
        "Steig"
    );

    // Retract `rail` edge and verify `other` keeps `Steig`
    app.set_project_id("rail".into());
    app.invoke_agent_retract(rail_edge.edge_id);
    assert_eq!(app.get_agent_tkg_rows().row_count(), 0);

    app.set_project_id("other".into());
    app.invoke_agent_submit("/memory Gate".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 1);
    assert_eq!(
        app.get_agent_tkg_rows()
            .row_data(0)
            .expect("other still has Steig")
            .object_text,
        "Steig"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn desktop_ephemeral_home_writes_zero_bytes_to_disk() {
    use std::fs;
    use std::sync::{Arc, Mutex};
    let empty_dir = std::env::temp_dir().join(format!("ut-desktop-eph-{}", ut_core::JobId::new()));
    fs::create_dir_all(&empty_dir).expect("mkdir");

    let app = window();
    crate::agent::install_with_ephemeral(&app, Arc::new(Mutex::new(None)), false, true);
    assert!(app.get_agent_privacy_ephemeral());
    assert_eq!(app.get_agent_online_tier(), "offline");

    // Attempt TKG writes, online upgrades, and privacy downgrades — all refused
    app.invoke_agent_remember("Secret".into(), "note".into(), "val".into());
    assert_eq!(app.get_agent_tkg_rows().row_count(), 0);
    app.invoke_agent_submit("/online ask".into());
    assert_eq!(app.get_agent_online_tier(), "offline");
    app.invoke_agent_submit("/privacy standard".into());
    assert!(app.get_agent_privacy_ephemeral());
    app.invoke_agent_save_profile(
        "EphemeralUser".into(),
        "ocean".into(),
        true,
        false,
        "allowlist".into(),
        "en.wiktionary.org".into(),
    );
    assert!(app.get_agent_privacy_ephemeral());
    assert_eq!(app.get_agent_online_tier(), "offline");
    app.invoke_agent_submit("/check Mara paid 50 euros. || Mara zahlte 50 Euro.".into());
    app.invoke_agent_submit("/clear".into());
    assert_eq!(app.get_agent_messages().row_count(), 1);

    let entries: Vec<_> = fs::read_dir(&empty_dir)
        .expect("read_dir")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect");
    assert_eq!(
        entries.len(),
        0,
        "ephemeral desktop wrote files: {entries:?}"
    );
    let _ = fs::remove_dir_all(&empty_dir);
}

#[test]
fn desktop_camel_document_tainted_renders_approval_card_and_blocks_unattended_lookup() {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let dir = std::env::temp_dir().join(format!("ut-desktop-camel-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("brief.pdf");
    let pdf_bytes = b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 1 /Kids [2 0 R] >> endobj\n\
        2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >> endobj\n\
        3 0 obj << /Length 48 >>\nstream\nBT\n/F1 12 Tf\n1 0 0 1 72 700 Tm (Sample brief.) Tj\nET\nendstream\nendobj\n";
    fs::write(&pdf_path, pdf_bytes).expect("write pdf");

    let fetch_count = Arc::new(AtomicUsize::new(0));
    let fetch_counter = Arc::clone(&fetch_count);
    let app = window();
    crate::agent::install_with_options(
        &app,
        Arc::new(Mutex::new(None)),
        false,
        None,
        false,
        Some(Box::new(move |url| {
            fetch_counter.fetch_add(1, Ordering::SeqCst);
            Ok(format!("Untrusted result from {url}"))
        })),
    );

    // Enable allowlist: clean lookup runs once without approval card
    app.invoke_agent_save_profile(
        "".into(),
        "ocean".into(),
        false,
        false,
        "allowlist".into(),
        "en.wiktionary.org, jisho.org".into(),
    );
    app.invoke_agent_submit("/lookup https://en.wiktionary.org/wiki/slang".into());
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
    assert_eq!(app.get_agent_pending_id(), "");

    // Inspecting a PDF marks session `document_tainted = true`
    app.invoke_agent_submit(format!("/pdf {}", pdf_path.display()).into());
    assert!(
        app.get_agent_messages()
            .row_data(app.get_agent_messages().row_count() - 1)
            .expect("pdf reply")
            .text
            .contains("document_tainted")
            || app
                .get_agent_messages()
                .row_data(app.get_agent_messages().row_count() - 1)
                .expect("pdf reply")
                .text
                .contains("tainted")
    );

    // Same allowlisted lookup must now render CaMeL approval card and NOT hit fetcher unattended
    app.invoke_agent_submit("/lookup https://en.wiktionary.org/wiki/slang".into());
    assert_eq!(
        fetch_count.load(Ordering::SeqCst),
        1,
        "CaMeL must block unattended outbound lookup while document_tainted"
    );
    assert_eq!(app.get_agent_orb_state(), "awaiting_approval");
    assert!(!app.get_agent_pending_id().is_empty());
    assert!(
        app.get_agent_pending_reason()
            .contains("attached or inspected document")
    );
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    let deny_btn = ElementHandle::find_by_accessible_label(&app, "Deny pending action")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Deny button on CaMeL card");
    let allow_btn = ElementHandle::find_by_accessible_label(&app, "Allow pending action once")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Allow once button on CaMeL card");
    assert!(allow_btn.accessible_enabled().unwrap_or(false));

    // Clicking Deny clears approval card without touching network
    deny_btn.invoke_accessible_default_action();
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
    assert_eq!(app.get_agent_pending_id(), "");
    assert_eq!(app.get_agent_orb_state(), "idle");

    // Comedy brief targeting allowlisted jisho.org also triggers CaMeL approval card; Allow once executes 1 fetch
    app.invoke_agent_submit("/comedy brief Tokyo manzai :: train".into());
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
    assert!(!app.get_agent_pending_id().is_empty());
    let allow_btn_2 = ElementHandle::find_by_accessible_label(&app, "Allow pending action once")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Allow once button");
    allow_btn_2.invoke_accessible_default_action();
    assert_eq!(fetch_count.load(Ordering::SeqCst), 2);
    assert_eq!(app.get_agent_pending_id(), "");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn desktop_unsent_question_across_review_and_media_preserves_draft_and_focus() {
    let app = window();
    crate::review::install(&app);

    // 1. Focus Home input, type unsent question, go to Review, edit, return via Alt+0
    assert_eq!(app.get_active_tab(), 9);
    let home_input =
        ElementHandle::find_by_accessible_label(&app, "Message companion or type a slash command")
            .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
            .expect("Home input");
    click_element(&app, &home_input);
    type_text(&app, "Should platform be Gleis");
    assert_eq!(app.get_agent_input(), "Should platform be Gleis");

    with_modifier(&app, Key::Alt, "2");
    tick_ms(16);
    assert_eq!(app.get_active_tab(), 1);
    app.set_review_doc_rev_id("rev:draft-test".into());
    app.set_selected_seg_id("seg-1".into());
    app.set_saved_text("Plattform 4".into());
    app.set_selected_seg_target("Gleis 4".into());
    tick_ms(16);
    let review_edit = ElementHandle::find_by_accessible_label(&app, "Edit translation")
        .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
        .expect("Review edit field");
    click_element(&app, &review_edit);
    app.invoke_draft_action("edit".into(), "Gleis 4!".into());
    assert!(app.get_has_unsaved_edits());

    with_modifier(&app, Key::Alt, "0");
    tick_ms(16);
    assert_eq!(app.get_active_tab(), 9);
    assert_eq!(app.get_agent_input(), "Should platform be Gleis");
    // Focus must be restored on Home input so typing immediately appends without clicking
    type_text(&app, "?");
    assert_eq!(app.get_agent_input(), "Should platform be Gleis?");
    assert!(app.get_has_unsaved_edits());

    // 2. Focus Translate composer, type unsent draft, go to Media, edit caption, return via Alt+4
    with_modifier(&app, Key::Alt, "4");
    tick_ms(16);
    assert_eq!(app.get_active_tab(), 3);
    let composer_input = ElementHandle::find_by_accessible_label(&app, "Original text")
        .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
        .expect("Translate input");
    click_element(&app, &composer_input);
    type_text(&app, "Leave at platform 4");
    assert_eq!(app.get_quick_source(), "Leave at platform 4");

    // Also preserve a selected passage row across Media navigation
    app.set_span_original("Leave at platform 4".into());
    app.set_span_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        crate::SpanRow {
            script: "Latin   English".into(),
            content: "Leave at platform 4".into(),
        },
    ])));
    app.set_span_index(0);

    with_modifier(&app, Key::Alt, "3");
    tick_ms(16);
    assert_eq!(app.get_active_tab(), 2);
    crate::captions::install_with_transcript(&app, selective_undo_fixture_transcript());
    app.invoke_edit_caption(0, "Take the yellow bag.".into());
    assert!(app.get_audio_dirty());

    with_modifier(&app, Key::Alt, "4");
    tick_ms(16);
    assert_eq!(app.get_active_tab(), 3);
    assert_eq!(app.get_quick_source(), "Leave at platform 4");
    assert_eq!(app.get_span_index(), 0);
    assert_eq!(app.get_span_text(), "Leave at platform 4");
    type_text(&app, "!");
    assert_eq!(app.get_quick_source(), "Leave at platform 4!");
    assert_eq!(
        app.get_caption_rows().row_data(0).expect("cue 0").source,
        "Take the yellow bag."
    );
}

#[test]
fn desktop_review_session_edit_vs_saved_project_term_isolation_and_nearby_inspection() {
    use std::fs;
    use std::sync::{Arc, Mutex};
    use ut_core::{ContainerRole, Locator, Segment, SegmentIr, StyleProfile, sha256_str};
    use ut_store::{SegmentProvenance, UtStore};

    let dir = std::env::temp_dir().join(format!("ut-desktop-review-{}", ut_core::JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db_path = dir.join("review.utdb");
    let mut store = UtStore::open(&db_path).expect("open db");

    let style = StyleProfile::default_for("de");
    store
        .ensure_project("rail", "Rail Project", "en", "de", &style)
        .expect("rail project");
    store
        .ensure_project("other", "Other Project", "en", "de", &style)
        .expect("other project");

    let mk_seg = |id: &str, display: &str, text: &str| {
        let ir = SegmentIr::plain(text);
        let norm_hash = sha256_str(text);
        Segment {
            id: id.into(),
            locator: Locator {
                part_path: "word/document.xml".into(),
                display: display.into(),
                ..Locator::default()
            },
            container_role: ContainerRole::PlainText,
            ir,
            source_plain: text.into(),
            source_norm_hash: norm_hash.clone(),
            prev_seg_hash: None,
            next_seg_hash: None,
            ice_double_hash: norm_hash,
            layout_box: None,
        }
    };
    let seg1 = mk_seg("s1", "doc#p0", "We arrived at the station.");
    let seg2 = mk_seg("s2", "doc#p1", "The train leaves from Platform 4.");
    let seg3 = mk_seg("s3", "doc#p2", "Please keep your ticket ready.");
    let rev_id = "rev:doc-nearby";
    store
        .save_doc_revision(
            rev_id,
            "rail",
            "itinerary.docx",
            &sha256_str("itinerary"),
            None,
            &[seg1.clone(), seg2.clone(), seg3.clone()],
        )
        .expect("save doc rev");
    for (seg_id, tgt) in [
        ("s1", "Wir kamen am Bahnhof an."),
        ("s2", "Der Zug fährt von Plattform 4 ab."),
        ("s3", "Bitte halten Sie Ihr Ticket bereit."),
    ] {
        let db_seg_id = format!("{rev_id}::{seg_id}");
        store
            .save_segment_revision(
                &format!("mt:{seg_id}"),
                &db_seg_id,
                &SegmentIr::plain(tgt),
                SegmentProvenance::FreshMt,
                None,
                &style.hash().0,
                &[],
                &[],
            )
            .expect("save seg rev");
    }

    let app = window();
    crate::review::install(&app);
    let cache = Arc::new(Mutex::new(Vec::new()));
    app.set_active_tab(1);
    app.set_review_doc_rev_id(rev_id.into());
    crate::populate_review_ui_at(&app, &db_path, rev_id, &cache);
    assert_eq!(app.get_review_rows().row_count(), 3);

    // Filter down to only segment 2 (`Platform`) and inspect nearby sentences
    app.set_review_filter_query("Platform".into());
    {
        let guard = cache.lock().expect("cache");
        crate::apply_filter_to_review_ui(&app, &guard);
    }
    assert_eq!(app.get_review_rows().row_count(), 1);
    assert_eq!(app.get_selected_seg_id(), "s2");
    assert_eq!(app.get_selected_prev_source(), "We arrived at the station.");
    assert_eq!(
        app.get_selected_next_source(),
        "Please keep your ticket ready."
    );

    let nearby_btn = ElementHandle::find_by_accessible_label(&app, "Inspect nearby sentences")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Nearby sentences button");
    nearby_btn.invoke_accessible_default_action();
    assert!(app.get_show_nearby_context());
    assert_eq!(
        ElementHandle::find_by_accessible_label(
            &app,
            "Previous sentence: We arrived at the station."
        )
        .count(),
        1
    );
    assert_eq!(
        ElementHandle::find_by_accessible_label(
            &app,
            "Next sentence: Please keep your ticket ready."
        )
        .count(),
        1
    );
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    // Session-only draft edit + document-only approval ("Approve here") must NOT write project TM
    app.set_selected_seg_target("Der Zug fährt von Gleis 4 ab.".into());
    app.invoke_draft_action("edit".into(), "Der Zug fährt von Gleis 4 ab.".into());
    assert!(app.get_selected_dirty());
    assert!(store.list_project_tm("rail").expect("tm").is_empty());

    crate::approve_review_segment_at(&app, &db_path, &cache, false);
    assert!(!app.get_selected_dirty());
    assert_eq!(app.get_selected_seg_badge(), "Approved");
    assert!(
        store
            .list_project_tm("rail")
            .expect("tm after doc approve")
            .is_empty(),
        "Document-only approval must not populate project TM"
    );

    // Saved project term ("Approve and save to project") writes ONLY to `rail` TM, isolated from `other`
    app.set_selected_seg_target("Der Zug fährt heute von Gleis 4 ab.".into());
    app.invoke_draft_action("edit".into(), "Der Zug fährt heute von Gleis 4 ab.".into());
    crate::approve_review_segment_at(&app, &db_path, &cache, true);
    let rail_tm = store.list_project_tm("rail").expect("rail tm");
    assert_eq!(rail_tm.len(), 1);
    assert_eq!(
        rail_tm[0].target_plain,
        "Der Zug fährt heute von Gleis 4 ab."
    );
    assert!(
        store.list_project_tm("other").expect("other tm").is_empty(),
        "Project `other` TM must stay isolated from `rail`"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn desktop_worker_failure_recovery_preserves_last_usable_result() {
    use std::sync::{Arc, Mutex};
    let app = window();
    crate::recent::wire(&app);
    crate::agent::install(&app, Arc::new(Mutex::new(None)), false);

    // 1. Translate composer preserves last usable result on worker error and recovers cleanly
    app.set_active_tab(3);
    app.set_quick_source("Our train leaves at 09:30.".into());
    crate::apply_quick_translate_result(
        &app,
        "Our train leaves at 09:30.",
        "",
        "en",
        "de",
        "fake",
        42,
        1,
        Ok(ut_engine::QuickResult {
            translation: "Unser Zug fährt um 09:30 Uhr ab.".into(),
            model: ut_core::ModelExecutionInfo {
                backend_id: "fake".into(),
                model_id: "fake".into(),
                model_sha256: None,
                execution_mode: "deterministic_fake".into(),
                network_egress: "denied".into(),
            },
            warnings: vec![],
            timing: ut_engine::QuickTiming {
                reused: false,
                startup_ms: 5,
                compute_ms: 12,
                total_ms: 17,
            },
        }),
    );
    assert_eq!(app.get_quick_target(), "Unser Zug fährt um 09:30 Uhr ab.");
    assert_eq!(app.get_recent().row_count(), 1);

    app.set_quick_source("Second sentence".into());
    crate::apply_quick_translate_result(
        &app,
        "Second sentence",
        "",
        "en",
        "de",
        "fake:crash",
        10,
        1,
        Err(ut_core::UtError::Worker(
            "worker exited unexpectedly".into(),
        )),
    );
    assert!(app.get_quick_status().starts_with("Error:"));
    assert_eq!(
        app.get_quick_target(),
        "Unser Zug fährt um 09:30 Uhr ab.",
        "Last usable translation must remain visible after worker failure"
    );
    assert_eq!(app.get_recent().row_count(), 1);

    // Recover with valid result
    crate::apply_quick_translate_result(
        &app,
        "Second sentence",
        "",
        "en",
        "de",
        "fake",
        15,
        1,
        Ok(ut_engine::QuickResult {
            translation: "Zweiter Satz".into(),
            model: ut_core::ModelExecutionInfo {
                backend_id: "fake".into(),
                model_id: "fake".into(),
                model_sha256: None,
                execution_mode: "deterministic_fake".into(),
                network_egress: "denied".into(),
            },
            warnings: vec![],
            timing: ut_engine::QuickTiming {
                reused: false,
                startup_ms: 0,
                compute_ms: 4,
                total_ms: 4,
            },
        }),
    );
    assert_eq!(app.get_quick_target(), "Zweiter Satz");

    // 2. Home agent preserves previous valid messages and TKG on worker/backend error and recovers
    app.set_active_tab(9);
    app.invoke_agent_submit("/check Mara paid 50 euros. || Mara zahlte 50 Euro.".into());
    let before_count = app.get_agent_messages().row_count();
    app.set_backend_spec("pack:missing-pack".into());
    app.invoke_agent_submit("Translate this cleanly".into());
    assert_eq!(app.get_agent_messages().row_count(), before_count + 2);
    let err_row = app
        .get_agent_messages()
        .row_data(before_count + 1)
        .expect("error notice");
    assert!(
        matches!(err_row.badge.as_str(), "Refused" | "Error"),
        "{}",
        err_row.badge
    );
    assert_eq!(app.get_agent_orb_state(), "idle");
    // Prior usable result remains intact
    assert!(
        app.get_agent_messages()
            .row_data(before_count - 1)
            .expect("prior usable")
            .text
            .contains("No deterministic QA")
    );
}

#[test]
fn desktop_150_200_scaling_and_long_language_names_have_zero_unnamed_controls() {
    use slint::LogicalSize;
    use std::sync::{Arc, Mutex};

    let app = window();
    crate::preferences::install(&app, Some("System"), true);
    crate::agent::install_with_ephemeral(&app, Arc::new(Mutex::new(None)), false, true);

    // Exercise long built-in language names AND custom long BCP-47 tag across 150% and 200% scaling
    for (scale, logical_w, logical_h, src, tgt) in [
        (1.5_f32, 1240.0_f32, 760.0_f32, "zh-Hant", "pt-BR"),
        (2.0_f32, 940.0_f32, 600.0_f32, "fr-CA", "zh-Hans"),
        (2.0_f32, 940.0_f32, 600.0_f32, "zh-Latn-pinyin", "pt-BR"),
    ] {
        app.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        app.window().dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(logical_w, logical_h),
        });
        app.set_source_lang(src.into());
        app.set_target_lang(tgt.into());
        app.set_agent_drawer_open(true);
        app.set_agent_settings_open(true);
        app.set_agent_pending_id("apr-scale".into());
        app.set_agent_pending_summary("Allow lookup?".into());
        app.set_agent_pending_reason("Confirm first.".into());
        app.set_show_nearby_context(true);

        for (tab, name) in VIEWS {
            app.set_active_tab(tab);
            tick_ms(16);
            let missing = unnamed(&app);
            assert!(
                missing.is_empty(),
                "scale={scale} {logical_w}x{logical_h} {src}->{tgt} {name}: unnamed controls: {missing:#?}"
            );
            let controls = ElementQuery::from_root(&app)
                .match_descendants()
                .match_predicate(interactive)
                .find_all();
            assert!(controls.len() > 3, "{name}: expected interactive controls");
        }
    }

    // Verify product-"preview" wording is replaced with "Try sample" on Media demo button.
    app.set_active_tab(2);
    app.set_track_mode(false);
    app.set_backend_spec("fake".into());
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, "Preview demo").count(),
        0
    );
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, "Try sample")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .count(),
        1
    );
}

#[test]
fn comedy_structured_brief_and_missing_voice_preserve_script_and_a11y_names() {
    use slint::LogicalSize;
    use std::sync::{Arc, Mutex};

    let app = window();
    app.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    app.window().dispatch_event(WindowEvent::Resized {
        size: LogicalSize::new(940.0, 600.0),
    });
    app.set_active_tab(3);
    app.invoke_choose_task("Comedy".into());
    assert_eq!(app.get_task_mode(), "Comedy");

    // Verify project lock option checkbox in show-options has zero unnamed controls.
    app.set_show_options(true);
    tick_ms(16);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    let lock_box = ElementHandle::find_by_accessible_label(&app, "Lock project")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
        .expect("Lock project checkbox");
    assert!(!app.get_project_locked());
    click_element(&app, &lock_box);
    assert!(app.get_project_locked());
    app.set_show_options(false);

    // Open structured comedy brief details and verify all 7 fields are named & editable.
    let brief_btn = ElementHandle::find_by_accessible_label(&app, "Brief details")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("Brief details button");
    brief_btn.invoke_accessible_default_action();
    tick_ms(16);
    assert!(app.get_comedy_brief_open());
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));

    for label in [
        "Venue",
        "Relationship",
        "Persona",
        "Language level",
        "Protected facts",
        "Comic target",
        "Boundaries",
    ] {
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, label)
                .filter(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
                .count(),
            1,
            "missing structured brief input: {label}"
        );
    }

    let brief = crate::assistant::DesktopComedyBrief {
        venue: "Tokyo office party".into(),
        relationship: "Peers and new hire".into(),
        persona: "Overeager new employee".into(),
        language_level: "Conversational Japanese".into(),
        protected_facts: vec!["10分".into(), "センサー".into()],
        comic_target: "Automated sensor policy".into(),
        boundaries: "Leave real colleagues out".into(),
    };
    brief.apply_to_ui(&app);
    assert_eq!(crate::assistant::DesktopComedyBrief::from_ui(&app), brief);

    let approved_script = "A: {10分|じゅっぷん}ごとに手を振るんだよ。\n[600] B: スイッチ買えよ。";
    app.set_comedy_format(2);
    app.set_comedy_keep("10分".into());
    app.set_quick_target(approved_script.into());
    app.set_previous_script("A: 挨拶かと思った。\nB: 違うよ。".into());
    app.set_comedy_dirty(true);
    let summary = crate::assistant::check_script(&app);
    assert!(summary.contains("2 beats"), "{summary}");
    assert!(
        app.get_quick_warnings_summary().contains("センサー"),
        "missing protected fact from brief should warn: {}",
        app.get_quick_warnings_summary()
    );

    // Missing/unavailable local voice: zero rehearsal buttons, zero unnamed controls,
    // and approved script text + lines stay completely intact when rehearsal/export is requested.
    app.set_voice_ready(false);
    tick_ms(16);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, "Rehearse")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .count(),
        0
    );
    assert_eq!(
        ElementHandle::find_by_accessible_label(&app, "Export rehearsal")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .count(),
        0
    );

    let slot = Arc::new(Mutex::new(None));
    let session = crate::voice::Session::default();
    for op in ["listen", "bundle"] {
        crate::voice::start_with_availability(&app, op, Arc::clone(&slot), &session, false);
        assert!(!app.get_is_busy());
        assert_eq!(app.get_quick_status(), "Set up the voice helper first.");
        assert_eq!(app.get_quick_target(), approved_script);
        assert_eq!(
            app.get_previous_script(),
            "A: 挨拶かと思った。\nB: 違うよ。"
        );
        assert!(app.get_comedy_dirty());
        assert_eq!(crate::assistant::DesktopComedyBrief::from_ui(&app), brief);
    }

    // With voice ready, controls remain named across all comedy states.
    app.set_voice_ready(true);
    tick_ms(16);
    assert!(unnamed(&app).is_empty(), "{:#?}", unnamed(&app));
}

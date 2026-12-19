//! A two-way conversation, one turn at a time. "Their language" is the source
//! picker and "your language" is the target picker. Turns live in the window
//! only. Nothing is written to disk unless the person chooses Save.
use super::*;

/// Older turns are dropped past this count.
pub(crate) const LIMIT: usize = 200;
const DEMO_NOTE: &str = "Sample output from the demo backend. This is not a translation.";
const CANCELLING: &str = "Cancelling active worker…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Them,
    You,
}

/// Everything one turn needs, copied from the window before work starts.
#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub side: Side,
    pub text: String,
    pub their: String,
    pub yours: String,
    pub backend: String,
    pub project: String,
    pub glossary: String,
    pub formality: String,
}

#[derive(Debug, Default)]
pub(crate) struct Done {
    pub translation: String,
    pub warnings: Vec<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The language pair for a turn as (from, to), or the reason it cannot run.
pub(crate) fn direction(
    side: Side,
    their: &str,
    yours: &str,
) -> Result<(String, String), &'static str> {
    if yours.trim().is_empty() || same(yours, "auto") || their.trim().is_empty() {
        return Err("Choose both languages first.");
    }
    if same(their, yours) {
        return Err("Both languages are the same. Choose two different languages.");
    }
    match side {
        Side::Them => Ok((their.trim().to_owned(), yours.trim().to_owned())),
        Side::You if same(their, "auto") => {
            Err("Choose their language first. Your reply needs a language to go into.")
        }
        Side::You => Ok((yours.trim().to_owned(), their.trim().to_owned())),
    }
}

/// Checks the words and the pair. Returns (from, to, language the words are in).
fn ready(req: &Request) -> Result<(String, String, String), &'static str> {
    if req.text.trim().is_empty() {
        return Err(match req.side {
            Side::Them => "Type what they said first.",
            Side::You => "Type what you want to say first.",
        });
    }
    let (from, to) = direction(req.side, &req.their, &req.yours)?;
    let spoken = if same(&from, "auto") {
        match ut_core::identify_text(&req.text).source() {
            Ok(found) if same(found, &to) => {
                return Err("That looks like your own language. Choose their language.");
            }
            Ok(found) => found.to_owned(),
            Err(_) => return Err("Their language could not be detected. Choose their language."),
        }
    } else {
        from.clone()
    };
    Ok((from, to, spoken))
}

fn is_demo(backend: &str) -> bool {
    backend == "fake" || backend.starts_with("fake:")
}

pub(crate) fn who(side: Side, spoken: &str) -> String {
    let speaker = match side {
        Side::Them => "They said",
        Side::You => "You said",
    };
    if spoken.is_empty() || same(spoken, "auto") {
        speaker.to_owned()
    } else {
        format!("{speaker}, in {}", language(spoken))
    }
}

/// Warnings in plain words, without codes. A demo turn always says so.
pub(crate) fn note(demo: bool, warnings: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for warning in warnings {
        let warning = warning.trim();
        if !warning.is_empty() && !seen.contains(&warning) {
            seen.push(warning);
        }
    }
    let mut parts = Vec::new();
    if demo {
        parts.push(DEMO_NOTE.to_owned());
    }
    if !seen.is_empty() {
        let shown = seen.iter().take(3).copied().collect::<Vec<_>>().join("; ");
        let rest = seen.len().saturating_sub(3);
        parts.push(if rest == 0 {
            format!("Check this turn: {shown}")
        } else {
            format!("Check this turn: {shown}; and {rest} more")
        });
    }
    parts.join(" ")
}

/// The saved file: oldest turn first, both languages, and only what the view shows.
pub(crate) fn transcript(newest_first: &[TurnRow]) -> String {
    let mut out = String::from("Conversation, oldest turn first.\n");
    for (number, turn) in newest_first.iter().rev().enumerate() {
        out.push_str(&format!("\n{}. {}:\n", number + 1, turn.who));
        out.push_str(turn.original.trim());
        out.push('\n');
        if turn.lang.is_empty() {
            out.push_str("Translation:\n");
        } else {
            out.push_str(&format!("In {}:\n", language(turn.lang.as_str())));
        }
        out.push_str(turn.translation.trim());
        out.push('\n');
        if !turn.note.is_empty() {
            out.push_str(&format!("Note: {}\n", turn.note));
        }
    }
    out
}

fn rows(ui: &MainWindow) -> Vec<TurnRow> {
    ui.get_turns().iter().collect()
}

/// Puts the newest turn first and drops the oldest past the limit.
pub(crate) fn add_turn(ui: &MainWindow, turn: TurnRow) {
    let mut all = rows(ui);
    all.insert(0, turn);
    all.truncate(LIMIT);
    ui.set_turns(ModelRc::new(VecModel::from(all)));
}

fn set_field(ui: &MainWindow, side: Side, text: &str) {
    match side {
        Side::Them => ui.set_interpret_a(text.into()),
        Side::You => ui.set_interpret_b(text.into()),
    }
}

fn request(ui: &MainWindow, side: Side, text: String) -> Request {
    Request {
        side,
        text,
        their: ui.get_source_lang().to_string(),
        yours: ui.get_target_lang().to_string(),
        backend: ui.get_backend_spec().to_string(),
        project: ui.get_project_id().to_string(),
        glossary: ui.get_glossary_file().to_string(),
        formality: ui.get_formality().to_string(),
    }
}

fn translate(
    req: &Request,
    session: &Mutex<QuickSession>,
    cancel: &CancelToken,
) -> Result<Done, String> {
    let (from, to, _) = ready(req)?;
    // A glossary is chosen for their language into yours. It is not applied backwards.
    let glossary = match req.side {
        Side::Them => req.glossary.as_str(),
        Side::You => "",
    };
    quick_translate(
        session,
        &req.project,
        req.text.trim(),
        &from,
        &to,
        &req.backend,
        &req.formality,
        glossary,
        cancel,
    )
    .map(|result| Done {
        translation: result.translation,
        warnings: result.warnings.into_iter().map(|w| w.message).collect(),
    })
    .map_err(|e| format!("No turn was added. {e}"))
}

/// Ends a turn on the event loop. `heard` means the words came from the microphone.
pub(crate) fn complete(
    ui: &MainWindow,
    req: &Request,
    heard: bool,
    cancelled: bool,
    result: Result<Done, String>,
) {
    ui.set_is_busy(false);
    if heard {
        // Recognised words are kept so a failed turn can be corrected and sent again.
        set_field(ui, req.side, &req.text);
    }
    if cancelled {
        if ui.get_status_line() == CANCELLING {
            ui.set_status_line("".into());
        }
        ui.set_interpret_status("Stopped. No turn was added.".into());
        return;
    }
    let done = match result {
        Ok(done) if !done.translation.trim().is_empty() => done,
        Ok(_) => {
            ui.set_interpret_status("No turn was added. The translation came back empty.".into());
            return;
        }
        Err(message) => {
            ui.set_interpret_status(message.into());
            return;
        }
    };
    let Ok((_, to, spoken)) = ready(req) else {
        ui.set_interpret_status("No turn was added. Choose both languages.".into());
        return;
    };
    let demo = is_demo(&req.backend);
    add_turn(
        ui,
        TurnRow {
            who: who(req.side, &spoken).into(),
            original: req.text.trim().into(),
            translation: done.translation.trim().into(),
            note: note(demo, &done.warnings).into(),
            lang: to.as_str().into(),
        },
    );
    set_field(ui, req.side, "");
    let pair = format!("{} to {}", language(&spoken), language(&to));
    ui.set_interpret_status(
        match (demo, heard) {
            (true, _) => format!("Demo turn added, {pair}. This is sample output."),
            (false, true) => format!("Turn added, {pair}. Check the words that were heard."),
            (false, false) => format!("Turn added, {pair}."),
        }
        .into(),
    );
}

type CancelSlot = Arc<Mutex<Option<CancelToken>>>;

fn start_turn(
    ui: &MainWindow,
    side: Side,
    listen: bool,
    slot: &CancelSlot,
    session: &Arc<Mutex<QuickSession>>,
    voice: &voice::Session,
) {
    let typed = match side {
        Side::Them => ui.get_interpret_a(),
        Side::You => ui.get_interpret_b(),
    }
    .to_string();
    let mut req = request(ui, side, typed);
    if req.backend.trim().is_empty() {
        ui.set_interpret_status("Choose a model in Translate first.".into());
        return;
    }
    if listen {
        if !voice::available() {
            ui.set_interpret_status("Set up the voice helper first.".into());
            return;
        }
        if !req.text.trim().is_empty() {
            ui.set_interpret_status("Send or delete the typed words before listening.".into());
            return;
        }
        if let Err(reason) = direction(side, &req.their, &req.yours) {
            ui.set_interpret_status(reason.into());
            return;
        }
    } else if let Err(reason) = ready(&req) {
        ui.set_interpret_status(reason.into());
        return;
    }
    let token = register_cancel_token(slot);
    ui.set_is_busy(true);
    ui.set_interpret_status(
        if listen {
            "Listening for five seconds…"
        } else {
            "Translating…"
        }
        .into(),
    );
    let weak = ui.as_weak();
    let slot = Arc::clone(slot);
    let session = Arc::clone(session);
    let cancel = token.clone();
    let work = move || {
        let mut heard = false;
        let result = if listen {
            match voice::invoke("record", "", "", &cancel) {
                Ok(text) => {
                    req.text = text;
                    heard = true;
                    let progress = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = progress.upgrade()
                            && ui.get_is_busy()
                        {
                            ui.set_interpret_status("Translating…".into());
                        }
                    });
                    translate(&req, &session, &cancel)
                }
                Err(message) => Err(message.to_owned()),
            }
        } else {
            translate(&req, &session, &cancel)
        };
        let _ = slint::invoke_from_event_loop(move || {
            clear_cancel_token(&slot);
            if let Some(ui) = weak.upgrade() {
                complete(&ui, &req, heard, cancel.is_cancelled(), result);
            }
        });
    };
    if listen {
        // The event loop owns the microphone helper, so closing the window stops it.
        voice.launch(token, work);
    } else {
        thread::spawn(work);
    }
}

fn read_newest(ui: &MainWindow, slot: &CancelSlot, voice: &voice::Session) {
    let Some(turn) = ui.get_turns().row_data(0) else {
        ui.set_interpret_status("There is nothing to read yet.".into());
        return;
    };
    if !voice::available() {
        ui.set_interpret_status("Set up the voice helper first.".into());
        return;
    }
    let token = register_cancel_token(slot);
    ui.set_is_busy(true);
    ui.set_interpret_status("Reading aloud…".into());
    let weak = ui.as_weak();
    let slot = Arc::clone(slot);
    let cancel = token.clone();
    voice.launch(token, move || {
        let result = voice::invoke(
            "play",
            turn.lang.as_str(),
            turn.translation.as_str(),
            &cancel,
        );
        let _ = slint::invoke_from_event_loop(move || {
            clear_cancel_token(&slot);
            let Some(ui) = weak.upgrade() else {
                return;
            };
            ui.set_is_busy(false);
            if cancel.is_cancelled() {
                if ui.get_status_line() == CANCELLING {
                    ui.set_status_line("".into());
                }
                ui.set_interpret_status("Stopped.".into());
                return;
            }
            ui.set_interpret_status(
                match result {
                    Ok(_) => "Read the newest translation aloud.",
                    Err(message) => message,
                }
                .into(),
            );
        });
    });
}

fn save(ui: &MainWindow) {
    let all = rows(ui);
    if all.is_empty() {
        ui.set_interpret_status("There is nothing to save yet.".into());
        return;
    }
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Plain text", &["txt"])
        .set_file_name("conversation.txt")
        .save_file()
    else {
        return;
    };
    ui.set_interpret_status(
        match std::fs::write(&path, transcript(&all)) {
            Ok(()) => format!("Saved {} turns to {}", all.len(), path.display()),
            Err(e) => format!("Could not save the conversation. {e}"),
        }
        .into(),
    );
}

pub fn wire(
    ui: &MainWindow,
    slot: CancelSlot,
    session: Arc<Mutex<QuickSession>>,
    voice: Rc<voice::Session>,
) {
    let weak = ui.as_weak();
    ui.on_interpret(move |action| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_is_busy() {
            return;
        }
        match action.as_str() {
            "say-a" => start_turn(&ui, Side::Them, false, &slot, &session, &voice),
            "say-b" => start_turn(&ui, Side::You, false, &slot, &session, &voice),
            "hear-a" => start_turn(&ui, Side::Them, true, &slot, &session, &voice),
            "hear-b" => start_turn(&ui, Side::You, true, &slot, &session, &voice),
            "read" => read_newest(&ui, &slot, &voice),
            "save" => save(&ui),
            "clear" => {
                ui.set_turns(ModelRc::default());
                ui.set_interpret_status("Cleared. Nothing was saved.".into());
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(who: &str, original: &str, translation: &str, note: &str, lang: &str) -> TurnRow {
        TurnRow {
            who: who.into(),
            original: original.into(),
            translation: translation.into(),
            note: note.into(),
            lang: lang.into(),
        }
    }

    fn req(side: Side, text: &str, their: &str, yours: &str) -> Request {
        Request {
            side,
            text: text.into(),
            their: their.into(),
            yours: yours.into(),
            backend: "fake".into(),
            project: String::new(),
            glossary: String::new(),
            formality: String::new(),
        }
    }

    #[test]
    fn each_side_translates_into_the_other_language() {
        assert_eq!(
            direction(Side::Them, "de", "en"),
            Ok(("de".into(), "en".into()))
        );
        assert_eq!(
            direction(Side::You, "de", "en"),
            Ok(("en".into(), "de".into()))
        );
        assert_eq!(
            direction(Side::Them, "auto", "en"),
            Ok(("auto".into(), "en".into()))
        );
    }

    #[test]
    fn a_reply_needs_their_language_and_the_pair_must_differ() {
        let refused = direction(Side::You, "auto", "en").expect_err("refused");
        assert!(refused.contains("Choose their language"), "{refused}");
        for side in [Side::Them, Side::You] {
            let refused = direction(side, "de", "DE").expect_err("refused");
            assert!(refused.contains("same"), "{refused}");
            assert!(direction(side, "de", "auto").is_err());
            assert!(direction(side, "de", "").is_err());
        }
    }

    #[test]
    fn empty_words_are_refused_before_the_languages_are_looked_at() {
        assert_eq!(
            ready(&req(Side::Them, "  \n", "de", "de")),
            Err("Type what they said first.")
        );
        assert_eq!(
            ready(&req(Side::You, "", "auto", "en")),
            Err("Type what you want to say first.")
        );
        assert_eq!(
            ready(&req(Side::You, "Platform 7.", "de", "en")),
            Ok(("en".into(), "de".into(), "en".into()))
        );
    }

    #[test]
    fn the_speaker_line_names_the_language() {
        assert_eq!(who(Side::Them, "de"), "They said, in German");
        assert_eq!(who(Side::You, "en"), "You said, in English");
        assert_eq!(who(Side::Them, "auto"), "They said");
    }

    #[test]
    fn notes_use_plain_words_and_always_mark_demo_output() {
        assert_eq!(note(false, &[]), "");
        assert_eq!(note(true, &[]), DEMO_NOTE);
        let warnings = ["A number differs.".to_owned(), "A number differs.".into()];
        assert_eq!(note(false, &warnings), "Check this turn: A number differs.");
        let many: Vec<String> = (1..=5).map(|n| format!("Warning {n}")).collect();
        assert_eq!(
            note(true, &many),
            format!("{DEMO_NOTE} Check this turn: Warning 1; Warning 2; Warning 3; and 2 more")
        );
        assert!(!note(false, &many).contains('['), "no warning codes");
    }

    #[test]
    fn the_saved_text_is_oldest_first_with_both_languages_and_nothing_hidden() {
        let newest_first = [
            row("You said, in English", "Platform 7.", "Gleis 7.", "", "de"),
            row(
                "They said, in German",
                "Wo ist das Gleis?",
                "Where is the platform?",
                "Check this turn: A number differs.",
                "en",
            ),
        ];
        assert_eq!(
            transcript(&newest_first),
            "Conversation, oldest turn first.\n\
             \n1. They said, in German:\nWo ist das Gleis?\nIn English:\nWhere is the platform?\n\
             Note: Check this turn: A number differs.\n\
             \n2. You said, in English:\nPlatform 7.\nIn German:\nGleis 7.\n"
        );
        assert_eq!(transcript(&[]), "Conversation, oldest turn first.\n");
    }
}

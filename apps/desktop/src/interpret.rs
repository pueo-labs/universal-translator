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
    pub session_terms: Vec<String>,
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
    // The list is newest first. Keep a pending correction attached to its
    // original row when another speaker submits a turn.
    let editing = ui.get_interpret_edit_index();
    if editing >= 0 {
        if (editing as usize) < all.len().min(LIMIT - 1) {
            ui.set_interpret_edit_index(editing + 1);
        } else {
            ui.set_interpret_edit_index(-1);
            ui.set_interpret_edit_text("".into());
        }
    }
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

/// Parse comma/semicolon/newline-separated session-only names/terms (kept strictly in memory).
pub(crate) fn parse_session_terms(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in raw.split([',', ';', '、', '\n']) {
        let trimmed = piece.trim();
        if !trimmed.is_empty()
            && trimmed.len() <= 128
            && !trimmed.chars().any(char::is_control)
            && !out.iter().any(|existing: &String| existing == trimmed)
        {
            out.push(trimmed.to_string());
            if out.len() >= 32 {
                break;
            }
        }
    }
    out
}

// Terms are written in the order of the two pickers. Orient them before
// building either the prompt or glossary, including corrections after a swap.
fn reverse_pair(term: &str) -> String {
    for sep in ["->", "="] {
        if let Some((left, right)) = term.split_once(sep)
            && !left.trim().is_empty()
            && !right.trim().is_empty()
        {
            return format!("{}{}{}", right.trim(), sep, left.trim());
        }
    }
    term.to_owned()
}

fn terms_for(ui: &MainWindow, side: Side, their: &str, yours: &str) -> Vec<String> {
    let left = ui.get_source_lang();
    let right = ui.get_target_lang();
    let matches_left = |lang: &str| same(&left, lang) || same(&left, "auto");
    let reverse = if matches_left(their) && same(&right, yours) {
        side == Side::You
    } else if matches_left(yours) && same(&right, their) {
        side == Side::Them
    } else {
        // A correction may belong to an older, unrelated language pair.
        return Vec::new();
    };
    let mut terms = parse_session_terms(ui.get_interpret_session_terms().as_str());
    if reverse {
        for term in &mut terms {
            *term = reverse_pair(term);
        }
    }
    terms
}

/// Build prompt notes and optional ephemeral in-memory glossary (never persisted to project TM).
pub(crate) fn session_terms_prompt_payload(
    terms: &[String],
    from: &str,
    to: &str,
) -> (Vec<String>, Option<ut_core::Glossary>) {
    if terms.is_empty() {
        return (Vec::new(), None);
    }
    let mut notes = vec![format!(
        "Session-only names and terms (in-memory only, never save): {}",
        terms.join(", ")
    )];
    let mut pairs = Vec::new();
    for term in terms {
        if let Some((src, tgt)) = term.split_once("->").or_else(|| term.split_once('=')) {
            let src = src.trim();
            let tgt = tgt.trim();
            if !src.is_empty() && !tgt.is_empty() {
                pairs.push(format!("{src}\t{tgt}"));
                notes.push(format!("Use '{tgt}' for '{src}' in this session."));
            }
        }
    }
    let glossary = (!pairs.is_empty())
        .then(|| ut_core::Glossary::from_delimited("session-terms", &pairs.join("\n"), from, to));
    (notes, glossary)
}

fn lang_code_from_who(who: &str) -> Option<String> {
    let label = who
        .strip_prefix("They said, in ")
        .or_else(|| who.strip_prefix("You said, in "))?;
    ut_core::languages::LANGUAGES
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(label.trim()))
        .map(|(code, _)| (*code).to_string())
}

/// Swap `Their language <-> Your language` while preserving target-language sanity
/// (`target_lang` never becomes `"auto"` or identical to `source_lang`).
pub(crate) fn swap_speakers(ui: &MainWindow) -> Result<(), &'static str> {
    let their = ui.get_source_lang().to_string();
    let yours = ui.get_target_lang().to_string();
    if same(&yours, "auto") || yours.trim().is_empty() {
        return Err("Choose your language first.");
    }
    let next_yours = if same(&their, "auto") || their.trim().is_empty() {
        let draft = ui.get_interpret_a().to_string();
        let identified = (!draft.trim().is_empty())
            .then(|| {
                ut_core::identify_text(&draft)
                    .source()
                    .ok()
                    .map(str::to_owned)
            })
            .flatten()
            .or_else(|| {
                rows(ui)
                    .into_iter()
                    .filter(|r| r.who.starts_with("They said, in "))
                    .find_map(|r| lang_code_from_who(r.who.as_str()))
            });
        let Some(resolved) = identified.filter(|lang| !same(lang, &yours) && !same(lang, "auto"))
        else {
            return Err("Choose their language first. Your reply needs a language to go into.");
        };
        resolved
    } else {
        if same(&their, &yours) {
            return Err("Both languages are the same. Choose two different languages.");
        }
        their
    };
    let terms = ui.get_interpret_session_terms();
    let flipped = terms
        .split_inclusive([',', ';', '、', '\n'])
        .map(|part| {
            let term = part.trim_end_matches([',', ';', '、', '\n']);
            let suffix = &part[term.len()..];
            format!("{}{suffix}", reverse_pair(term))
        })
        .collect::<String>();
    ui.set_interpret_session_terms(flipped.into());
    ui.set_source_lang(yours.into());
    ui.set_target_lang(next_yours.into());
    let draft_a = ui.get_interpret_a();
    let draft_b = ui.get_interpret_b();
    ui.set_interpret_a(draft_b);
    ui.set_interpret_b(draft_a);
    Ok(())
}

/// Derive `(side, their_lang, yours_lang)` for an existing turn so inline correction
/// keeps the original speaker's direction and target language even after swaps.
pub(crate) fn turn_request_pair(
    turn: &TurnRow,
    current_their: &str,
    current_yours: &str,
) -> Result<(Side, String, String), &'static str> {
    let side = if turn.who.starts_with("You said") {
        Side::You
    } else {
        Side::Them
    };
    let turn_target = turn.lang.trim();
    match side {
        Side::Them => {
            let yours = if !turn_target.is_empty() && !same(turn_target, "auto") {
                turn_target.to_owned()
            } else {
                direction(Side::Them, current_their, current_yours)?.1
            };
            let their = lang_code_from_who(turn.who.as_str())
                .filter(|code| !same(code, &yours))
                .or_else(|| {
                    (!current_their.trim().is_empty() && !same(current_their, &yours))
                        .then(|| current_their.trim().to_owned())
                })
                .unwrap_or_else(|| "auto".into());
            direction(Side::Them, &their, &yours)?;
            Ok((Side::Them, their, yours))
        }
        Side::You => {
            let their = if !turn_target.is_empty() && !same(turn_target, "auto") {
                turn_target.to_owned()
            } else {
                direction(Side::You, current_their, current_yours)?.1
            };
            let yours = lang_code_from_who(turn.who.as_str())
                .filter(|code| !same(code, &their) && !same(code, "auto"))
                .or_else(|| {
                    (!current_yours.trim().is_empty()
                        && !same(current_yours, &their)
                        && !same(current_yours, "auto"))
                    .then(|| current_yours.trim().to_owned())
                })
                .or_else(|| {
                    (!current_their.trim().is_empty()
                        && !same(current_their, &their)
                        && !same(current_their, "auto"))
                    .then(|| current_their.trim().to_owned())
                })
                .ok_or("Choose both languages first.")?;
            direction(Side::You, &their, &yours)?;
            Ok((Side::You, their, yours))
        }
    }
}

fn request(ui: &MainWindow, side: Side, text: String) -> Request {
    let their = ui.get_source_lang().to_string();
    let yours = ui.get_target_lang().to_string();
    Request {
        side,
        text,
        session_terms: terms_for(ui, side, &their, &yours),
        their,
        yours,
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
    let (notes, session_glossary) = session_terms_prompt_payload(&req.session_terms, &from, &to);
    quick_translate_with_notes(
        session,
        &req.project,
        req.text.trim(),
        &from,
        &to,
        &req.backend,
        &req.formality,
        glossary,
        session_glossary.as_ref(),
        &notes,
        cancel,
    )
    .map(|result| Done {
        translation: result.translation,
        warnings: result.warnings.into_iter().map(|w| w.message).collect(),
    })
    .map_err(|e| format!("No turn was added. {e}"))
}

/// Update and re-translate ONLY the selected turn `index`, leaving unrelated turns intact.
#[cfg(test)]
pub(crate) fn correct_turn(
    ui: &MainWindow,
    index: usize,
    corrected_text: &str,
    _session: &Mutex<QuickSession>,
    cancel: &CancelToken,
) -> Result<(), String> {
    let req = prepare_turn_correction(ui, index, corrected_text)?;
    let result = if cancel.is_cancelled() {
        Err("Stopped. Turn correction cancelled.".into())
    } else {
        tests::translate_in_process(&req).map(|(done, _prompt)| done)
    };
    apply_turn_correction(ui, index, &req, cancel.is_cancelled(), result)
}

fn prepare_turn_correction(
    ui: &MainWindow,
    index: usize,
    corrected_text: &str,
) -> Result<Request, String> {
    let all = rows(ui);
    let Some(turn) = all.get(index) else {
        return Err("Choose an existing turn to correct.".into());
    };
    let trimmed = corrected_text.trim();
    if trimmed.is_empty() {
        return Err("Enter the corrected words first.".into());
    }
    if trimmed == turn.original.trim() {
        return Err("Change the words before updating this turn.".into());
    }
    let backend = ui.get_backend_spec().to_string();
    if backend.trim().is_empty() {
        return Err("Choose a model in Translate first.".into());
    }
    let (side, their, yours) = turn_request_pair(
        turn,
        ui.get_source_lang().as_str(),
        ui.get_target_lang().as_str(),
    )
    .map_err(str::to_owned)?;
    let req = Request {
        side,
        text: trimmed.to_owned(),
        session_terms: terms_for(ui, side, &their, &yours),
        their,
        yours,
        backend,
        project: ui.get_project_id().to_string(),
        glossary: ui.get_glossary_file().to_string(),
        formality: ui.get_formality().to_string(),
    };
    ready(&req).map_err(str::to_owned)?;
    Ok(req)
}

fn apply_turn_correction(
    ui: &MainWindow,
    index: usize,
    req: &Request,
    cancelled: bool,
    result: Result<Done, String>,
) -> Result<(), String> {
    if cancelled {
        if ui.get_status_line() == CANCELLING {
            ui.set_status_line("".into());
        }
        let msg = "Stopped. Turn correction cancelled.";
        ui.set_interpret_status(msg.into());
        return Err(msg.into());
    }
    let done = match result {
        Ok(done) if !done.translation.trim().is_empty() => done,
        Ok(_) => {
            let msg = "Turn unchanged. The translation came back empty.";
            ui.set_interpret_status(msg.into());
            return Err(msg.into());
        }
        Err(err) => {
            let msg = err.replace("No turn was added.", "Turn unchanged.");
            ui.set_interpret_status(msg.clone().into());
            return Err(msg);
        }
    };
    let (_, to, spoken) = ready(req).map_err(str::to_owned)?;
    let mut all = rows(ui);
    let Some(slot) = all.get_mut(index) else {
        return Err("That turn is no longer present.".into());
    };
    let demo = is_demo(&req.backend);
    *slot = TurnRow {
        who: who(req.side, &spoken).into(),
        original: req.text.trim().into(),
        translation: done.translation.trim().into(),
        note: format!("Corrected. {}", note(demo, &done.warnings))
            .trim_end()
            .into(),
        lang: to.as_str().into(),
    };
    ui.set_turns(ModelRc::new(VecModel::from(all)));
    ui.set_interpret_edit_index(-1);
    ui.set_interpret_edit_text("".into());
    let pair = format!("{} to {}", language(&spoken), language(&to));
    ui.set_interpret_status(format!("Updated turn {}, {pair}.", index + 1).into());
    Ok(())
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
    if listen {
        // The event loop owns the microphone helper, so closing the window stops it.
        voice.launch_guarded(token, move |guard, start_ms| {
            let mut heard = false;
            let result = match voice::invoke_guarded("record", "", "", &cancel, &guard, start_ms) {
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
            };
            let _ = slint::invoke_from_event_loop(move || {
                clear_cancel_token(&slot);
                if let Some(ui) = weak.upgrade() {
                    complete(&ui, &req, heard, cancel.is_cancelled(), result);
                }
            });
        });
    } else {
        thread::spawn(move || {
            let result = translate(&req, &session, &cancel);
            let _ = slint::invoke_from_event_loop(move || {
                clear_cancel_token(&slot);
                if let Some(ui) = weak.upgrade() {
                    complete(&ui, &req, false, cancel.is_cancelled(), result);
                }
            });
        });
    }
}

fn start_correct_turn(
    ui: &MainWindow,
    index: i32,
    corrected_text: &str,
    slot: &CancelSlot,
    session: &Arc<Mutex<QuickSession>>,
) {
    let Ok(idx) = usize::try_from(index) else {
        ui.set_interpret_status("Choose an existing turn to correct.".into());
        return;
    };
    let req = match prepare_turn_correction(ui, idx, corrected_text) {
        Ok(req) => req,
        Err(msg) => {
            ui.set_interpret_status(msg.into());
            return;
        }
    };
    let token = register_cancel_token(slot);
    ui.set_is_busy(true);
    ui.set_interpret_status(format!("Updating turn {}…", idx + 1).into());
    let weak = ui.as_weak();
    let slot = Arc::clone(slot);
    let session = Arc::clone(session);
    let cancel = token.clone();
    thread::spawn(move || {
        let result = translate(&req, &session, &cancel);
        let _ = slint::invoke_from_event_loop(move || {
            clear_cancel_token(&slot);
            if let Some(ui) = weak.upgrade() {
                ui.set_is_busy(false);
                let _ = apply_turn_correction(&ui, idx, &req, cancel.is_cancelled(), result);
            }
        });
    });
}

fn read_turn(ui: &MainWindow, index: usize, slot: &CancelSlot, voice: &voice::Session) {
    let Some(turn) = ui.get_turns().row_data(index) else {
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
    voice.launch_guarded(token, move |guard, start_ms| {
        let result = voice::invoke_guarded(
            "play",
            turn.lang.as_str(),
            turn.translation.as_str(),
            &cancel,
            &guard,
            start_ms,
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
                    Ok(_) => "Read the translation aloud.",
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
    let slot_turn = Arc::clone(&slot);
    let session_turn = Arc::clone(&session);
    let replay_voice = Rc::clone(&voice);
    let replay_slot = Arc::clone(&slot);
    let replay_ui = ui.as_weak();
    ui.on_repeat_interpret_turn(move |index| {
        if let Some(ui) = replay_ui.upgrade()
            && !ui.get_is_busy()
            && let Ok(index) = usize::try_from(index)
        {
            read_turn(&ui, index, &replay_slot, &replay_voice);
        }
    });
    ui.on_interpret(move |action| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_is_busy() {
            return;
        }
        match action.as_str() {
            "say-a" => start_turn(&ui, Side::Them, false, &slot_turn, &session_turn, &voice),
            "say-b" => start_turn(&ui, Side::You, false, &slot_turn, &session_turn, &voice),
            "hear-a" => start_turn(&ui, Side::Them, true, &slot_turn, &session_turn, &voice),
            "hear-b" => start_turn(&ui, Side::You, true, &slot_turn, &session_turn, &voice),
            "read" => read_turn(&ui, 0, &slot_turn, &voice),
            "swap" => match swap_speakers(&ui) {
                Ok(()) => ui.set_interpret_status("Swapped speakers and languages.".into()),
                Err(msg) => ui.set_interpret_status(msg.into()),
            },
            "save" => save(&ui),
            "end" if ui.get_confirm_end_session() => {
                ui.set_confirm_end_session(false);
                ui.set_turns(ModelRc::default());
                ui.set_interpret_edit_index(-1);
                ui.set_interpret_edit_text("".into());
                ui.set_interpret_session_terms("".into());
                ui.set_interpret_a("".into());
                ui.set_interpret_b("".into());
                ui.set_interpret_status(
                    "Session ended. Turns, drafts and session terms cleared.".into(),
                );
            }
            "clear" => {
                ui.set_turns(ModelRc::default());
                ui.set_interpret_edit_index(-1);
                ui.set_interpret_edit_text("".into());
                ui.set_interpret_status("Cleared. Nothing was saved.".into());
            }
            _ => {}
        }
    });
    let weak = ui.as_weak();
    ui.on_correct_interpret_turn(move |index, corrected_text| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_is_busy() {
            return;
        }
        start_correct_turn(&ui, index, corrected_text.as_str(), &slot, &session);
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
            session_terms: Vec::new(),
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

    pub(super) fn translate_in_process(req: &Request) -> Result<(Done, String), String> {
        use ut_core::prompt::{PromptBuilder, PromptConfig, TranslationRequest};
        use ut_worker::{FakeBackend, WorkerBackend};

        let (from, to, _) = ready(req).map_err(str::to_owned)?;
        let (notes, session_glossary) =
            session_terms_prompt_payload(&req.session_terms, &from, &to);
        let matched_terms = session_glossary
            .as_ref()
            .map(|g| g.match_source(req.text.trim(), &from, &to))
            .unwrap_or_default();
        let treq = TranslationRequest {
            job_id: ut_core::JobId::new(),
            segment_id: "interpret:test".into(),
            source_lang: from,
            target_lang: to.clone(),
            source_wire: req.text.trim().to_string(),
            matched_terms,
            style: StyleProfile::default_for(&to),
            past_context: Vec::new(),
            fuzzy_examples: Vec::new(),
            retry_feedback: None,
            section_heading: None,
            next_source: None,
            translator_notes: notes,
        };
        let cfg = PromptConfig::default();
        let (prompt, _, _) = PromptBuilder::build(&treq, &cfg);
        let (translation, _) = FakeBackend::new("fake")
            .translate(&treq, &cfg)
            .map_err(|e| format!("No turn was added. {e}"))?;
        Ok((
            Done {
                translation,
                warnings: Vec::new(),
            },
            prompt,
        ))
    }

    #[test]
    fn session_terms_flow_into_prompt_payload_without_writing_project_tm() {
        let parsed = parse_session_terms("  Alina , Platform 4=Gleis 4 ; Alina , Koro-Synth  ");
        assert_eq!(parsed, vec!["Alina", "Platform 4=Gleis 4", "Koro-Synth"]);

        let (notes, session_glossary) = session_terms_prompt_payload(&parsed, "en", "de");
        assert!(notes.iter().any(|n| n.contains("Alina")));
        assert!(notes.iter().any(|n| n.contains("Gleis 4")));
        let gloss = session_glossary.expect("in-memory session glossary");
        assert_eq!(
            gloss.match_source("Platform 4", "en", "de").len(),
            1,
            "session term pair should match in-memory only"
        );

        let dir = std::env::temp_dir().join(format!("ut-interpret-tm-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("interpret-session.utdb");
        let mut store = UtStore::open(&db_path).expect("open store");
        let style = StyleProfile::default_for("de");
        store
            .ensure_project("rail-session", "Rail", "en", "de", &style)
            .expect("project");

        let mut req = req(Side::Them, "Meet Alina at Platform 4.", "en", "de");
        req.project = "rail-session".into();
        req.session_terms = parsed;
        let (done, prompt) = translate_in_process(&req).expect("fake translation");
        assert!(prompt.contains("Alina"));
        assert!(prompt.contains("Gleis 4"));
        assert!(prompt.contains("Koro-Synth"));
        assert!(done.translation.contains("Alina"));
        assert!(
            store
                .list_project_tm("rail-session")
                .expect("list tm")
                .is_empty(),
            "session-only terms must NEVER be written to project TM"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pairs_follow_replies_swaps_and_older_corrections() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().expect("window");
        ui.set_source_lang("en".into());
        ui.set_target_lang("de".into());
        ui.set_interpret_session_terms("ticket=Karte, Mara; platform->Gleis".into());
        let terms = terms_for(&ui, Side::You, "en", "de");
        assert_eq!(terms, ["Karte=ticket", "Mara", "Gleis->platform"]);
        let (notes, glossary) = session_terms_prompt_payload(&terms, "de", "en");
        assert!(notes.iter().any(|s| s.contains("Use 'ticket' for 'Karte'")));
        assert_eq!(
            glossary
                .expect("glossary")
                .match_source("Karte", "de", "en")
                .len(),
            1
        );
        swap_speakers(&ui).expect("swap");
        assert_eq!(terms_for(&ui, Side::Them, "de", "en"), terms);
        assert_eq!(terms_for(&ui, Side::Them, "en", "de")[0], "ticket=Karte");
        assert!(terms_for(&ui, Side::Them, "fr", "it").is_empty());
        swap_speakers(&ui).expect("swap back");
        assert_eq!(terms_for(&ui, Side::You, "en", "de"), terms);
    }

    #[test]
    fn speaker_swaps_and_per_turn_correction_preserve_target_sanity_and_unrelated_turns() {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let ui = MainWindow::new().expect("window");
        ui.set_backend_spec("fake".into());
        ui.set_source_lang("auto".into());
        ui.set_target_lang("en".into());
        ui.set_interpret_a("".into());
        ui.set_interpret_b("Hello".into());

        // Swapping while `their` is unresolved `auto` must refuse rather than setting `target_lang = auto`.
        let err = swap_speakers(&ui).expect_err("must refuse unresolved auto target");
        assert!(err.contains("Choose their language"), "{err}");
        assert_eq!(ui.get_target_lang(), "en");

        // Add two alternating turns (older Them de->en, newer You en->de) after setting explicit pair.
        ui.set_source_lang("de".into());
        ui.set_target_lang("en".into());
        let req_them = req(Side::Them, "Wo ist das Gleis?", "de", "en");
        complete(
            &ui,
            &req_them,
            false,
            false,
            Ok(Done {
                translation: "Where is the platform?".into(),
                warnings: vec![],
            }),
        );
        ui.set_interpret_edit_index(0);
        ui.set_interpret_edit_text("Wo ist Alina jetzt?".into());
        let req_you = req(Side::You, "Platform 7.", "de", "en");
        complete(
            &ui,
            &req_you,
            false,
            false,
            Ok(Done {
                translation: "Gleis 7.".into(),
                warnings: vec![],
            }),
        );
        assert_eq!(ui.get_turns().row_count(), 2);

        assert_eq!(ui.get_interpret_edit_index(), 1);
        assert_eq!(ui.get_interpret_edit_text(), "Wo ist Alina jetzt?");
        // Swap speaker pickers (`de <-> en`) and drafts.
        ui.set_interpret_a("Danke".into());
        ui.set_interpret_b("Welcome".into());
        swap_speakers(&ui).expect("valid swap");
        assert_eq!(ui.get_source_lang(), "en");
        assert_eq!(ui.get_target_lang(), "de");
        assert_eq!(ui.get_interpret_a(), "Welcome");
        assert_eq!(ui.get_interpret_b(), "Danke");

        // Correct ONLY turn 1 (older Them turn: German -> English), keeping turn 0 untouched.
        let before_turn0 = ui.get_turns().row_data(0).expect("turn 0");
        ui.set_interpret_session_terms("Alina".into());
        let session = Mutex::new(QuickSession::default());
        let cancel = CancelToken::new();
        correct_turn(&ui, 1, "Wo ist Alina jetzt?", &session, &cancel).expect("correct turn 1");

        let after_turn0 = ui.get_turns().row_data(0).expect("turn 0 unchanged");
        let after_turn1 = ui.get_turns().row_data(1).expect("turn 1 updated");
        assert_eq!(after_turn0.who, before_turn0.who);
        assert_eq!(after_turn0.original, before_turn0.original);
        assert_eq!(after_turn0.translation, before_turn0.translation);
        assert_eq!(after_turn0.lang, before_turn0.lang);
        assert_eq!(after_turn1.who, "They said, in German");
        assert_eq!(after_turn1.original, "Wo ist Alina jetzt?");
        assert_eq!(after_turn1.lang, "en");
        assert!(after_turn1.note.starts_with("Corrected."));
        assert_eq!(transcript(&rows(&ui)).matches("Corrected.").count(), 1);
        assert_eq!(ui.get_interpret_edit_index(), -1);
        assert!(after_turn1.translation.starts_with("[en] "));

        // Empty or out-of-range or cancelled corrections fail cleanly without mutating turns.
        assert!(correct_turn(&ui, 99, "Other", &session, &cancel).is_err());
        assert!(correct_turn(&ui, 0, "   ", &session, &cancel).is_err());
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(correct_turn(&ui, 0, "Platform 8.", &session, &cancelled).is_err());
        assert_eq!(
            ui.get_turns()
                .row_data(0)
                .expect("turn 0 still intact")
                .original,
            "Platform 7."
        );
    }
}

//! Review local annotations without capture, playback, speech synthesis or implicit export.
use super::*;
use ut_core::{UtError, UtResult};
use ut_engine::track::{Mode, Reading, Track, render_export};

#[derive(Clone)]
struct Session {
    track: Track,
    results: Vec<Option<Reading>>,
    selected: Option<usize>,
    route: Option<[String; 4]>,
    glossary: Option<Glossary>,
}

type State = Arc<Mutex<Option<Session>>>;

fn preview(path: &Path, t: &Track) -> Result<slint::Image, Box<dyn std::error::Error>> {
    use std::io::{Cursor, Read};
    if t.mode != Mode::Still {
        return Ok(slint::Image::default());
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() > 32 * 1024 * 1024 || ut_core::sha256_bytes(&data) != t.source_sha256 {
        return Err("Choose the matching original PNG up to 32 MiB.".into());
    }
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if Some(info.width) != t.width
        || Some(info.height) != t.height
        || info.width > 8192
        || info.height > 8192
        || u64::from(info.width) * u64::from(info.height) > 16_000_000
        || info.animation_control.is_some()
    {
        return Err(
            "Check the still PNG dimensions. Use up to 16 megapixels and 8192 pixels per edge."
                .into(),
        );
    }
    let mut buf = vec![0; reader.output_buffer_size().ok_or("Unsupported size")?];
    let decoded = reader.next_frame(&mut buf)?;
    let mut out = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(decoded.width, decoded.height);
    let count = decoded.color_type.samples();
    for (dst, src) in out
        .make_mut_bytes()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(buf.chunks_exact(count))
    {
        match src {
            [g] => dst.copy_from_slice(&[*g, *g, *g, 255]),
            [g, a] => dst.copy_from_slice(&[*g, *g, *g, *a]),
            [r, g, b] => dst.copy_from_slice(&[*r, *g, *b, 255]),
            [_, _, _, _] => dst.copy_from_slice(src),
            _ => return Err("Unsupported color type".into()),
        }
    }
    Ok(slint::Image::from_rgba8(out))
}

fn show(ui: &MainWindow, s: &Session) {
    let rows = s
        .track
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let r = s.results[i].as_ref();
            let [x, y, w, h] = b.rect.unwrap_or_default();
            let label = match (b.start_ms, b.end_ms) {
                (Some(a), Some(z)) => format!(
                    "{}   {}   {a} to {z} ms",
                    b.id,
                    b.speaker.as_deref().unwrap_or("Visual")
                ),
                _ => format!("{}    ({x}, {y})   {w} × {h}", b.id),
            };
            let input = b
                .text
                .as_deref()
                .unwrap_or(if s.track.mode == Mode::Conversation {
                    "[inaudible]"
                } else {
                    "[unreadable]"
                });
            let mut tag = label;
            if let Some(occ) = &b.occurrence {
                tag.push_str(&format!("   /   {occ}"));
            }
            if let Some(r) = r {
                tag.push_str(&format!(
                    "   /   {} to {}    {}",
                    language(&r.from),
                    language(&r.to),
                    match r.status {
                        "unchanged_review" => "unchanged",
                        "committed" => "translated",
                        other => other,
                    }
                ));
                if r.correction.is_some() {
                    tag.push_str("   /   corrected")
                }
                if !r.warnings.is_empty() || r.status == "unchanged_review" {
                    tag.push_str("   /   review")
                }
            }
            TrackRow {
                idx: i as i32,
                label: tag.into(),
                original: input.into(),
                input: r
                    .and_then(|r| r.correction.as_deref())
                    .unwrap_or(input)
                    .into(),
                result: r
                    .and_then(|r| r.translation.as_deref())
                    .unwrap_or("")
                    .into(),
                left: x as f32,
                top: y as f32,
                bw: w as f32,
                bh: h as f32,
            }
        })
        .collect::<Vec<_>>();
    ui.set_track_done(s.results.iter().any(Option::is_some));
    ui.set_track_index(s.selected.map(|v| v as i32).unwrap_or(-1));
    let (occ_count, occ_label) = s
        .selected
        .and_then(|i| s.track.blocks[i].occurrence.as_deref())
        .map(|occ| (s.track.occurrence_blocks(occ).len() as i32, occ))
        .unwrap_or((0, ""));
    ui.set_track_occurrence_count(occ_count);
    ui.set_track_occurrence_label(occ_label.into());
    ui.set_track_input(
        s.selected
            .map(|i| {
                s.results[i]
                    .as_ref()
                    .and_then(|r| r.correction.as_deref())
                    .or(s.track.blocks[i].text.as_deref())
                    .unwrap_or("")
            })
            .unwrap_or("")
            .into(),
    );
    ui.set_track_rows(ModelRc::new(VecModel::from(rows)));
}

fn open(ui: &MainWindow, packet: &Path, media: &Path) -> UtResult<Session> {
    let t = Track::open(packet, media)?;
    let image =
        preview(media, &t).map_err(|e| UtError::Usage(format!("Check the original PNG. {e}")))?;
    ui.set_track_picture(image);
    ui.set_track_conversation(t.mode == Mode::Conversation);
    ui.set_track_still(t.mode == Mode::Still);
    ui.set_track_width(t.width.unwrap_or(1) as f32);
    ui.set_track_height(t.height.unwrap_or(1) as f32);
    ui.set_track_title(
        format!(
            "{}    /    {}",
            match t.mode {
                Mode::Still => "Image text",
                Mode::Clip => "Visual captions",
                Mode::Conversation => "Conversation replay",
            },
            t.recognizer
        )
        .into(),
    );
    ui.set_track_reveal(false);
    ui.set_track_time("0".into());
    ui.set_track_status(
        "Choose both languages. Edit a single source line or translate the whole track.".into(),
    );
    let s = Session {
        results: vec![None; t.blocks.len()],
        track: t,
        selected: Some(0),
        route: None,
        glossary: None,
    };
    show(ui, &s);
    Ok(s)
}

fn route(ui: &MainWindow) -> [String; 4] {
    [
        ui.get_source_lang().to_string(),
        ui.get_target_lang().to_string(),
        ui.get_backend_spec().to_string(),
        if ui.get_track_conversation() {
            String::new()
        } else {
            ui.get_glossary_file().to_string()
        },
    ]
}

pub fn install(ui: &MainWindow, cancel_slot: Arc<Mutex<Option<CancelToken>>>) {
    let state: State = Arc::new(Mutex::new(None));
    let weak = ui.as_weak();
    ui.on_track_action(move |action, index| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_is_busy() {
            return;
        }
        let res = handle(&ui, &state, &cancel_slot, action.as_str(), index);
        if let Err(e) = res {
            ui.set_track_status(e.to_string().into());
        }
    });
}
fn handle(
    ui: &MainWindow,
    state: &State,
    slot: &Arc<Mutex<Option<CancelToken>>>,
    action: &str,
    index: i32,
) -> UtResult<()> {
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if action == "clear" {
        *guard = None;
        ui.set_track_done(false);
        ui.set_track_rows(ModelRc::default());
        ui.set_track_index(-1);
        ui.set_track_occurrence_count(0);
        ui.set_track_occurrence_label("".into());
        ui.set_track_picture(slint::Image::default());
        ui.set_track_title("".into());
        ui.set_track_input("".into());
        ui.set_track_status("Track closed. Choose Open track to start again.".into());
        return Ok(());
    }
    if action == "open" || action == "load" {
        let (packet, media) = if action == "open" {
            let Some(packet) = rfd::FileDialog::new()
                .set_title("Choose an annotation track")
                .add_filter("Track", &["json"])
                .pick_file()
            else {
                return Ok(());
            };
            let Some(media) = rfd::FileDialog::new()
                .set_title("Choose its original image or recording")
                .pick_file()
            else {
                return Ok(());
            };
            if guard.is_some()
                && !confirm_removal("Replace the current track and its unsaved edits?".into())
            {
                return Ok(());
            }
            (packet, media)
        } else {
            (
                PathBuf::from(ui.get_track_packet().as_str()),
                PathBuf::from(ui.get_track_media().as_str()),
            )
        };
        *guard = Some(open(ui, &packet, &media)?);
        return Ok(());
    }
    let s = guard
        .as_mut()
        .ok_or_else(|| UtError::Usage("Open a track first.".into()))?;
    match action {
        "seek" | "select" => {
            s.selected = if action == "seek" {
                let ms = ui
                    .get_track_time()
                    .trim()
                    .parse()
                    .map_err(|_| UtError::Usage("Enter time in milliseconds.".into()))?;
                s.track.active(ms).next()
            } else {
                usize::try_from(index)
                    .ok()
                    .filter(|i| *i < s.track.blocks.len())
            };
            if action == "select"
                && let Some(i) = s.selected
                && let Some(t) = s.track.blocks[i].start_ms
            {
                ui.set_track_time(t.to_string().into());
            }
            ui.set_track_status(
                if s.selected.is_some() {
                    "Selected the original source location."
                } else {
                    "Gap. No active caption at this time."
                }
                .into(),
            );
            show(ui, s);
        }
        "export" => {
            let results = s.results.iter().flatten().cloned().collect::<Vec<_>>();
            if results.is_empty() {
                return Err(UtError::Usage("Translate a line before exporting.".into()));
            }
            let name = if s.track.mode == Mode::Still {
                "reading.txt"
            } else {
                "captions.vtt"
            };
            if let Some(file) = rfd::FileDialog::new().set_file_name(name).save_file() {
                save_new_file(&file, render_export(s.track.mode, &results).as_bytes())?;
                ui.set_track_status(
                    format!(
                        "Exported {} of {} blocks to a new file.",
                        results.len(),
                        s.results.len()
                    )
                    .into(),
                );
            }
        }
        "all" | "one" | "occurrence" => {
            let key = route(ui);
            ut_core::validate_lang_code(&key[0], false)?;
            ut_core::validate_lang_code(&key[1], false)?;
            if matches!(action, "one" | "occurrence") && s.route.as_ref().is_some_and(|k| k != &key)
            {
                return Err(UtError::Usage(
                    "Settings changed. Translate all to apply the new settings.".into(),
                ));
            }
            let selected = s.selected;
            let input = ui.get_track_input().to_string();
            if matches!(action, "one" | "occurrence") && selected.is_none() {
                return Err(UtError::Usage("Select a line.".into()));
            }
            let occ_label = if action == "occurrence" {
                let occ = selected
                    .and_then(|i| s.track.blocks[i].occurrence.clone())
                    .ok_or_else(|| {
                        UtError::Usage(
                            "Select a block with an occurrence to update all of them.".into(),
                        )
                    })?;
                if s.track.occurrence_blocks(&occ).is_empty() {
                    return Err(UtError::Usage("Select a block with an occurrence.".into()));
                }
                Some(occ)
            } else {
                None
            };
            let mut next = s.clone();
            let token = register_cancel_token(slot);
            let done = slot.clone();
            let shared = state.clone();
            let weak = ui.as_weak();
            let mode_action = action.to_string();
            ui.set_is_busy(true);
            ui.set_track_status("Translating locally. Press Esc to cancel.".into());
            let start = std::time::Instant::now();
            thread::spawn(move || {
                let mut worker = QuickSession::default();
                let mut updated_targets = 0usize;
                let result = (|| -> UtResult<()> {
                    let glossary = if key[3].is_empty() {
                        None
                    } else {
                        Some(
                            load_glossary_auto(&key[3], &key[0], &key[1])
                                .filter(|g| !g.concepts.is_empty())
                                .ok_or_else(|| {
                                    UtError::Usage(
                                        "Choose a readable glossary with terms or remove it."
                                            .into(),
                                    )
                                })?,
                        )
                    };
                    if mode_action != "all" && next.route.is_some() && next.glossary != glossary {
                        return Err(UtError::Usage(
                            "Glossary changed. Translate all to refresh the results.".into(),
                        ));
                    }
                    next.glossary = glossary;
                    let targets = apply_track_update(
                        &mut next,
                        &mode_action,
                        selected,
                        occ_label.as_deref(),
                        &input,
                        |track, i, edit, glossary| {
                            track.read_block(
                                i,
                                edit,
                                &key[0],
                                &key[1],
                                &key[2],
                                glossary,
                                &mut worker,
                                &token,
                            )
                        },
                    )?;
                    updated_targets = targets.len();
                    Ok(())
                })();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    clear_cancel_token(&done);
                    ui.set_is_busy(false);
                    if token.is_cancelled() || route(&ui) != key {
                        ui.set_track_status(
                            "Canceled or settings changed. Previous captions retained.".into(),
                        );
                    } else if let Err(e) = result {
                        ui.set_track_status(e.to_string().into());
                    } else {
                        next.route = Some(key);
                        show(&ui, &next);
                        let count = next.results.iter().flatten().count();
                        let gap = if next.selected.is_none() {
                            "Gap. No active caption. "
                        } else {
                            ""
                        };
                        *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
                        let msg = if let Some(occ) = occ_label {
                            format!(
                                "Updated occurrence '{occ}' ({updated_targets} blocks) in {} ms. Other blocks unchanged.",
                                start.elapsed().as_millis()
                            )
                        } else {
                            format!(
                                "{gap}Reviewed {count} blocks. Updated in {} ms. Export is optional.",
                                start.elapsed().as_millis()
                            )
                        };
                        ui.set_track_status(msg.into());
                    }
                });
            });
        }
        _ => return Err(UtError::Usage("Unknown track action.".into())),
    }
    Ok(())
}

fn apply_track_update(
    next: &mut Session,
    mode_action: &str,
    selected: Option<usize>,
    occ_label: Option<&str>,
    input: &str,
    mut read_block: impl FnMut(&Track, usize, Option<String>, Option<&Glossary>) -> UtResult<Reading>,
) -> UtResult<Vec<usize>> {
    let targets: Vec<usize> = match mode_action {
        "all" => (0..next.results.len()).collect(),
        "one" => selected.into_iter().collect(),
        "occurrence" => occ_label
            .map(|occ| next.track.occurrence_blocks(occ))
            .unwrap_or_default(),
        _ => vec![],
    };
    let glossary = next.glossary.as_ref();
    for &i in &targets {
        let original = next.track.blocks[i].text.as_deref().unwrap_or("");
        let edit = if mode_action == "occurrence" || Some(i) == selected {
            (input != original).then(|| input.to_string())
        } else {
            next.results[i].as_ref().and_then(|r| r.correction.clone())
        };
        let r = read_block(&next.track, i, edit, glossary)?;
        next.results[i] = Some(r);
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_engine::track::Block;

    #[test]
    fn occurrence_update_touches_every_block_of_one_sign_and_no_other() {
        let blocks = vec![
            Block {
                id: "b1".into(),
                occurrence: Some("occ-sign-a".into()),
                rect: None,
                start_ms: Some(0),
                end_ms: Some(500),
                speaker: None,
                text: Some("Banhof".into()),
            },
            Block {
                id: "b2".into(),
                occurrence: Some("occ-sign-b".into()),
                rect: None,
                start_ms: Some(600),
                end_ms: Some(1100),
                speaker: None,
                text: Some("Banhof".into()),
            },
            Block {
                id: "b3".into(),
                occurrence: Some("occ-sign-a".into()),
                rect: None,
                start_ms: Some(1200),
                end_ms: Some(1700),
                speaker: None,
                text: Some("Banhof".into()),
            },
        ];
        let mut session = Session {
            track: Track {
                schema_version: 1,
                mode: Mode::Clip,
                source_sha256: ut_core::sha256_bytes(b"fixture"),
                recognizer: "fixture".into(),
                width: None,
                height: None,
                blocks,
            },
            results: vec![None; 3],
            selected: Some(0),
            route: None,
            glossary: None,
        };
        let updated = apply_track_update(
            &mut session,
            "occurrence",
            Some(0),
            Some("occ-sign-a"),
            "Bahnhof",
            |track, i, edit, _| {
                Ok(Reading {
                    original: track.blocks[i].clone(),
                    correction: edit.clone(),
                    from: "de".into(),
                    to: "en".into(),
                    status: "committed",
                    translation: Some(format!("station ({})", edit.unwrap_or_default())),
                    timing: None,
                    warnings: vec![],
                })
            },
        )
        .expect("occurrence update");
        assert_eq!(updated, vec![0, 2]);
        assert_eq!(
            session.results[0]
                .as_ref()
                .and_then(|r| r.correction.as_deref()),
            Some("Bahnhof")
        );
        assert!(session.results[1].is_none(), "other sign left untouched");
        assert_eq!(
            session.results[2]
                .as_ref()
                .and_then(|r| r.correction.as_deref()),
            Some("Bahnhof")
        );
    }
}

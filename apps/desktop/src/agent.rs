//! Desktop controller for the Chat-First Agentic Main Screen (`tab = 9`),
//! animated orb state machine, TKG Memory & Session Tree drawers, and privacy/online settings.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use ut_core::{CancelToken, UtError, UtResult};
use ut_engine::harness::{AgentVisualState, ApprovalAction, HarnessReply, HarnessRuntime};
use ut_engine::{TranslateJobOptions, default_db_path};
use ut_store::{AvatarStyle, CompanionProfile, OnlineTier, PrivacyMode, UtStore};

use super::{AgentMsgRow, MainWindow, TkgRow};

const MAX_AVATAR_BYTES: u64 = 4 * 1024 * 1024;
const MAX_AVATAR_DIM: u32 = 1024;

pub(crate) fn load_avatar_image(path: &Path) -> UtResult<slint::Image> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| UtError::Usage("Selected avatar file does not exist.".into()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "INVALID_AVATAR".into(),
            message: "Avatar must be a regular non-symlink image file.".into(),
        });
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_AVATAR_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_AVATAR_BYTES {
        return Err(UtError::Usage("Avatar image must be at most 4 MiB.".into()));
    }
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| UtError::Usage(format!("Unrecognized avatar image: {e}")))?;
    let format = reader
        .format()
        .ok_or_else(|| UtError::Usage("Unsupported or corrupt avatar image format.".into()))?;
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| UtError::Usage(format!("Invalid avatar dimensions: {e}")))?;
    if w == 0 || h == 0 || w > MAX_AVATAR_DIM || h > MAX_AVATAR_DIM {
        return Err(UtError::Usage(
            "Avatar image dimensions must be between 1 and 1024 pixels.".into(),
        ));
    }
    let img = image::load_from_memory_with_format(&bytes, format)
        .map_err(|e| UtError::Usage(format!("Failed to decode avatar image: {e}")))?;
    let rgba = img.to_rgba8();
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Ok(slint::Image::from_rgba8(buf))
}

/// Advance the CompanionOrb animation phase by one tick when motion is enabled.
pub(crate) fn step_orb_animation(ui: &MainWindow) {
    if !ui.get_agent_reduced_motion() && ui.get_agent_avatar_style().as_str() != "off" {
        let next = (ui.get_agent_orb_phase() + 0.025) % 1.0;
        ui.set_agent_orb_phase(next);
    }
}

/// Validate and apply a bounded custom avatar image from `path`, updating runtime state and UI.
pub(crate) fn apply_avatar_from_path(
    ui: &MainWindow,
    state: &Arc<Mutex<HarnessRuntime>>,
    path: &Path,
) -> UtResult<()> {
    let img = load_avatar_image(path)?;
    let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
    let mut next = guard.profile.clone();
    next.avatar_style = AvatarStyle::Custom;
    next.avatar_image_path = Some(path.display().to_string());
    guard.set_profile(next)?;
    ui.set_agent_custom_avatar(img);
    ui.set_agent_has_custom_avatar(true);
    sync_from_runtime(ui, &guard);
    Ok(())
}

fn push_message(ui: &MainWindow, who: &str, text: &str, badge: &str, tab_hint: i32) {
    let mut list: Vec<AgentMsgRow> = ui.get_agent_messages().iter().collect();
    if list.len() >= 120 {
        let drop_n = list.len() - 119;
        list.drain(0..drop_n);
    }
    list.push(AgentMsgRow {
        who: who.into(),
        text: text.into(),
        badge: badge.into(),
        tab_hint,
    });
    ui.set_agent_messages(ModelRc::new(VecModel::from(list)));
}

fn sync_from_runtime(ui: &MainWindow, rt: &HarnessRuntime) {
    let p = &rt.profile;
    ui.set_agent_name(p.display_name.clone().into());
    ui.set_agent_effective_name(p.effective_name().into());
    ui.set_agent_avatar_style(p.avatar_style.as_str().into());
    ui.set_agent_reduced_motion(p.reduced_motion);
    ui.set_agent_privacy_ephemeral(p.privacy_mode == PrivacyMode::Ephemeral);
    ui.set_agent_online_tier(
        match p.online_tier {
            OnlineTier::Offline => "offline",
            OnlineTier::Ask => "ask",
            OnlineTier::Allowlist => "allowlist",
        }
        .into(),
    );
    ui.set_agent_allowlist(p.allowlist.join(", ").into());

    ui.set_agent_orb_state(rt.visual_state.kind_str().into());
    ui.set_agent_orb_detail(rt.visual_state.detail().into());
    if let Some(pending) = &rt.pending_approval {
        ui.set_agent_pending_id(pending.approval_id.clone().into());
        ui.set_agent_pending_summary(pending.summary.clone().into());
        ui.set_agent_pending_reason(pending.reason.clone().into());
    } else {
        ui.set_agent_pending_id("".into());
        ui.set_agent_pending_summary("".into());
        ui.set_agent_pending_reason("".into());
    }

    let tkg_rows: Vec<TkgRow> = rt
        .active_tkg(None, "", 32)
        .unwrap_or_default()
        .into_iter()
        .map(|e| TkgRow {
            edge_id: e.edge_id.into(),
            subject: e.subject_name.into(),
            predicate: e.predicate.into(),
            object_text: e.object_text.into(),
            provenance: e.provenance.into(),
        })
        .collect();
    ui.set_agent_tkg_rows(ModelRc::new(VecModel::from(tkg_rows)));
    ui.set_agent_tree_text(rt.session_tree.tree_outline().into());
}

fn apply_reply(ui: &MainWindow, rt: &HarnessRuntime, reply: &HarnessReply) {
    let badge = if reply.pending_approval.is_some() {
        "Approval needed"
    } else if !reply.receipts.is_empty() {
        "Receipt verified"
    } else {
        ""
    };
    let tab_hint = reply.suggested_tab.unwrap_or(-1);
    push_message(
        ui,
        rt.profile.effective_name(),
        &reply.reply,
        badge,
        tab_hint,
    );
    sync_from_runtime(ui, rt);
}

fn sync_language_and_project(ui: &MainWindow, rt: &mut HarnessRuntime) {
    let proj = ui.get_project_id().to_string();
    if !proj.trim().is_empty() {
        rt.project_id = proj;
    }
    rt.source_lang = ui.get_source_lang().to_string();
    rt.target_lang = ui.get_target_lang().to_string();
    rt.backend_spec = ui.get_backend_spec().to_string();
}

#[cfg(test)]
pub fn install(ui: &MainWindow, cancel_slot: Arc<Mutex<Option<CancelToken>>>, animate: bool) {
    install_with_ephemeral(ui, cancel_slot, animate, false);
}

/// Install Home agentic companion controllers with optional Paranoid zero-logging startup lock.
pub fn install_with_ephemeral(
    ui: &MainWindow,
    cancel_slot: Arc<Mutex<Option<CancelToken>>>,
    animate: bool,
    ephemeral: bool,
) {
    let _ = install_with_options(ui, cancel_slot, animate, None, ephemeral, None);
}

/// Install Home controllers with explicit store, ephemeral lock, and fetcher overrides for headless tests.
pub(crate) fn install_with_options(
    ui: &MainWindow,
    cancel_slot: Arc<Mutex<Option<CancelToken>>>,
    animate: bool,
    store_override: Option<UtStore>,
    ephemeral: bool,
    fetcher: Option<ut_engine::harness::OnlineFetcher>,
) -> Arc<Mutex<HarnessRuntime>> {
    let store = if ephemeral {
        None
    } else if store_override.is_some() {
        store_override
    } else if animate {
        UtStore::open(&default_db_path()).ok()
    } else {
        UtStore::open_in_memory().ok()
    };
    let worker_exe = TranslateJobOptions::default_worker_exe();
    let mut rt = HarnessRuntime::new(
        ui.get_project_id().as_str(),
        ui.get_source_lang().as_str(),
        ui.get_target_lang().as_str(),
        ui.get_backend_spec().as_str(),
        worker_exe,
        store,
    )
    .unwrap_or_else(|_| {
        HarnessRuntime::new(
            "desktop",
            "auto",
            "de",
            "fake",
            PathBuf::from("translator"),
            None,
        )
        .unwrap_or_else(|_| unreachable!("in-memory fallback"))
    });
    if ephemeral {
        rt.profile.privacy_mode = PrivacyMode::Ephemeral;
        rt.profile.online_tier = OnlineTier::Offline;
    }
    if let Some(custom_fetcher) = fetcher {
        rt = rt.with_online_fetcher(custom_fetcher);
    } else if animate && !ephemeral {
        let slot_fetch = Arc::clone(&cancel_slot);
        rt = rt.with_online_fetcher(Box::new(move |url| {
            let tok = slot_fetch
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .unwrap_or_default();
            crate::page::fetch_public_https(url, &tok)
        }));
    }

    if let Some(img_path) = rt.profile.avatar_image_path.as_deref()
        && let Ok(img) = load_avatar_image(Path::new(img_path))
    {
        ui.set_agent_custom_avatar(img);
        ui.set_agent_has_custom_avatar(true);
    }

    let welcome = format!(
        "{} ready ({:?}, {:?}). Ask for a translation, drop into focused tools above, or type `/help` for offline abilities.",
        rt.profile.effective_name(),
        rt.profile.privacy_mode,
        rt.profile.online_tier
    );
    push_message(ui, rt.profile.effective_name(), &welcome, "", -1);
    sync_from_runtime(ui, &rt);

    let state = Arc::new(Mutex::new(rt));

    if animate {
        let timer = slint::Timer::default();
        let weak = ui.as_weak();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(60),
            move || {
                if let Some(ui) = weak.upgrade() {
                    step_orb_animation(&ui);
                }
            },
        );
        // Keep timer owned on the UI thread for the single app-lifetime window.
        std::mem::forget(timer);
    }

    // Submit chat message or slash command
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        let cancel_slot = Arc::clone(&cancel_slot);
        ui.on_agent_submit(move |raw| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let text = raw.trim().to_string();
            if text.is_empty() {
                return;
            }
            push_message(&ui, "You", &text, "", -1);

            let (is_fast_local, is_async_lookup, is_clear) = {
                let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
                sync_language_and_project(&ui, &mut guard);
                let cmd_head = text.split_whitespace().next().unwrap_or("");
                let is_slash = text.starts_with('/');
                let is_async_lookup = animate && cmd_head.eq_ignore_ascii_case("/lookup");
                let is_heavy_natural = animate
                    && (!is_slash
                        || cmd_head.eq_ignore_ascii_case("/translate")
                        || cmd_head.eq_ignore_ascii_case("/repair"))
                    && !guard.backend_spec.trim().is_empty()
                    && guard.backend_spec != "fake"
                    && !guard.backend_spec.starts_with("fake:");
                (
                    !is_async_lookup && !is_heavy_natural,
                    is_async_lookup,
                    cmd_head.eq_ignore_ascii_case("/clear"),
                )
            };

            if is_fast_local {
                let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
                let cmd_head = text.split_whitespace().next().unwrap_or("");
                if ephemeral && cmd_head.eq_ignore_ascii_case("/privacy") {
                    guard.visual_state = AgentVisualState::Idle;
                    push_message(
                        &ui,
                        "Notice",
                        "Launched with --ephemeral: paranoid zero-logging cannot be disabled.",
                        "Refused",
                        -1,
                    );
                    sync_from_runtime(&ui, &guard);
                    return;
                }
                match guard.submit_user_input(&text) {
                    Ok(reply) => {
                        if is_clear {
                            ui.set_agent_messages(ModelRc::new(VecModel::default()));
                        }
                        apply_reply(&ui, &guard, &reply);
                    }
                    Err(e) => {
                        guard.visual_state = AgentVisualState::Idle;
                        push_message(&ui, "Notice", &e.to_string(), "Refused", -1);
                        sync_from_runtime(&ui, &guard);
                    }
                }
                return;
            }

            // Heavy local model turns and online lookups run asynchronously so the Slint orb stays responsive.
            let token = super::register_cancel_token(&cancel_slot);
            ui.set_is_busy(true);
            if is_async_lookup {
                ui.set_agent_orb_state("using_tool".into());
                ui.set_agent_orb_detail("Running online lookup…".into());
            } else {
                ui.set_agent_orb_state("thinking".into());
                ui.set_agent_orb_detail("Running local model…".into());
            }
            let weak_cb = ui.as_weak();
            let st_bg = Arc::clone(&st);
            let slot_bg = Arc::clone(&cancel_slot);
            thread::spawn(move || {
                let result = {
                    let mut guard = st_bg.lock().unwrap_or_else(|p| p.into_inner());
                    guard.cancel = token.clone();
                    guard.submit_user_input(&text)
                };
                super::clear_cancel_token(&slot_bg);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak_cb.upgrade() else {
                        return;
                    };
                    ui.set_is_busy(false);
                    let mut guard = st_bg.lock().unwrap_or_else(|p| p.into_inner());
                    match result {
                        Ok(reply) => apply_reply(&ui, &guard, &reply),
                        Err(e) => {
                            guard.visual_state = AgentVisualState::Idle;
                            push_message(&ui, "Notice", &e.to_string(), "Error", -1);
                            sync_from_runtime(&ui, &guard);
                        }
                    }
                });
            });
        });
    }

    // Resolve pending approval (Allow once / Deny)
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        let cancel_slot = Arc::clone(&cancel_slot);
        ui.on_agent_approve(move |allow| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let (apr_id, is_async_online) = {
                let guard = st.lock().unwrap_or_else(|p| p.into_inner());
                let Some(pending) = guard.pending_approval.as_ref() else {
                    return;
                };
                (
                    pending.approval_id.clone(),
                    allow
                        && animate
                        && matches!(pending.action, ApprovalAction::OnlineLookup { .. }),
                )
            };
            if is_async_online {
                let token = super::register_cancel_token(&cancel_slot);
                ui.set_is_busy(true);
                ui.set_agent_orb_state("using_tool".into());
                ui.set_agent_orb_detail("Fetching approved HTTPS source…".into());
                let weak_cb = ui.as_weak();
                let st_bg = Arc::clone(&st);
                let slot_bg = Arc::clone(&cancel_slot);
                thread::spawn(move || {
                    let result = {
                        let mut guard = st_bg.lock().unwrap_or_else(|p| p.into_inner());
                        guard.cancel = token;
                        guard.resolve_approval(&apr_id, true)
                    };
                    super::clear_cancel_token(&slot_bg);
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = weak_cb.upgrade() else {
                            return;
                        };
                        ui.set_is_busy(false);
                        let mut guard = st_bg.lock().unwrap_or_else(|p| p.into_inner());
                        match result {
                            Ok(reply) => apply_reply(&ui, &guard, &reply),
                            Err(e) => {
                                guard.visual_state = AgentVisualState::Idle;
                                push_message(&ui, "Notice", &e.to_string(), "Fetch refused", -1);
                                sync_from_runtime(&ui, &guard);
                            }
                        }
                    });
                });
                return;
            }
            let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
            match guard.resolve_approval(&apr_id, allow) {
                Ok(reply) => apply_reply(&ui, &guard, &reply),
                Err(e) => {
                    guard.visual_state = AgentVisualState::Idle;
                    push_message(&ui, "Notice", &e.to_string(), "Notice", -1);
                    sync_from_runtime(&ui, &guard);
                }
            }
        });
    }

    // Open focused tool drawer / view
    {
        let weak = ui.as_weak();
        ui.on_agent_open_ability(move |tab, mode_name| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            if tab == 9 {
                ui.set_agent_drawer_open(!ui.get_agent_drawer_open());
                return;
            }
            if tab == 3 && !mode_name.is_empty() {
                ui.set_task_mode(mode_name);
            }
            if tab == 4 {
                ui.invoke_refresh_jobs();
            }
            ui.set_active_tab(tab);
        });
    }

    // Save companion profile, orb style, privacy & online settings
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_save_profile(
            move |name, style, reduced, requested_ephemeral, online_tier, allowlist_csv| {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
                sync_language_and_project(&ui, &mut guard);
                if ephemeral && !requested_ephemeral {
                    push_message(
                        &ui,
                        "Notice",
                        "Launched with --ephemeral: paranoid zero-logging cannot be disabled.",
                        "Locked",
                        -1,
                    );
                    sync_from_runtime(&ui, &guard);
                    return;
                }
                let mut next: CompanionProfile = guard.profile.clone();
                next.display_name = name.to_string();
                next.avatar_style =
                    AvatarStyle::from_name(style.as_str()).unwrap_or(AvatarStyle::Ocean);
                next.reduced_motion = reduced;
                next.privacy_mode = if requested_ephemeral {
                    PrivacyMode::Ephemeral
                } else {
                    PrivacyMode::Standard
                };
                next.online_tier = if requested_ephemeral {
                    OnlineTier::Offline
                } else {
                    match online_tier.as_str() {
                        "ask" => OnlineTier::Ask,
                        "allowlist" => OnlineTier::Allowlist,
                        _ => OnlineTier::Offline,
                    }
                };
                next.allowlist = allowlist_csv
                    .split([',', '\n', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
                match guard.set_profile(next) {
                    Ok(()) => {
                        sync_from_runtime(&ui, &guard);
                        push_message(
                            &ui,
                            guard.profile.effective_name(),
                            &format!(
                                "Settings updated ({:?}, online={:?}, orb={}).",
                                guard.profile.privacy_mode,
                                guard.profile.online_tier,
                                guard.profile.avatar_style.as_str()
                            ),
                            "",
                            -1,
                        );
                    }
                    Err(e) => {
                        push_message(&ui, "Notice", &e.to_string(), "Invalid setting", -1);
                    }
                }
            },
        );
    }

    // Choose bounded custom image avatar
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_pick_avatar(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Images", &["png", "webp", "jpg", "jpeg"])
                .pick_file()
            else {
                return;
            };
            if let Err(e) = apply_avatar_from_path(&ui, &st, &path) {
                push_message(&ui, "Notice", &e.to_string(), "Avatar rejected", -1);
            }
        });
    }

    // Direct TKG Remember / Retract + Session Tree Fork / Compact
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_remember(move |subj, pred, obj| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let cmd = format!(
                "/remember {} | {} | {}",
                subj.trim(),
                pred.trim(),
                obj.trim()
            );
            let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
            sync_language_and_project(&ui, &mut guard);
            match guard.submit_user_input(&cmd) {
                Ok(r) => apply_reply(&ui, &guard, &r),
                Err(e) => push_message(&ui, "Notice", &e.to_string(), "Refused", -1),
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_retract(move |edge_id| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
            sync_language_and_project(&ui, &mut guard);
            match guard.submit_user_input(&format!("/retract {edge_id}")) {
                Ok(r) => apply_reply(&ui, &guard, &r),
                Err(e) => push_message(&ui, "Notice", &e.to_string(), "Refused", -1),
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_compact(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
            sync_language_and_project(&ui, &mut guard);
            match guard.submit_user_input("/compact") {
                Ok(r) => apply_reply(&ui, &guard, &r),
                Err(e) => push_message(&ui, "Notice", &e.to_string(), "Notice", -1),
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = Arc::clone(&state);
        ui.on_agent_fork(move |node_id| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let mut guard = st.lock().unwrap_or_else(|p| p.into_inner());
            sync_language_and_project(&ui, &mut guard);
            match guard.submit_user_input(&format!("/fork {node_id}")) {
                Ok(r) => apply_reply(&ui, &guard, &r),
                Err(e) => push_message(&ui, "Notice", &e.to_string(), "Notice", -1),
            }
        });
    }
    state
}

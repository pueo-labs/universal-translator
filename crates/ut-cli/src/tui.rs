//! Zero-`mio`, zero-`tokio` Rust TUI for the Pi-inspired agentic harness.
//! Renders a split-pane terminal UI (live chat, animated pulsing state dot,
//! approval cards, and inspectable Abilities / TKG Memory / Session Tree panes)
//! deterministically using pure ANSI escape sequences and `sanitize_terminal_text`.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use ut_core::{UtResult, sanitize_terminal_text};
use ut_engine::harness::{AgentVisualState, HarnessRuntime, ability_registry};
use ut_store::{AvatarStyle, PrivacyMode};

use super::agent::build_runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiInspectorTab {
    Abilities,
    Memory,
    Tree,
}

impl TuiInspectorTab {
    pub fn next(self) -> Self {
        match self {
            Self::Abilities => Self::Memory,
            Self::Memory => Self::Tree,
            Self::Tree => Self::Abilities,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Abilities => "Abilities",
            Self::Memory => "Memory",
            Self::Tree => "Tree",
        }
    }
}

pub struct TuiState {
    pub runtime: HarnessRuntime,
    pub session_path: Option<PathBuf>,
    pub tab: TuiInspectorTab,
    pub input: String,
    pub transcript: Vec<(String, String)>,
    pub status_line: String,
    pub scroll: usize,
    pub tick: u64,
}

impl TuiState {
    pub fn new(runtime: HarnessRuntime, session_path: Option<PathBuf>) -> Self {
        let intro = format!(
            "{} ready ({:?}, {:?}). Type a message, /help, /tab to switch inspector pane, or /quit.",
            runtime.profile.effective_name(),
            runtime.profile.privacy_mode,
            runtime.profile.online_tier
        );
        Self {
            runtime,
            session_path,
            tab: TuiInspectorTab::Abilities,
            input: String::new(),
            transcript: vec![("System".into(), intro)],
            status_line: "Ready".into(),
            scroll: 0,
            tick: 0,
        }
    }

    pub fn next_tab(&mut self) {
        self.tab = self.tab.next();
        self.tick = self.tick.wrapping_add(1);
    }

    pub fn dot_glyph(&self) -> (&'static str, String) {
        let off = self.runtime.profile.avatar_style == AvatarStyle::Off
            || self.runtime.profile.reduced_motion;
        let pulse = match self.tick % 3 {
            0 => "●",
            1 => "◉",
            _ => "◎",
        };
        match &self.runtime.visual_state {
            AgentVisualState::Idle => (
                if self.runtime.profile.avatar_style == AvatarStyle::Off {
                    "·"
                } else if off || self.tick.is_multiple_of(2) {
                    "●"
                } else {
                    "○"
                },
                "Ready".into(),
            ),
            AgentVisualState::Listening { .. } => {
                (if off { "●" } else { pulse }, "Listening".into())
            }
            AgentVisualState::Thinking { detail } => (
                if off { "●" } else { pulse },
                format!("Thinking: {}", detail),
            ),
            AgentVisualState::UsingTool { ability, detail } => (
                if off { "●" } else { pulse },
                format!("{ability:?}: {detail}"),
            ),
            AgentVisualState::AwaitingApproval { summary, .. } => {
                ("◐", format!("Awaiting approval: {summary}"))
            }
            AgentVisualState::Speaking { .. } => (if off { "●" } else { pulse }, "Speaking".into()),
        }
    }

    pub fn submit(&mut self, raw: &str) -> UtResult<bool> {
        self.tick = self.tick.wrapping_add(1);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(true);
        }
        if matches!(trimmed, "/quit" | "/exit") {
            return Ok(false);
        }
        if trimmed == "/tab" {
            self.next_tab();
            self.status_line = format!("Inspector: {}", self.tab.label());
            return Ok(true);
        }
        if let Some(pending) = self.runtime.pending_approval.clone() {
            let low = trimmed.to_ascii_lowercase();
            if matches!(low.as_str(), "y" | "yes" | "allow" | "n" | "no" | "deny") {
                let allow = matches!(low.as_str(), "y" | "yes" | "allow");
                let r = self.runtime.resolve_approval(&pending.approval_id, allow)?;
                self.transcript.push((
                    "You".into(),
                    if allow {
                        "[Allowed]".into()
                    } else {
                        "[Denied]".into()
                    },
                ));
                self.transcript.push((
                    self.runtime.profile.effective_name().to_string(),
                    r.reply.clone(),
                ));
                self.status_line = r.visual_state.detail();
                self.persist_if_enabled();
                return Ok(true);
            }
        }
        self.transcript.push(("You".into(), trimmed.to_string()));
        let is_clear = trimmed
            .split_whitespace()
            .next()
            .is_some_and(|c| c.eq_ignore_ascii_case("/clear"));
        match self.runtime.submit_user_input(trimmed) {
            Ok(reply) => {
                if is_clear {
                    for (mut who, mut line) in self.transcript.drain(..) {
                        for buf in [&mut who, &mut line] {
                            let mut bytes = std::mem::take(buf).into_bytes();
                            bytes.fill(0);
                            std::hint::black_box(&bytes);
                        }
                    }
                }
                let who = self.runtime.profile.effective_name().to_string();
                self.transcript.push((who, reply.reply.clone()));
                self.status_line = reply.visual_state.detail();
                self.persist_if_enabled();
            }
            Err(err) => {
                self.transcript.push(("Error".into(), err.to_string()));
                self.status_line = "Command refused or invalid".into();
            }
        }
        Ok(true)
    }

    fn persist_if_enabled(&self) {
        if self.runtime.profile.privacy_mode != PrivacyMode::Ephemeral
            && let Some(path) = &self.session_path
        {
            let _ = self
                .runtime
                .session_tree
                .save_jsonl(path, self.runtime.profile.privacy_mode);
        }
    }

    fn inspector_lines(&self, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let tab_bar = format!(
            "{} | {} | {}",
            if self.tab == TuiInspectorTab::Abilities {
                "[Abilities]"
            } else {
                "Abilities"
            },
            if self.tab == TuiInspectorTab::Memory {
                "[Memory]"
            } else {
                "Memory"
            },
            if self.tab == TuiInspectorTab::Tree {
                "[Tree]"
            } else {
                "Tree"
            }
        );
        lines.push(clip_text(&tab_bar, width));
        lines.push("-".repeat(width.min(48)));
        match self.tab {
            TuiInspectorTab::Abilities => {
                for spec in ability_registry() {
                    lines.push(clip_text(
                        &format!("{} ({})", spec.label, spec.slash_cmd),
                        width,
                    ));
                }
            }
            TuiInspectorTab::Memory => {
                lines.push(clip_text(
                    &format!("Scope: {}", self.runtime.project_scope()),
                    width,
                ));
                if self.runtime.profile.privacy_mode == PrivacyMode::Ephemeral {
                    lines.push(clip_text("Paranoid Ephemeral: TKG locked.", width));
                } else if let Ok(edges) = self.runtime.active_tkg(None, "", 16) {
                    if edges.is_empty() {
                        lines.push(clip_text("(No active TKG edges)", width));
                    } else {
                        for e in edges {
                            lines.push(clip_text(
                                &format!("* {} {} {}", e.subject_name, e.predicate, e.object_text),
                                width,
                            ));
                        }
                    }
                }
            }
            TuiInspectorTab::Tree => {
                for l in self.runtime.session_tree.tree_outline().lines() {
                    lines.push(clip_text(l, width));
                }
            }
        }
        lines
    }

    pub fn render_frame(&self, width: u16, height: u16) -> String {
        let w = (width as usize).max(52);
        let h = (height as usize).max(16);
        let (glyph, state_desc) = self.dot_glyph();
        let header = format!(
            "{glyph} {} · {} · [{:?}/{:?}] · {}->{}  (/tab | y/n | /quit)",
            sanitize_terminal_text(self.runtime.profile.effective_name()),
            sanitize_terminal_text(&state_desc),
            self.runtime.profile.privacy_mode,
            self.runtime.profile.online_tier,
            sanitize_terminal_text(&self.runtime.source_lang),
            sanitize_terminal_text(&self.runtime.target_lang),
        );

        let left_w = (w * 60) / 100;
        let right_w = w.saturating_sub(left_w + 3);
        let body_rows = h.saturating_sub(5);

        let mut left_lines: Vec<String> = Vec::new();
        for (who, msg) in &self.transcript {
            let safe_who = sanitize_terminal_text(who);
            for (idx, line) in msg.lines().enumerate() {
                let prefix = if idx == 0 {
                    format!("{safe_who}: ")
                } else {
                    "  ".to_string()
                };
                left_lines.push(clip_text(
                    &format!("{prefix}{}", sanitize_terminal_text(line)),
                    left_w,
                ));
            }
        }
        if let Some(pending) = &self.runtime.pending_approval {
            left_lines.push(clip_text(
                &format!(
                    "[APPROVAL] {} (y=Allow / n=Deny)",
                    sanitize_terminal_text(&pending.summary)
                ),
                left_w,
            ));
        }

        let start = left_lines
            .len()
            .saturating_sub(body_rows)
            .saturating_sub(self.scroll);
        let visible_left: Vec<String> =
            left_lines.into_iter().skip(start).take(body_rows).collect();
        let right_lines = self.inspector_lines(right_w);

        let mut frame = String::new();
        frame.push_str(&clip_text(&header, w));
        frame.push('\n');
        frame.push_str(&"=".repeat(w));
        frame.push('\n');

        for row in 0..body_rows {
            let l = visible_left.get(row).map_or("", String::as_str);
            let r = right_lines.get(row).map_or("", String::as_str);
            frame.push_str(&format!("{l:<left_w$} | {r:<right_w$}\n"));
        }

        frame.push_str(&"-".repeat(w));
        frame.push('\n');
        frame.push_str(&clip_text(
            &format!("Status: {}", sanitize_terminal_text(&self.status_line)),
            w,
        ));
        frame.push('\n');
        frame.push_str(&clip_text(
            &format!("> {}", sanitize_terminal_text(&self.input)),
            w,
        ));
        frame
    }
}

fn clip_text(s: &str, max_chars: usize) -> String {
    let clean = sanitize_terminal_text(s);
    if clean.chars().count() <= max_chars {
        clean
    } else if max_chars > 1 {
        let mut out: String = clean.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    } else {
        clean.chars().take(max_chars).collect()
    }
}

struct AltScreenGuard;
impl Drop for AltScreenGuard {
    fn drop(&mut self) {
        print!("\x1b[?25h\x1b[?1049l");
        let _ = io::stdout().flush();
    }
}

pub(super) fn run_with_stdio<R: BufRead, W: Write>(
    args: &[String],
    mut reader: R,
    writer: &mut W,
    alt_screen: bool,
) -> UtResult<()> {
    let (rt, session_path) = build_runtime(args)?;
    let mut state = TuiState::new(rt, session_path);
    let _guard = if alt_screen {
        write!(writer, "\x1b[?1049h\x1b[2J\x1b[H")?;
        writer.flush()?;
        Some(AltScreenGuard)
    } else {
        None
    };

    loop {
        if alt_screen {
            write!(writer, "\x1b[H\x1b[2J{}", state.render_frame(100, 28))?;
        } else {
            writeln!(writer, "{}", state.render_frame(100, 28))?;
        }
        writer.flush()?;
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if !state.submit(&line)? {
            break;
        }
    }
    Ok(())
}

pub(super) fn run(args: &[String]) -> UtResult<()> {
    let stdin = io::stdin();
    let reader = io::BufReader::new(stdin.lock());
    let mut stdout = io::stdout();
    run_with_stdio(args, reader, &mut stdout, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;
    use ut_engine::harness::AbilityId;
    use ut_store::UtStore;

    #[test]
    fn tui_renders_all_visual_states_tabs_and_approval_banner() {
        let store = UtStore::open_in_memory().expect("db");
        let rt = HarnessRuntime::new(
            "rail",
            "en",
            "de",
            "fake",
            PathBuf::from("translator"),
            Some(store),
        )
        .expect("rt");
        let mut state = TuiState::new(rt, None);

        // Remember a fact & verify Memory pane + Tree pane + Abilities pane
        state
            .submit("/remember Platform | preferred_de | Gleis")
            .expect("remember");
        let abilities_view = state.render_frame(100, 30);
        assert!(abilities_view.contains("[Abilities]"));
        assert!(abilities_view.contains("Check Quality"));

        state.next_tab();
        let memory_view = state.render_frame(100, 30);
        assert!(memory_view.contains("[Memory]"));
        assert!(memory_view.contains("Platform preferred_de Gleis"));

        state.next_tab();
        let tree_view = state.render_frame(100, 30);
        assert!(tree_view.contains("[Tree]"));
        assert!(tree_view.contains("n-1"));

        // Sanitize untrusted ANSI escapes
        state
            .transcript
            .push(("Untrusted".into(), "\x1b[31mFAKE_ESCAPE\x1b[0m".into()));
        let sanitized = state.render_frame(100, 30);
        assert!(!sanitized.contains('\x1b'));
        assert!(sanitized.contains("FAKE_ESCAPE"));

        // Check every visual state dot & status
        for vs in [
            AgentVisualState::Idle,
            AgentVisualState::Listening { level: 0.5 },
            AgentVisualState::Thinking {
                detail: "Routing".into(),
            },
            AgentVisualState::UsingTool {
                ability: AbilityId::Check,
                detail: "Bindings".into(),
            },
            AgentVisualState::AwaitingApproval {
                approval_id: "apr-1".into(),
                ability: AbilityId::OnlineLookup,
                summary: "Query jisho.org".into(),
            },
            AgentVisualState::Speaking { level: 0.8 },
        ] {
            state.runtime.visual_state = vs;
            let frame = state.render_frame(100, 30);
            assert!(frame.contains("Translator"));
        }

        // Approval card shows up in OnlineTier::Ask
        state.submit("/online ask").expect("ask");
        state
            .submit("/lookup https://en.wiktionary.org/wiki/test")
            .expect("lookup gated");
        let apr_frame = state.render_frame(100, 30);
        assert!(apr_frame.contains("[APPROVAL]"));

        // /clear wipes & zeroes prior TUI transcript lines cleanly
        state.submit("/clear").expect("clear");
        assert_eq!(state.transcript.len(), 1);
        let cleared_frame = state.render_frame(100, 30);
        assert!(!cleared_frame.contains("FAKE_ESCAPE"));
    }

    #[test]
    fn tui_isolates_scoped_tkg_remember_and_retract_and_respects_reduced_motion() {
        let dir = std::env::temp_dir().join(format!("ut-tui-tkg-{}", ut_core::JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let db_path = dir.join("tui-tkg.utdb");
        let db_str = db_path.to_str().expect("db str").to_string();

        let (rt_rail, _) = build_runtime(&[
            "--project".into(),
            "rail".into(),
            "--db".into(),
            db_str.clone(),
            "--backend".into(),
            "fake".into(),
        ])
        .expect("rail rt");
        let (rt_other, _) = build_runtime(&[
            "--project".into(),
            "other".into(),
            "--db".into(),
            db_str,
            "--backend".into(),
            "fake".into(),
        ])
        .expect("other rt");

        let mut rail = TuiState::new(rt_rail, None);
        let mut other = TuiState::new(rt_other, None);

        // Remember inside `rail`, verify Memory pane isolation from `other`
        rail.submit("/remember Platform | preferred_de | Gleis")
            .expect("rail remember");
        rail.submit("/tab").expect("rail memory tab");
        other.submit("/tab").expect("other memory tab");

        let rail_mem = rail.render_frame(100, 30);
        assert!(rail_mem.contains("Scope: project:rail"), "{rail_mem}");
        assert!(
            rail_mem.contains("Platform preferred_de Gleis"),
            "{rail_mem}"
        );

        let other_mem = other.render_frame(100, 30);
        assert!(other_mem.contains("Scope: project:other"), "{other_mem}");
        assert!(other_mem.contains("(No active TKG edges)"), "{other_mem}");
        assert!(!other_mem.contains("Gleis"), "{other_mem}");

        // Add independent edge in `other`
        other
            .submit("/remember Platform | preferred_de | Bahnsteig")
            .expect("other remember");
        let other_mem2 = other.render_frame(100, 30);
        assert!(
            other_mem2.contains("Platform preferred_de Bahnsteig"),
            "{other_mem2}"
        );

        // Retract `rail` edge and verify `other` stays completely intact
        let rail_edge_id = rail
            .runtime
            .active_tkg(None, "Platform", 8)
            .expect("rail edges")[0]
            .edge_id
            .clone();
        rail.submit(&format!("/retract {rail_edge_id}"))
            .expect("retract");
        let rail_after = rail.render_frame(100, 30);
        assert!(rail_after.contains("(No active TKG edges)"), "{rail_after}");
        let other_after = other.render_frame(100, 30);
        assert!(
            other_after.contains("Platform preferred_de Bahnsteig"),
            "{other_after}"
        );

        // Reduced motion disables pulse dot animation across ticks
        rail.runtime.profile.reduced_motion = true;
        for vs in [
            AgentVisualState::Idle,
            AgentVisualState::Listening { level: 0.6 },
            AgentVisualState::Thinking {
                detail: "Routing".into(),
            },
            AgentVisualState::UsingTool {
                ability: AbilityId::Check,
                detail: "Bindings".into(),
            },
            AgentVisualState::Speaking { level: 0.8 },
        ] {
            rail.runtime.visual_state = vs;
            let mut glyphs = Vec::new();
            for tick in 0..4 {
                rail.tick = tick;
                glyphs.push(rail.dot_glyph().0);
            }
            assert_eq!(glyphs, vec!["●", "●", "●", "●"]);
        }

        drop((rail, other));
        fs::remove_dir_all(&dir).expect("remove TUI database fixtures");
    }

    #[test]
    fn tui_ephemeral_runner_writes_zero_bytes_to_disk() {
        let dir = std::env::temp_dir().join(format!("ut-tui-eph-{}", ut_core::JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        let db = dir.join("must-not-exist.utdb");
        let session = dir.join("must-not-exist.jsonl");
        let args = vec![
            "--ephemeral".into(),
            "--from".into(),
            "en".into(),
            "--to".into(),
            "de".into(),
            "--backend".into(),
            "fake".into(),
            "--db".into(),
            db.to_str().expect("db").into(),
            "--session".into(),
            session.to_str().expect("session").into(),
        ];
        let input = Cursor::new(
            "/remember secret | note | test\n/retract edge-1\n/online ask\n/lookup https://en.wiktionary.org/wiki/test\n/tab\n/clear\n/quit\n",
        );
        let mut out = Vec::new();
        run_with_stdio(&args, input, &mut out, false).expect("tui ephemeral runner");

        let rendered = String::from_utf8(out).expect("utf8");
        assert!(rendered.contains("Ephemeral"), "{rendered}");
        assert!(
            rendered.contains("Paranoid Ephemeral: TKG locked."),
            "{rendered}"
        );
        let entries: Vec<_> = fs::read_dir(&dir)
            .expect("read_dir")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect");
        assert_eq!(
            entries.len(),
            0,
            "TUI --ephemeral must write zero SQLite/WAL/SHM/JSONL bytes, found: {entries:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

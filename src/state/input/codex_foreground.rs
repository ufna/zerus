//! A Codex process can keep finished tasks open for days. Process ownership
//! alone does not identify the conversation that will receive Enter. For a
//! fresh working-turn send only, ask the native TUI which session is visible.
//! Never read an ID from transcript text, a title, a path or a previous probe.
use super::*;
use backend::{Key, TerminalBackend};
use std::time::Instant;

const WINDOW: Duration = Duration::from_millis(1200);
const CLOSE_WINDOW: Duration = Duration::from_secs(2);
const MAX_SCREEN: usize = 512 * 1024;
const COMMAND: &str = "/status";

fn suggestion(screen: &str, y: usize) -> bool {
    let rows: Vec<_> = screen.lines().collect();
    rows.get(y).is_some_and(|r| r.trim() == "› /status")
        && rows[..y.min(rows.len())].iter().rev().take(5).any(|line| {
            line.split_whitespace().eq(
                "› /status show current session configuration and token usage".split_whitespace(),
            )
        })
}

// Bound parsing to the active popup at the bottom of the screen. A title
// containing "Session:" or a quoted panel above the composer is not an ID.
fn panel(screen: &str) -> Option<Vec<&str>> {
    let mut rows: Vec<_> = screen
        .lines()
        .rev()
        .take(32)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .collect();
    let footer = rows.first()?;
    if !footer.starts_with("←/→ tabs")
        || !footer.ends_with("esc close")
        || !footer.contains("copy all")
    {
        return None;
    }
    let start = rows
        .iter()
        .position(|r| r.starts_with(">_ Session status "))?;
    rows.truncate(start);
    rows.reverse();
    if !rows
        .first()?
        .split_whitespace()
        .eq(["Overview", "Configuration", "Session"])
    {
        return None;
    }
    Some(rows)
}

fn overview(screen: &str) -> bool {
    panel(screen).is_some_and(|rows| {
        rows.iter().any(|r| r.starts_with("Model:"))
            && !rows.iter().any(|r| r.starts_with("Session:"))
    })
}

fn session_id(screen: &str) -> Option<&str> {
    let rows = panel(screen)?;
    let mut ids = rows
        .iter()
        .filter_map(|s| s.strip_prefix("Session:").map(str::trim));
    let id = ids.next()?;
    (ids.next().is_none()
        && uuid::Uuid::parse_str(id).is_ok_and(|v| !v.is_nil() && v.to_string() == id)
        && rows.iter().any(|r| r.starts_with("Collaboration mode:")))
    .then_some(id)
}

fn unattended(record: &Value, terminal: &dyn TerminalBackend) -> bool {
    terminal.last_client_input(terminal_name(record)) == Some(None)
}

fn read_panel(
    record: &Value,
    terminal: &dyn TerminalBackend,
    until: Instant,
    accept: impl Fn(&str, usize) -> bool,
) -> Option<String> {
    let claim = backend::InputClaim {
        pane: string(record, "pane"),
        name: terminal_name(record),
        run_id: string(record, "run_id"),
        agent: "codex",
        pid: record["pid"].as_u64(),
    };
    while Instant::now() < until {
        let state = terminal.input_state(&claim).ok()?;
        let bytes = terminal
            .capture_until(claim.pane, backend::Capture::Plain, until, MAX_SCREEN)
            .ok()?;
        let screen = String::from_utf8(bytes).ok()?;
        if accept(&screen, state.cursor_y.parse().ok()?) {
            let after = terminal.input_state(&claim).ok()?;
            if state.cursor_x == after.cursor_x && state.cursor_y == after.cursor_y {
                return Some(screen);
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    None
}

fn probe(
    record: &Value,
    queue: &codex_queue::Queue,
    terminal: &dyn TerminalBackend,
) -> Option<bool> {
    let pane = string(record, "pane");
    let until = Instant::now() + WINDOW;
    // A compact layout may hide the completion or truncate the tab strip.
    // Do not even start the command below the standard 80x24 pane size.
    let size = terminal
        .pane_info_until(
            backend::Target::Pane(pane),
            &[backend::PaneField::Width, backend::PaneField::Height],
            until,
        )
        .ok()?;
    let (width, height) = size.pair()?;
    if width.parse::<u32>().ok()? < 80 || height.parse::<u32>().ok()? < 24 {
        return None;
    }
    let send = |keys: &[Key]| {
        if Instant::now() >= until || !unattended(record, terminal) {
            return None;
        }
        queue.verify().ok()?;
        terminal.send(pane, keys).ok()
    };
    send(&[Key::Literal(COMMAND)])?;
    // Let Codex's burst suppression end. Never press Enter over a changed draft.
    std::thread::sleep(Duration::from_millis(160));
    read_panel(record, terminal, until, suggestion)?;
    send(&[Key::Named("Enter")])?;
    // Reserve time to close a recognized popup even when the ID is elided.
    let inspect_until = until - Duration::from_millis(300);
    let shown = read_panel(record, terminal, inspect_until, |screen, _| {
        overview(screen)
    })
    .and_then(|_| {
        send(&[Key::Named("Right"), Key::Named("Right")])?;
        read_panel(record, terminal, inspect_until, |screen, _| {
            session_id(screen).is_some()
        })
    });
    let id = shown.as_deref().and_then(session_id);
    // Only close our recognized overlay. Escape on the main screen stops work.
    read_panel(record, terminal, until, |screen, _| {
        panel(screen).is_some() && (id.is_none() || session_id(screen) == id)
    })?;
    send(&[Key::Named("Escape")])?;
    // Busy Codex can take a full second to redraw after Escape, independent
    // of the time spent opening the panel. Only observe during this window.
    // Repeating Escape would interrupt the turn once the popup disappears.
    let close_until = Instant::now() + CLOSE_WINDOW;
    read_panel(record, terminal, close_until, |screen, y| {
        panel(screen).is_none() && screen.lines().nth(y).and_then(codex_prompt).is_some()
    })?;
    Some(id == Some(string(record, "conversation_id")))
}

/// Retain the checked process and history objects until Enter. This witness
/// cannot authorize stop, settings, a later send or a retry.
pub(super) struct Foreground {
    queue: codex_queue::Queue,
    visible_at: Instant,
}

impl Foreground {
    pub(super) fn recheck(&self, record: &Value, empty: bool) -> Result<()> {
        let terminal = backend::current();
        self.queue.verify()?;
        if self.visible_at.elapsed() > WINDOW
            || !unattended(record, terminal)
            || codex_queue::has_earlier(record) != Ok(false)
        {
            return Err("Codex foreground changed. Check Terminal before sending again.".into());
        }
        terminal_check_on(record, empty, true, terminal)
    }
}

pub(super) fn select(
    record: &Value,
    mode: SendMode,
    answer: bool,
    queue: &mut Option<codex_queue::Queue>,
) -> Option<Foreground> {
    let prepared = queue.as_ref()?;
    let terminal = backend::current();
    if !cfg!(any(target_os = "linux", target_os = "macos"))
        || !prepared.status_panel
        || !codex_tasks::multiple(record)
        || codex_tasks::unresolved(record)
        || (!answer && !matches!(mode, SendMode::Ordinary | SendMode::CodexOrderedTurn))
        || !codex_working_turn(record)
        || record["phase"] == "compacting"
        || input_unconfirmed(record)
        || !unattended(record, terminal)
        || codex_queue::has_earlier(record) != Ok(false)
        || input_queue::codex_waiting(record) != Ok(false)
        || (!answer
            && codex_questions::foreground_clear(record, read_marks::question_budget()) != Ok(true))
        || checked_send_gate(record).is_err()
        || probe(record, prepared, terminal) != Some(true)
        || checked_send_gate(record).is_err()
        || !unattended(record, terminal)
        || codex_queue::has_earlier(record) != Ok(false)
    {
        return None;
    }
    Some(Foreground {
        queue: queue.take()?,
        visible_at: Instant::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";

    fn popup(body: &str) -> String {
        format!("  >_ Session status           v0.180.0\n   Overview    Configuration   Session\n\n{body}\n\n  ←/→ tabs · ↑/↓/j/k select · c copy all · esc close\n\n")
    }

    #[test]
    fn only_a_single_full_native_session_field_in_the_active_tab_identifies_the_recipient() {
        let body = format!(
            "  Thread name: Session: {ID}\n  Collaboration mode: Default\n  Session:  {OTHER}"
        );
        let panel = popup(&body);
        assert_eq!(session_id(&panel), Some(OTHER));
        assert_eq!(session_id(&format!("Session: {ID}\n{panel}")), Some(OTHER));
        assert_eq!(
            session_id(&format!("{panel}› Ask Codex to do anything\n")),
            None
        );
        assert_eq!(
            session_id(&popup(&format!("{body}\n  Session: {ID}"))),
            None
        );
        assert_eq!(session_id(&panel.replace(OTHER, "22222222-…")), None);
        assert_eq!(session_id(&panel.replace("esc close", "")), None);
        assert!(!overview(&panel));
        let initial = popup("  Model:  GPT-6 Astra");
        assert!(overview(&initial));
        assert_eq!(session_id(&initial), None);
    }

    #[test]
    fn enter_requires_the_exact_command_and_its_active_completion() {
        let text = "› /status    show current session configuration and token usage\n  /statusline\n\n› /status\n";
        assert!(suggestion(text, 3));
        assert!(!suggestion(text, 0));
        assert!(!suggestion(
            &text.replace("› /status\n", "› /status X\n"),
            3
        ));
        assert!(!suggestion("› /status\n", 0));
        assert!(!suggestion(text, usize::MAX));
    }
}

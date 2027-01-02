//! Claude can stop for an auto mode decision during tool use without a
//! permission hook. These unnumbered panels are evidence of a wait only.
//! Keep them out of the chooser, answer, and acknowledgement parsers.
use super::*;

const TITLE: &str = "Auto mode can't check actions in this session";
const MODE_KEYS: &str = "enter to stay in auto mode · shift+tab to leave for accept edits mode and stop · esc to cancel";
const BASH_KEYS: &str = "tab to amend · esc to cancel";
const WARNING: &str =
    "Auto mode can't check actions in this session, so this one needs your approval";

enum Decision<'a> {
    Mode(Vec<&'a str>),
    Bash(Vec<&'a str>),
}

fn warning(rows: &[&str]) -> bool {
    let (message, timer) = rows.split_at(
        rows.iter()
            .position(|r| r.starts_with("⚠ "))
            .unwrap_or(rows.len()),
    );
    let mut parts = Vec::new();
    for row in message.iter().filter(|r| !r.is_empty() && **r != "│") {
        let Some(part) = row.strip_prefix("│ ") else {
            return false;
        };
        parts.push(part);
    }
    parts.join(" ") == WARNING && (timer.is_empty() || countdown(&label(&timer.join(" "))))
}

/// Return only the kind of decision and rows that distinguish the request.
/// The transcript, highlight and key hints never enter its identity.
fn panel(screen: &str) -> Option<Decision<'_>> {
    let rows: Vec<_> = screen.lines().map(str::trim).collect();
    let top = rows.iter().rposition(|r| rule(r, '─'));
    let rows = &rows[top.map_or(0, |i| i + 1)..];
    let (keys, end) = footer(rows);
    let folded = keys > 0 && fold(rows[keys - 1]);
    if keys == 0 || !(folded || rows[keys - 1].is_empty()) {
        return None;
    }
    let hint = rows[keys..end].join(" ");
    let panel = &rows[..last_row(&rows[..keys - usize::from(folded)])];
    match panel {
        [TITLE, "", first, ..]
            if !folded
                && top.is_some()
                && hint == MODE_KEYS
                && (first.starts_with("Auto mode's safety check runs on the server.")
                    || first.starts_with("Auto mode's safety check runs on the server,")
                    || first.starts_with(
                        "CLAUDE_CODE_AUTO_MODE_SERVER turns off auto mode's safety check",
                    ))
                && !panel.iter().any(|r| r.contains('❯') || fold(r)) =>
        {
            Some(Decision::Mode(panel.to_vec()))
        }
        [body @ .., "", "Do you want to proceed?", no, yes]
            if hint == BASH_KEYS && matches!((*no, *yes), ("❯ No", "Yes") | ("No", "❯ Yes")) =>
        {
            let last = body.iter().rposition(|r| rule(r, '╌'))?;
            if !warning(&body[last + 1..]) {
                return None;
            }
            // In a short pane only the tail of the command may be visible.
            // Still require its closing fence and the entire native decision.
            // With a visible top rule require a complete Bash panel.
            let prefix = &body[..last];
            let command = if let Some(first) = prefix.iter().position(|r| rule(r, '╌')) {
                let header = &prefix[..first];
                if ((top.is_some() || header.len() > 1)
                    && !header.first().is_some_and(|r| bash_title(r)))
                    || header.iter().any(|r| r.contains('❯') || fold(r))
                {
                    return None;
                }
                &prefix[first + 1..]
            } else if top.is_none() {
                prefix
            } else {
                return None;
            };
            // At 80 columns Claude 2.1.353 prints a short command on
            // one plain row. Wrapped commands have a gutter on every row.
            let single = top.is_some() && matches!(command, [row] if !row.is_empty());
            if !single
                && ((top.is_some() && command.is_empty())
                    || !command.iter().all(|r| *r == "│" || r.starts_with("│ ")))
            {
                return None;
            }
            Some(Decision::Bash(command.to_vec()))
        }
        _ => None,
    }
}

fn tools<'a>(original: &Value, live: &'a Value) -> Option<&'a serde_json::Map<String, Value>> {
    // A delayed agent_needs_input or permission_prompt Notification can
    // change tool to input without changing the pending turn or its panel.
    if live["agent"] != "claude"
        || !matches!(string(live, "phase"), "tool" | "input")
        || live["activity"] != "busy"
        || live["main_done"] == true
        || live.get("exited_at").is_some()
        || live.get("session_end").is_some()
        || !live["pending_approval"].is_null()
        || live["pending_questions"]
            .as_object()
            .is_some_and(|q| !q.is_empty())
        || children::overflow(live)
        || children::entries(live).next().is_some()
        || string(live, "run_id").is_empty()
        || string(live, "conversation_id").is_empty()
        || !string(live, "error").is_empty()
        || pause_active(live)
        || ["phase", "turn_started", "active_tools", "pending_approval"]
            .iter()
            .any(|key| original[*key] != live[*key])
    {
        return None;
    }
    live["active_tools"]
        .as_object()
        .filter(|tools| !tools.is_empty())
}

pub(super) fn resumed(original: &Value, live: &Value, screen: &str) -> bool {
    live["phase"] == "input"
        && tools(original, live).is_some_and(|tools| {
            tools.values().all(|tool| {
                let name = string(tool, "name");
                !name.is_empty() && !question_tool(name)
            })
        })
        && public_live_screen(screen)
}

pub(super) fn card(original: &Value, live: &Value, screen: &str) -> Option<Value> {
    let tools = tools(original, live)?;
    let decision = panel(screen)?;
    // A neighbouring tool can finish while this panel is waiting. Use the
    // latest relevant tool, just as the activity projection does. The last
    // attention_started may belong to a previous question.
    let (tool_id, tool) = tools
        .iter()
        .filter(|(_, t)| !matches!(decision, Decision::Bash(_)) || t["name"] == "Bash")
        .max_by(|(_, a), (_, b)| {
            a["started"]
                .as_f64()
                .unwrap_or_default()
                .total_cmp(&b["started"].as_f64().unwrap_or_default())
        })?;
    let (summary, rows) = match decision {
        Decision::Mode(rows) => ("Claude needs an auto mode decision", rows),
        Decision::Bash(rows) => ("Claude needs approval for a Bash command", rows),
    };
    let created = if tool["started"].is_number() {
        &tool["started"]
    } else {
        &live["last_event_at"]
    };
    // The panel may contain a private endpoint or a command with credentials.
    // Only the digest reaches the card, never those rows or the tool IDs.
    let hash = format!(
        "{:x}",
        Sha256::digest(
            json!([
                live["run_id"],
                live["conversation_id"],
                live["pane"],
                live["pid"],
                live["process_start"],
                live["turn_started"],
                tool_id,
                rows
            ])
            .to_string()
        )
    );
    Some(terminal_choice_card(
        live,
        &hash,
        summary,
        "",
        Vec::new(),
        created.clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Claude Code 2.1.353 at 80 columns. Private text is synthetic.
    const MODE: &str = "────────────────────────────────────────
 Auto mode can't check actions in this session

 Auto mode's safety check runs on the server. Your requests go through
 private.example.com, and the check isn't getting through.

 enter to stay in auto mode · shift+tab to leave for accept edits mode and
 stop · esc to cancel
";
    const BASH: &str = "────────────────────────────────────────
 Bash command
 Run shell command
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 │ printf private
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 │ Auto mode can't check actions in this session, so this one needs your
 │ approval

 Do you want to proceed?
 ❯ No
   Yes

 tab to amend · esc to cancel
";

    fn record() -> Value {
        json!({"agent":"claude","phase":"tool","activity":"busy","turn_started":10,
            "run_id":"run","conversation_id":"conversation","pane":"%2","pid":42,
            "process_start":"start","active_tools":{"private-use":{"name":"Bash"}}})
    }

    #[test]
    fn both_panels_are_terminal_only_even_with_a_matching_command() {
        let r = record();
        for screen in [MODE, BASH] {
            let q = card(&r, &r, screen).unwrap();
            let mut notified = r.clone();
            notified["phase"] = json!("input");
            let late = card(&notified, &notified, screen).unwrap();
            assert_eq!(late["question_id"], q["question_id"]);
            assert_eq!(late["can_answer"], false);
            notified["active_tools"] = json!({});
            assert!(card(&notified, &notified, screen).is_none());
            assert_eq!(q["source"], "claude_terminal_choice");
            assert_eq!(q["can_answer"], false);
            assert_eq!(q["answer_transport"], "");
            assert_eq!(q["questions"][0]["body"], "");
            assert_eq!(q["questions"][0]["options"], json!([]));
            assert_eq!(q["questions"][0]["allow_other"], false);
            assert!(!q.to_string().contains("private"));
            assert!(!public_live_screen(screen));
            assert!(!visible(screen));
            let mut hook = r.clone();
            hook["phase"] = json!("approval");
            hook["pending_approval"] =
                json!({"tool_name":"Bash","tool_input":{"command":"printf private"}});
            assert!(card(&hook, &hook, screen).is_none());
            assert!(snapshot(&hook, screen).is_none());
            assert!(!channel::shown(&hook, screen));
        }
    }

    #[test]
    fn identity_tracks_the_tool_turn_and_command_but_not_timers_or_highlight() {
        let r = record();
        let id = |r: &Value, screen: &str| card(r, r, screen).unwrap()["question_id"].clone();
        let bash = id(&r, BASH);
        assert_ne!(bash, id(&r, MODE));
        assert_ne!(
            bash,
            id(&r, &BASH.replace("printf private", "printf changed"))
        );
        assert_eq!(bash, id(&r, &BASH.replace("❯ No\n   Yes", "  No\n ❯ Yes")));
        assert_eq!(bash, id(&r, &format!("Elapsed 15s\n{BASH}")));
        assert_eq!(
            id(&r, MODE),
            id(&r, &MODE.replace("and\n stop", "and stop"))
        );
        for (key, value) in [
            ("run_id", json!("other")),
            ("conversation_id", json!("other")),
            ("turn_started", json!(20)),
            ("active_tools", json!({"other":{"name":"Bash"}})),
        ] {
            let mut changed = r.clone();
            changed[key] = value;
            assert_ne!(bash, id(&changed, BASH));
        }
    }

    #[test]
    fn only_a_current_tool_turn_can_wait_here() {
        let r = record();
        for (key, value) in [
            ("phase", json!("idle")),
            ("activity", json!("idle")),
            ("phase", json!("working")),
            ("agent", json!("other")),
            ("error", json!("failed")),
            ("main_done", json!(true)),
            ("exited_at", json!(25)),
            ("session_end", json!(25)),
            ("run_id", json!("")),
            ("conversation_id", json!("")),
            ("pending_approval", json!({})),
            ("active_tools", json!({})),
        ] {
            let mut changed = r.clone();
            changed[key] = value;
            assert!(card(&changed, &changed, MODE).is_none(), "{key}");
        }
        let mut changed = r.clone();
        changed["turn_started"] = json!(20);
        assert!(card(&r, &changed, MODE).is_none());
        changed["active_tools"] = json!({"other":{"name":"Read"}});
        assert!(card(&changed, &changed, BASH).is_none());
    }

    #[test]
    fn tall_and_multiline_commands_need_the_complete_decision_but_no_resize() {
        let r = record();
        let short = BASH.replace("│ printf private", "python3 -IB check.py private");
        let q = card(&r, &r, &short).unwrap();
        assert_eq!(q["can_answer"], false);
        assert!(!q.to_string().contains("private"));
        let multi = BASH.replace("printf private", "echo '❯'\n │\n │ printf private");
        let tall = multi.split_once("echo '❯'\n").unwrap().1;
        let timer = multi.replace("│ approval", "│ approval\n\n ⚠ Claude Code will automatically block this request in 1:05,\n to avoid holding up an unattended session");
        for screen in [
            &multi[..],
            tall,
            &timer,
            &BASH.replace("Bash command", "Bash command · from the check agent"),
        ] {
            let shown = card(&r, &r, screen).unwrap();
            assert_eq!(shown["can_answer"], false);
            assert!(!shown.to_string().contains("private"));
            assert!(snapshot(&r, screen).is_none());
        }
        assert_eq!(card(&r, &r, &multi), card(&r, &r, &timer));
        for invalid in [
            tall.replace("│ approval", ""),
            tall.replace("❯ No", "No"),
            tall.replace("esc to cancel", "esc to skip"),
            format!("{tall}\n❯"),
            timer.replace("block this request", "amend this request"),
        ] {
            assert!(card(&r, &r, &invalid).is_none());
        }
    }

    #[test]
    fn old_attention_and_finishing_an_unrelated_tool_do_not_reorder_the_card() {
        let mut r = record();
        r["attention_started"] = json!(1);
        r["last_event_at"] = json!(20);
        for screen in [BASH, MODE] {
            let mut r = r.clone();
            assert_eq!(card(&r, &r, screen).unwrap()["created_at"], 20);
            r["active_tools"]["private-use"]["started"] = json!(15);
            let q = card(&r, &r, screen).unwrap();
            assert_eq!(q["created_at"], 15);
            r["active_tools"]["parallel"] = json!({"name":"Read","started":12});
            assert_eq!(q, card(&r, &r, screen).unwrap());
        }
    }

    #[test]
    fn only_a_mode_explanation_with_the_expected_footer_matches() {
        let r = record();
        for message in [
            "Auto mode's safety check runs on the server, and it isn't running for this session.",
            "CLAUDE_CODE_AUTO_MODE_SERVER turns off auto mode's safety check.",
        ] {
            let s = MODE.replace("Auto mode's safety check runs on the server.", message);
            assert_eq!(card(&r, &r, &s).unwrap()["can_answer"], false);
        }
    }

    #[test]
    fn a_terminal_answer_clears_the_hint_only_on_a_verified_running_tool() {
        let screen = include_str!("../../../tests/fixtures/claude-approval-running.txt");
        let mut r = record();
        r["phase"] = json!("input");
        assert!(resumed(&r, &r, screen));
        for pending in [MODE, BASH, "", "❯", "unknown panel"] {
            assert!(!resumed(&r, &r, pending));
        }
        for (key, value) in [
            ("pending_approval", json!({"tool_name":"Bash"})),
            ("pending_questions", json!({"other": {}})),
            ("active_tools", json!({})),
            (
                "active_tools",
                json!({"q":{"name":"AskUserQuestion"}, "b":{"name":"Bash"}}),
            ),
            ("main_done", json!(true)),
        ] {
            let mut other = r.clone();
            other[key] = value;
            assert!(!resumed(&other, &other, screen));
        }
        let mut other = r.clone();
        other["turn_started"] = json!(22);
        assert!(!resumed(&r, &other, screen));
    }

    #[test]
    fn folded_bash_at_eighty_by_twenty_four_keeps_its_identity() {
        // Claude Code 2.1.353. The title and command start were offscreen.
        let r = record();
        let tail = BASH.split_once(" │ printf").unwrap().1;
        let shown = format!(" │ printf{tail}");
        let plain = card(&r, &r, &shown).unwrap();
        for separator in ["\n", "\n\n"] {
            let folded = shown.replace(
                "Yes\n\n tab",
                &format!("Yes{separator} ↑ 10 more lines\n tab"),
            );
            assert_eq!(plain, card(&r, &r, &folded).unwrap());
            assert!(card(&r, &r, &folded.replace("↑ 10 more lines", "extra option")).is_none());
            assert!(!resumed(&r, &r, &folded));
        }
    }

    #[test]
    fn quoted_or_changed_panels_do_not_claim_attention() {
        let r = record();
        for screen in [MODE, BASH] {
            for invalid in [
                screen.replace("esc to cancel", "esc to skip"),
                format!("{screen}\n────────────────────────\n❯ \n────────────────────────\n? for shortcuts"),
                format!("{screen}More output"),
            ] {
                assert!(card(&r, &r, &invalid).is_none(), "{invalid}");
            }
        }
        for invalid in [
            MODE.split_once('\n').unwrap().1.to_owned(),
            MODE.replace("shift+tab to leave", "shift+tab to stay"),
            MODE.replace("Auto mode's safety", "A quoted safety"),
            MODE.replace("Auto mode can't", "❯ Auto mode can't"),
            BASH.replace("Bash command", "Other command"),
            BASH.replace("│ approval", "approval"),
            BASH.replace("│ printf private", "printf private\nmore"),
            BASH.replace("❯ No", "  No"),
            BASH.replace("  Yes", "❯ Yes"),
            BASH.replace("  Yes", "  Yes, always"),
            BASH.replace("Do you want to proceed?", "Do you want to continue?"),
        ] {
            assert!(card(&r, &r, &invalid).is_none(), "{invalid}");
        }
    }
}

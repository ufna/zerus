use super::*;
use crate::state::kimi_tui_choice;
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const RULE: &str = "────────────────────────────────────────────────────";
/// A committed screen without its color escapes: the parser reads plain text.
fn fixture(name: &str) -> String {
    unstyled(&std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap())
}
fn unstyled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\x1b') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        // A CSI sequence runs from `[` to its final byte, `@` to `~`.
        let Some(sequence) = rest.strip_prefix('[') else { break };
        match sequence.find(|c: char| ('@'..='~').contains(&c)) {
            Some(end) => rest = &sequence[end + 1..],
            None => break,
        }
    }
    out.push_str(rest);
    out
}
fn lines(text: &str) -> Vec<String> { text.lines().map(String::from).collect() }
fn labels(frame: &Frame) -> Vec<String> { frame.options.iter().map(|option| option.label.clone()).collect() }

/// What a rule test compares in a frame.
#[derive(Debug, PartialEq)]
struct Shape {
    kind: Kind,
    title: String,
    body: Vec<String>,
    labels: Vec<String>,
    selected: Option<usize>,
    hint: Option<String>,   // canonical bindings
    multi: bool,
    editor: bool,
    sectioned: bool,
}
fn shape(frame: &Frame) -> Shape {
    Shape {
        kind: frame.kind,
        title: frame.title.clone(),
        body: frame.body.clone(),
        labels: frame.options.iter().map(|option| option.label.clone()).collect(),
        selected: frame.selected,
        hint: frame.hint.as_ref().map(|hint| hint.canonical()),
        multi: frame.multi,
        editor: frame.editor,
        sectioned: frame.sectioned,
    }
}
fn choice(title: &str, body: &str, labels: &str, selected: usize, hint: &str) -> Shape {
    Shape {
        kind: Kind::Choice,
        title: title.into(),
        body: lines(body),
        labels: lines(labels),
        selected: Some(selected),
        hint: (!hint.is_empty()).then(|| hint.to_owned()),
        multi: false,
        editor: false,
        sectioned: false,
    }
}

const LIMITS: &str = "claude-usage-limit-2.1.341.txt";
const LIMITS_LABELS: &str = "Ask your admin for more usage
Stop and wait for limit to reset
Wait here, then continue automatically at Dec 16, 12:44am";

#[test]
fn a_numbered_choice_under_its_rule_is_a_complete_frame() {
    let frame = parse("claude", &fixture(LIMITS)).unwrap();
    assert_eq!(shape(&frame), choice("What do you want to do?", "", LIMITS_LABELS, 0, "enter:confirm · esc:cancel"));
    assert!(frame.complete);
    assert_eq!(frame.options[0].description, Vec::<String>::new());
    assert_eq!(frame.options[1].description, Vec::<String>::new());
}
#[test]
fn the_frame_starts_at_the_nearest_rule_above_the_options() {
    // Startup notices and launcher output stand above the rule: none of them is the frame.
    let frame = parse("claude", &fixture(LIMITS)).unwrap();
    assert_eq!((frame.title.as_str(), frame.body.len()), ("What do you want to do?", 0));
    // A status label printed inside the rule does not hide it.
    let labelled = fixture(LIMITS).replacen(&"▔".repeat(40), &format!("{}  retrying ▔{}", "▔".repeat(20), "▔".repeat(20)), 1);
    assert_eq!(shape(&parse("claude", &labelled).unwrap()), shape(&frame));
}
#[test]
fn a_screen_with_a_control_character_or_over_the_bound_is_no_frame() {
    let screen = fixture(LIMITS);
    assert!(parse("claude", &format!("\x1b[2J{screen}")).is_none());
    assert!(parse("claude", &format!("{screen}\x1b[2J")).is_none());
    assert!(parse("claude", &"a".repeat(kimi_tui_choice::PLAIN_SCREEN_LIMIT + 1)).is_none());
    assert_eq!(shape(&parse("claude", &format!("{screen}\t")).unwrap()), shape(&parse("claude", &screen).unwrap()));
}
#[test]
fn only_claude_has_a_layout() {
    for agent in ["codex", "kimi", ""] {
        assert!(parse(agent, &fixture(LIMITS)).is_none());
    }
}
const PAUSED: &str = "⏺ Opus 5.5's safeguards stopped the response above · continuing once with that noted\n\n────────────────────────────────────────────────────────────\n Session paused\n\n  Opus 5.5's safeguards flagged this session. Edit and retry, or\n  continue with Opus 4.8.\n\n  Details: `[cyber]`\n\n  ❯ 1. Switch to Opus 4.8\n    2. Edit prompt and retry with Opus 5.5\n\n✻ Waiting for API response · will retry in 2m 40s · check your network\n";
const IDLE: &str = "⏺ Done.\n\n────────────────────────────────────────────────────────────\n❯ 1. first draft item\n  2. second draft item\n────────────────────────────────────────────────────────────\n  ⏵⏵ bypass permissions on\n";
fn hinted(hint: &str) -> String { fixture(LIMITS).replace("  enter to confirm · esc to cancel", hint) }
fn plain() -> Shape { choice("What do you want to do?", "", LIMITS_LABELS, 0, "enter:confirm · esc:cancel") }

#[test]
fn a_hint_wrapped_onto_three_rows_is_one_hint() {
    for hint in ["  enter to confirm · esc\n  to cancel", "  enter to confirm ·\n  esc to cancel",
        "  enter to confirm · esc\n  to\n  cancel", "  enter to confirm   esc to cancel"] {
        let frame = parse("claude", &hinted(hint)).unwrap_or_else(|| panic!("{hint}"));
        assert_eq!(shape(&frame), plain(), "{hint}");
    }
}
#[test]
fn one_status_row_may_follow_the_hint_or_the_options_across_a_blank_row() {
    let screen = fixture(LIMITS);
    assert_eq!(shape(&parse("claude", &format!("{screen}\n\n Retry in 4s 12:03:02")).unwrap()), plain());
    // A status row after the options of a frame that prints no hint.
    let nudged = fixture("claude-auto-mode.txt");
    assert_eq!(shape(&parse("claude", &format!("{nudged}\n\n Retry in 4s 12:03:02")).unwrap()), shape(&parse("claude", &nudged).unwrap()));
    let paused = parse("claude", PAUSED).unwrap();
    assert_eq!(shape(&paused), Shape { title: "Session paused".into(), body: lines("Opus 5.5's safeguards flagged this session. Edit and retry, or\ncontinue with Opus 4.8.\n\nDetails: `[cyber]`"), labels: lines("Switch to Opus 4.8\nEdit prompt and retry with Opus 5.5"), hint: None, ..plain() });
}
#[test]
fn a_status_row_is_never_a_rule_marker_number_or_hint_row() {
    let screen = fixture(LIMITS);
    for tail in ["\n\n Retry in 4s\n more", "\n\n❯ 1. Yes", "\n\n  2. No", "\n\n────────────────────────────────────────────────", "\n\n esc to cancel"] {
        assert!(parse("claude", &format!("{screen}{tail}")).is_none(), "{tail}");
    }
}
#[test]
fn a_frame_that_prints_no_hint_needs_a_title_or_a_body_row_above_its_options() {
    let mut expected = plain();
    expected.hint = None;
    assert_eq!(shape(&parse("claude", &hinted("")).unwrap()), expected);
    assert!(parse("claude", &format!("{RULE}\n❯ 1. Yes\n  2. No\n")).is_none());
    // Before the first conversation a hinted frame may begin directly under its boundary.
    let bare = parse("claude", &format!("{RULE}\n❯ 1. Yes\n  2. No\n\n enter to confirm · esc to cancel\n")).unwrap();
    assert_eq!((bare.title.as_str(), bare.body.len(), labels(&bare)), ("", 0, vec!["Yes".to_owned(), "No".to_owned()]));
    assert_eq!(bare.hint.as_ref().map(|h| h.canonical()), Some("enter:confirm · esc:cancel".into()));
}
#[test]
fn a_screen_that_ends_with_the_composer_is_no_frame() {
    let composer = format!("\n{RULE}\n❯\u{a0}\n{RULE}\n  ? for shortcuts\n");
    assert!(parse("claude", &format!("{}{composer}", fixture(LIMITS))).is_none());
    assert!(parse("claude", IDLE).is_none());
    assert!(parse("claude", "").is_none());
    assert!(parse("claude", " \n\n").is_none());
}

// Claude Code 2.1.296 at 92 columns, below assistant output (committed in `claude_approval.rs`).
const MODEL_SWITCH: &str = "⏺ Checking the panel:\n\n────────────────────────────────────────────────────────────\n ☐ Model switch\n\n│ Switch models and keep going whenever this happens?\n\n❯ 1. Switch automatically\n     Continue on the other model now\n  2. Stay\n     Stop here without switching\n  3. Type something.\n────────────────────────────────────────────────────────────\n  4. Chat about this\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n\n✻ Waiting for API response · will retry in 0s · check your network\n";
// Claude Code 2.1.341 at 80x24: a rule-topped panel with unnumbered options (isolated capture).
const CUSTOM_KEY: &str = "Welcome to Claude Code v2.1.341\n\n\n────────────────────────────────────────────────────────────\n  Detected a custom API key in your environment\n\n  ANTHROPIC_API_KEY: sk-ant-...fixture\n\n  Do you want to use this API key?\n\n    Yes\n  ❯ No (recommended)\n\n  enter to confirm · esc to cancel\n\n";
// Claude Code 2.1.341 at 60x18 without credentials: no rule, no key hint.
const LOGIN: &str = "Welcome to Claude Code v2.1.341\n\n Claude Code can be used with your Claude subscription or\n billed based on API usage through your Console account.\n\n Select login method:\n\n ❯ 1. Claude account with subscription · Individual, Team,\n      or Enterprise\n   2. Anthropic Console account · API usage billing\n   3. 3rd-party platform · Bedrock, Microsoft Foundry,\n      Google Vertex AI\n\n\n\n\n";
const SINGLE: &str = "claude-question-single.txt";

#[test]
fn an_unnumbered_list_is_the_rows_at_the_marked_row_s_label_column() {
    let frame = parse("claude", CUSTOM_KEY).unwrap();
    assert_eq!(shape(&frame), choice("Detected a custom API key in your environment",
        "ANTHROPIC_API_KEY: sk-ant-...fixture\n\nDo you want to use this API key?", "Yes\nNo (recommended)", 1, "enter:confirm · esc:cancel"));
    assert_eq!(frame.options[1].description, Vec::<String>::new());
    let trust = parse("claude", &fixture("claude-folder-trust-2.1.341-compact.txt")).unwrap();
    assert_eq!((trust.title.as_str(), labels(&trust), trust.selected),
        ("Accessing workspace:", vec!["No, exit".to_owned(), "Yes, I trust this folder".to_owned()], Some(0)));
    assert_eq!(trust.body.last().unwrap(), "Security guide");
}
#[test]
fn a_wrapped_label_stays_with_its_option() {
    let login = parse("claude", LOGIN).unwrap();
    assert_eq!(shape(&login), Shape { kind: Kind::Choice,
        title: "Claude Code can be used with your Claude subscription or".into(),
        body: lines("billed based on API usage through your Console account.\n\nSelect login method:"),
        labels: lines("Claude account with subscription · Individual, Team,\nAnthropic Console account · API usage billing\n3rd-party platform · Bedrock, Microsoft Foundry,"),
        selected: Some(0), hint: None, multi: false, editor: false, sectioned: false });
    let described = |frame: &Frame| frame.options.iter().map(|o| (o.label.clone(), o.description.clone())).collect::<Vec<_>>();
    assert_eq!(described(&login), [
        ("Claude account with subscription · Individual, Team,".to_owned(), vec!["or Enterprise".to_owned()]),
        ("Anthropic Console account · API usage billing".to_owned(), vec![]),
        ("3rd-party platform · Bedrock, Microsoft Foundry,".to_owned(), vec!["Google Vertex AI".to_owned()]),
    ]);
}
#[test]
fn a_row_under_an_option_is_its_description_at_any_indentation() {
    let frame = parse("claude", &fixture(SINGLE)).unwrap();
    let described = |frame: &Frame| frame.options.iter().map(|o| (o.label.clone(), o.description.clone())).collect::<Vec<_>>();
    assert_eq!(described(&frame), [
        ("Stable".to_owned(), vec!["Use stable build".to_owned()]),
        ("Preview".to_owned(), vec!["Use preview build".to_owned()]),
        ("Type something.".to_owned(), vec![]),
        ("Chat about this".to_owned(), vec![]),
    ]);
    // A status row after the hint and a rule inside the options: every option is read.
    let switched = parse("claude", MODEL_SWITCH).unwrap();
    assert_eq!(shape(&switched), Shape { title: "☐ Model switch".into(),
        body: lines("│ Switch models and keep going whenever this happens?"),
        labels: lines("Switch automatically\nStay\nType something.\nChat about this"),
        hint: Some("enter:select · up/down:navigate · esc:cancel".into()), sectioned: true, ..choice("", "", "", 0, "") });
    assert_eq!(described(&switched), [
        ("Switch automatically".to_owned(), vec!["Continue on the other model now".to_owned()]),
        ("Stay".to_owned(), vec!["Stop here without switching".to_owned()]),
        ("Type something.".to_owned(), vec![]),
        ("Chat about this".to_owned(), vec![]),
    ]);
    // A label that wraps in an unnumbered list continues at the label column. To a reader of layout alone that is another option row (see WRAPPED_OFFER).
    let wrapped = CUSTOM_KEY.replace("  ❯ No (recommended)", "  ❯ No\n    (recommended)");
    assert_eq!(described(&parse("claude", &wrapped).unwrap()), [
        ("Yes".to_owned(), vec![]), ("No".to_owned(), vec![]), ("(recommended)".to_owned(), vec![])]);
}
#[test]
fn a_blank_row_or_a_rule_inside_a_numbered_list_is_crossed_only_to_the_next_option() {
    let frame = parse("claude", &fixture(SINGLE)).unwrap();
    assert!(frame.sectioned);
    assert_eq!(frame.options.len(), 4);
    assert_eq!(frame.options[3].label, "Chat about this");
    // A rule or a blank row that is not followed by the next option ends the list before the frame's bottom.
    let screen = fixture(SINGLE);
    assert!(parse("claude", &screen.replace("  4. Chat about this", "  5. Chat about this")).is_none());
    // Rows after the options across a blank row belong to no option: they end the body.
    let last = "  3. Wait here, then continue automatically at Dec 16, 12:44am\n\n";
    let footer = fixture(LIMITS).replace(last, "  3. Wait here, then continue automatically at Dec 16, 12:44am\n\n Notes apply\n See the guide\n");
    let frame = parse("claude", &footer).unwrap();
    assert_eq!(frame.body, ["Notes apply".to_owned(), "See the guide".to_owned()]);
    assert_eq!(frame.options[2].description, Vec::<String>::new());
    // A frame that prints no hint takes one status row after its options, and nothing more.
    let two = PAUSED.replace("\n\n✻ Waiting for API response · will retry in 2m 40s · check your network\n", "\n\n Notes apply\n See the guide\n");
    assert!(parse("claude", &two).is_none());
}
#[test]
fn a_wrong_number_a_second_marker_or_a_missing_highlight_is_no_frame() {
    let screen = fixture(LIMITS);
    for changed in [screen.replace("  2. Stop", "  3. Stop"), screen.replace("  2. Stop", "❯ 2. Stop"),
        screen.replace("❯ 1. Ask", "  1. Ask"), screen.replace("  3. Wait", "❯ 3. Wait")] {
        assert!(parse("claude", &changed).is_none(), "{changed}");
    }
}
#[test]
fn a_frame_has_between_two_and_thirty_options() {
    let panel = |count: usize| {
        let options = (1..=count)
            .map(|n| if n == 1 { format!("❯ {n}. Option {n}") } else { format!("  {n}. Option {n}") })
            .collect::<Vec<_>>().join("\n");
        format!("{RULE}\n Choose\n\n{options}\n\n enter to select · esc to cancel\n")
    };
    assert!(parse("claude", &panel(1)).is_none());
    assert_eq!(parse("claude", &panel(2)).unwrap().options.len(), 2);
    assert_eq!(parse("claude", &panel(30)).unwrap().options.len(), 30);
    assert!(parse("claude", &panel(31)).is_none());
}
#[test]
fn a_hint_directly_under_the_last_option_is_the_hint() {
    let screen = fixture(LIMITS).replace("  3. Wait here, then continue automatically at Dec 16, 12:44am\n\n", "  3. Wait here, then continue automatically at Dec 16, 12:44am\n");
    assert_eq!(shape(&parse("claude", &screen).unwrap()), plain());
}

// Claude Code 2.1.346 at 46 columns (isolated capture): an unnumbered label wraps onto
// the row under it, at the label column.
const WRAPPED_OFFER: &str = "❯ Ask questions with the tool now.\n\n● Fixture complete.\n\n✻ Worked for 0s · done 2:17 PM\n\n──────────────────────────────────────────────\n  Make auto mode your default permission\n  mode?\n\n  Auto mode lets Claude handle permission\n  prompts automatically. Claude checks each\n  tool call for risky actions and prompt\n  injection before executing, runs the ones\n  it assesses as lower-risk, and blocks the\n  rest.\n\n  ❯ Yes, set auto mode as my default\n    permission mode\n    No, keep manual mode\n\n  enter to confirm · esc to decline\n";

#[test]
fn a_wrapped_label_of_an_unnumbered_option_reads_as_another_option() {
    // Layout alone cannot tell the continuation from an option: both start at
    // the label column. The card lists the fragment as its own option; the
    // native highlight skips it, so a choice of it is never confirmed.
    let frame = parse("claude", WRAPPED_OFFER).unwrap();
    assert_eq!(shape(&frame), Shape { title: "Make auto mode your default permission".into(),
        body: lines("mode?\n\nAuto mode lets Claude handle permission\nprompts automatically. Claude checks each\ntool call for risky actions and prompt\ninjection before executing, runs the ones\nit assesses as lower-risk, and blocks the\nrest.\n"),
        labels: lines("Yes, set auto mode as my default\npermission mode\nNo, keep manual mode\n"), selected: Some(0), hint: Some("enter:confirm · esc:decline".into()), ..choice("", "", "", 0, "") });
}

const NOTICE: &str = "claude-security-notes-first-run.txt";
const NOTICE_BODY: &str = "1. Claude can make mistakes.
You're responsible for Claude's actions and should always
review them, especially when running code.
2. Due to prompt injection risks, only use it with code you trust
Learn more: https://code.claude.com/docs/en/security";

#[test]
fn a_notice_is_the_welcome_header_a_title_and_press_enter() {
    let frame = parse("claude", &fixture(NOTICE)).unwrap();
    assert_eq!(shape(&frame), Shape { kind: Kind::Notice, title: "Security notes:".into(), body: lines(NOTICE_BODY),
        labels: vec![], selected: None, hint: Some("enter:continue".into()), multi: false, editor: false, sectioned: false });
    assert!(frame.complete);
}
#[test]
fn a_notice_under_a_rule_is_complete_and_keeps_its_paragraphs() {
    let frame = parse("claude", &format!("{RULE}\n\n Security notes:\n\n {NOTICE_BODY}\n\n Press Enter to continue\n\n")).unwrap();
    assert_eq!(shape(&frame), shape(&parse("claude", &fixture(NOTICE)).unwrap()));
}
#[test]
fn a_notice_without_its_header_or_rule_on_screen_is_no_frame() {
    // The same notice in a pane of ten rows.
    let clipped = format!("\n {NOTICE_BODY}\n\n Press Enter to continue\n\n");
    assert!(parse("claude", &clipped).is_none());
    assert!(parse("claude", &format!("launcher output\n{}", fixture(NOTICE))).is_none());
}
#[test]
fn a_notice_whose_enter_does_not_continue_is_read_only() {
    for (hint, action) in [("Press Enter to open settings", "open settings"), ("press enter to ACCEPT", "accept"),
        ("Press Enter to exit", "exit"), ("Press Enter to save", "save")] {
        let frame = parse("claude", &fixture(NOTICE).replace("Press Enter to continue", hint)).unwrap();
        assert_eq!((frame.kind, frame.confirm(), frame.answerable()), (Kind::Notice, action, false), "{hint}");
    }
    assert!(parse("claude", &fixture(NOTICE).replace("Press Enter to continue", "press ENTER to Continue")).unwrap().answerable());
}
#[test]
fn a_hint_that_is_not_press_with_one_binding_is_no_notice() {
    for hint in ["Press Enter to continue · Esc to quit", "Enter to continue", "Press to continue", ""] {
        assert!(parse("claude", &fixture(NOTICE).replace("Press Enter to continue", hint)).is_none(), "{hint}");
    }
}
#[test]
fn an_embedded_notice_above_a_composer_or_a_rule_is_not_a_frame() {
    let notice = fixture(NOTICE);
    assert!(parse("claude", &format!("{notice}\n{RULE}\n❯\u{a0}\n{RULE}\n  ? for shortcuts\n")).is_none());
    assert_eq!(parse("claude", &format!("{notice}\n{}", fixture(LIMITS))).unwrap().title, "What do you want to do?");
}

#[test]
fn option_state_or_a_dashed_rule_marks_a_multi_select_frame() {
    let multi = parse("claude", &fixture("claude-question-multi.txt")).unwrap();
    assert!(multi.multi && multi.sectioned && !multi.answerable());
    let marked = parse("claude", &fixture("claude-question-tabs-multi-2.1.341.txt")).unwrap();
    assert!(marked.multi && !marked.answerable());
    // The same choice with a state glyph on one option.
    let glyph = fixture(LIMITS).replace("❯ 1. Ask", "❯ 1. [ ] Ask");
    let frame = parse("claude", &glyph).unwrap();
    assert!(frame.multi && !frame.answerable());
    assert_eq!(frame.options[0].label, "[ ] Ask your admin for more usage");
    // A dashed separator inside the options divides sections of one multi-select; it is not a full rule.
    let dashed = fixture(LIMITS).replace("    2. Stop", &format!("{}\n    2. Stop", "╌".repeat(20)));
    let frame = parse("claude", &dashed).unwrap();
    assert!(frame.multi && !frame.sectioned && !frame.answerable());
    assert_eq!(frame.options[0].description, vec!["╌".repeat(20)]);
    // A dashed rule in the body, as the fetch approval prints around its request, marks nothing.
    assert!(!parse("claude", &fixture("claude-approval-fetch-2.1.341.txt")).unwrap().multi);
    // The title's own glyph is not an option's.
    assert!(!parse("claude", MODEL_SWITCH).unwrap().multi);
}
#[test]
fn an_edit_binding_marks_an_editor_frame() {
    let editor = parse("claude", &fixture("claude-question-other.txt")).unwrap();
    assert!(editor.editor && !editor.answerable());
    assert_eq!(editor.hint.as_ref().unwrap().canonical(), "enter:select · tab/arrow:keys to navigate · ctrl+g:edit in vs code · esc:cancel");
    let plain = fixture(LIMITS).replace("  enter to confirm · esc to cancel", "  enter to confirm · ctrl+g to edit · esc to cancel");
    assert!(parse("claude", &plain).unwrap().editor);
}
#[test]
fn the_question_panel_is_read_only_however_it_is_divided() {
    for name in ["claude-question-single.txt", "claude-question-single-windows.txt", "claude-question-revisit-committed-windows.txt",
        "claude-question-tabs-single-2.1.341.txt", "claude-question-tabs-one-2.1.341.txt", "claude-question-tabs-next-2.1.341.txt",
        "claude-question-tabs-review-2.1.341.txt", "claude-question-tall-80x30-2.1.346.txt"] {
        let frame = parse("claude", &fixture(name)).unwrap_or_else(|| panic!("{name}"));
        assert!(frame.sectioned && !frame.answerable(), "{name}");
    }
    // The word alone, in a title of its own, is not that row.
    let other = fixture(LIMITS).replace("  What do you want to do?", "  Ask your admin first, then:");
    assert!(parse("claude", &other).unwrap().answerable());
}
#[test]
fn a_count_row_under_an_option_stays_with_it() {
    let picker = parse("claude", &fixture("claude-model-picker-padded-expanded-2.1.327.txt")).unwrap();
    assert_eq!((picker.options.len(), picker.options[6].description.clone()), (7, vec!["↓ 3 more".to_owned()]));
    assert_eq!(picker.options[0].label, "More models");
    let folded = parse("claude", &fixture("claude-question-folded-80x24-2.1.346.txt")).unwrap();
    assert_eq!((folded.options.len(), folded.options[1].description.last().unwrap().as_str(), folded.sectioned), (2, "↓ 3 more", true));
}
#[test]
fn enter_confirms_by_convention_when_no_hint_names_it() {
    let paused = parse("claude", PAUSED).unwrap();
    assert_eq!((paused.confirm(), paused.answerable()), ("confirm", true));
    // Claude's Bash safety panel prints `Esc to cancel · Tab to amend`; Enter still confirms.
    let safety = parse("claude", &fixture("claude-bash-safety-2.1.341.txt")).unwrap();
    assert_eq!((safety.confirm(), safety.answerable()), ("confirm", true));
    let no_enter = parse("claude", &hinted("  tab to amend · esc to cancel")).unwrap();
    assert_eq!((no_enter.confirm(), no_enter.answerable()), ("confirm", true));
}
#[test]
fn a_hint_that_gives_enter_another_action_keeps_it() {
    for (hint, action) in [("  Enter to exit · Esc to cancel", "exit"), ("  enter to accept · esc to cancel", "accept"),
        ("  ENTER TO SAVE · ESC TO CANCEL", "save"), ("  ↵ to decline · esc to confirm", "decline")] {
        let frame = parse("claude", &hinted(hint)).unwrap();
        assert_eq!((frame.confirm(), frame.answerable()), (action, false), "{hint}");
    }
    for hint in ["  Enter to select · Esc to cancel", "  enter to submit · esc to cancel", "  Enter to choose · esc to cancel"] {
        assert!(parse("claude", &hinted(hint)).unwrap().answerable(), "{hint}");
    }
}


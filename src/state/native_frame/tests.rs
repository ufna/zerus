use super::*;
use crate::state::kimi_tui_choice;
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const RULE: &str = "────────────────────────────────────────────────────";
fn fixture(name: &str) -> String { std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap() }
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

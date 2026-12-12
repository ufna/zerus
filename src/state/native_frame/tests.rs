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

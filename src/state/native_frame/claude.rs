//! Claude Code's layout. A prompt is the bottom panel of the pane: it ends
//! the screen, and the nearest boundary row above its options closes off the
//! transcript.
use super::{Frame, FrameOption, Kind};
use crate::state::key_hint::{self, Hint};
use crate::state::kimi_tui_choice::PLAIN_SCREEN_LIMIT;

/// The characters Claude Code draws a rule with.
const RULES: [char; 4] = ['─', '▔', '═', '━'];
/// The shortest run of line-drawing characters that draws a rule.
const RULE_LENGTH: usize = 20;

/// The screen's rows: trailing whitespace removed, trailing blank rows
/// dropped. A screen over the capture bound, or with a control character
/// other than tab, is not read.
pub(super) fn rows(screen: &str) -> Option<Vec<String>> {
    if screen.len() > PLAIN_SCREEN_LIMIT {
        return None;
    }
    let mut rows = Vec::new();
    for row in screen.split('\n') {
        let row = row.strip_suffix('\r').unwrap_or(row);
        if row.chars().any(|character| character.is_control() && character != '\t') {
            return None;
        }
        rows.push(row.trim_end().to_owned());
    }
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    Some(rows)
}

/// A boundary row begins and ends with one line-drawing character, in a run
/// long enough that a label printed inside the rule still leaves it one.
pub(super) fn rule(row: &str) -> bool {
    lined(row, &RULES)
}

fn lined(row: &str, characters: &[char]) -> bool {
    let row = row.trim();
    let Some(first) = row.chars().next() else { return false };
    let run = row.chars().take_while(|character| *character == first).count();
    characters.contains(&first) && run >= RULE_LENGTH && row.ends_with(first)
}

/// Claude Code's welcome header.
pub(super) fn header(row: &str) -> bool {
    let Some(version) = row.trim().strip_prefix("Welcome to Claude Code v") else {
        return false;
    };
    let (mut digits, mut groups) = (0, 0);
    for character in version.chars() {
        if character.is_ascii_digit() {
            digits += 1;
        } else if character == '.' && digits > 0 {
            groups += 1;
            digits = 0;
        } else {
            return digits > 0 && groups == 2;
        }
    }
    digits > 0 && groups == 2
}

/// Artwork: dots, stars and shade blocks, and nothing else.
pub(super) fn decoration(row: &str) -> bool {
    !row.trim().is_empty() && row.chars().all(|character| " .*█▓▒░▄▖▗".contains(character))
}

/// A marker row: Claude's marker, a plain space, and a label. The composer
/// follows its marker with a non-breaking space and is no marker row.
pub(super) fn marker(row: &str) -> bool {
    row.trim_start().strip_prefix("❯ ").is_some_and(|label| !label.trim().is_empty())
}

/// An option row of a numbered list: its number and its label.
pub(super) fn numbered(row: &str) -> Option<(usize, &str)> {
    let row = row.trim();
    let row = row.strip_prefix("❯ ").unwrap_or(row);
    let digits = row.chars().take_while(char::is_ascii_digit).count();
    if !(1..=2).contains(&digits) {
        return None;
    }
    let label = row[digits..].strip_prefix(['.', ')'])?.trim();
    (!label.is_empty()).then(|| (row[..digits].parse().unwrap(), label))
}

/// The row is a key hint.
fn hint(row: &str) -> bool {
    key_hint::parse(row).is_some()
}

/// The hint that ends the row block `first..=last`: the row its text starts
/// on, and its bindings. A hint never contains a rule, a marker row or a
/// numbered row.
pub(super) fn hint_suffix(rows: &[String], first: usize, last: usize) -> Option<(usize, Hint)> {
    if rows[first..=last].iter().any(|row| rule(row) || marker(row) || numbered(row).is_some()) {
        return None;
    }
    Some((last, key_hint::parse(&rows[last])?))
}

/// The frame's first row, and whether its top is on screen: the row under
/// the nearest rule above the first option. Anything above that rule is
/// transcript or launcher output.
pub(super) fn top(rows: &[String], first_option: usize) -> Option<(usize, bool)> {
    (0..first_option).rev().find(|&at| rule(&rows[at])).map(|at| (at + 1, true))
}

/// The options of one list that reaches the bottom of the frame.
pub(super) struct List {
    pub first: usize,
    pub options: Vec<FrameOption>,
    pub selected: Option<usize>,
    pub sectioned: bool,
    pub footer: Vec<String>,
}

/// The numbered list around the marked row: numbered from 1 without a gap,
/// from the row numbered 1 to `limit`.
pub(super) fn list(rows: &[String], marked: usize, limit: usize) -> Option<List> {
    let mut first = marked;
    loop {
        let number = numbered(&rows[first])?.0;
        if number == 1 {
            break;
        }
        first = first.checked_sub(1)?;
        if numbered(&rows[first]).map(|(number, _)| number) != Some(number - 1) || marker(&rows[first]) {
            return None;
        }
    }
    let mut options = Vec::new();
    let mut at = first;
    loop {
        let (number, label) = numbered(&rows[at])?;
        if number != options.len() + 1 {
            return None;
        }
        options.push(FrameOption { label: shown(label), description: Vec::new() });
        if at == limit {
            break;
        }
        at += 1;
    }
    Some(List { first, options, selected: Some(marked - first), sectioned: false, footer: Vec::new() })
}

/// A label as the person reads it: its whitespace collapsed.
fn shown(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first row of the non-blank block that ends at `last`.
fn block(rows: &[String], last: usize) -> usize {
    (0..=last).rev().take_while(|&at| !rows[at].is_empty()).last().unwrap_or(last)
}

pub(super) fn parse(screen: &str) -> Option<Frame> {
    let rows = rows(screen)?;
    let last = rows.len().checked_sub(1)?;
    let (hint_top, hint) = hint_suffix(&rows, block(&rows, last), last)?;
    let limit = (0..hint_top).rev().find(|&at| !rows[at].is_empty())?;
    let marked = (0..=limit).rev().find(|&at| marker(&rows[at]))?;
    let list = list(&rows, marked, limit)?;
    let selected = list.selected?;
    if !(2..=30).contains(&list.options.len()) {
        return None;
    }
    let (first, complete) = top(&rows, list.first)?;
    if (first..=last).filter(|&at| marker(&rows[at])).count() != 1 {
        return None;
    }
    let mut text: Vec<String> = rows[first..list.first]
        .iter()
        .skip_while(|row| row.is_empty() || header(row) || decoration(row))
        .map(|row| row.trim().to_owned())
        .collect();
    while text.last().is_some_and(String::is_empty) {
        text.pop();
    }
    let mut text = text.into_iter();
    Some(Frame {
        kind: Kind::Choice,
        title: text.next().unwrap_or_default(),
        body: text.chain(list.footer).collect(),
        options: list.options,
        selected: Some(selected),
        hint: Some(hint),
        complete,
        multi: false,
        editor: false,
        sectioned: false,
        fingerprint: String::new(),
    })
}

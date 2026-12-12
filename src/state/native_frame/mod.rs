//! One layout parser per agent reads a pane's text into the frame the agent
//! shows. It reads layout only: no title, label or explanation is compared
//! here.

mod claude;
#[cfg(test)]
mod tests;

use super::key_hint;

/// What the agent shows: a notice to read on, or a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Notice,
    Choice,
}

/// One option of a choice: its label and the rows that describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FrameOption {
    pub label: String,
    pub description: Vec<String>,
}

/// A prompt the agent shows in the pane instead of its composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Frame {
    pub kind: Kind,
    /// The first text row of the frame.
    pub title: String,
    /// The rows between the title and the options, then the footer rows.
    pub body: Vec<String>,
    pub options: Vec<FrameOption>,
    /// The index of the marked option.
    pub selected: Option<usize>,
    /// The key bindings the frame prints.
    pub hint: Option<key_hint::Hint>,
    /// Whether the top of the frame is on screen.
    pub complete: bool,
    /// An option carries a state glyph, or a dashed separator divides the options.
    pub multi: bool,
    /// The hint offers a key that opens an editor.
    pub editor: bool,
    /// A full rule divides the options.
    pub sectioned: bool,
    /// The identity of everything shown.
    pub fingerprint: String,
}

/// The frame an agent shows at the bottom of a pane's plain text.
pub(super) fn parse(agent: &str, screen: &str) -> Option<Frame> {
    let frame = match agent {
        "claude" => claude::parse(screen)?,
        _ => return None,
    };
    Some(Frame { fingerprint: fingerprint(agent, &frame), ..frame })
}

/// The identity of everything the person reads in the frame.
fn fingerprint(_agent: &str, _frame: &Frame) -> String {
    String::new()
}

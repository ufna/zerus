//! Telegram captions and progress use text plus UTF-16 entities. Keep the
//! original Markdown outside this module for the durable delivery cursor.
use super::{markdown, prefix, Attempt, Part, PostFailure, INVALID_ENTITIES};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::Serialize;
use std::borrow::Cow;

// Keep the original label (including its Markdown), and leave code examples
// and other links byte-for-byte intact. TDLib refuses single-label HTTP hosts.
pub(super) fn unlink<'a>(source: &'a str, rejected: Option<&str>) -> Cow<'a, str> {
    if !source.contains(['[', '<']) {
        return Cow::Borrowed(source);
    }
    let normalized = rejected.and_then(|raw| tauri::Url::parse(raw).ok());
    let mut events = Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH).into_offset_iter();
    let mut out = String::new();
    let mut end = 0;
    while let Some((event, range)) = events.next() {
        let Event::Start(Tag::Link { dest_url, .. }) = event else {
            continue;
        };
        let url = tauri::Url::parse(&dest_url).ok();
        let single_label = url.as_ref().is_some_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url
                    .host_str()
                    .is_some_and(|host| !host.contains(['.', ':']))
        });
        // Match malformed targets verbatim and allow URL normalization
        // (e.g. Telegram appending a slash) only if both URLs parsed.
        let refused =
            rejected == Some(dest_url.as_ref()) || (normalized.is_some() && normalized == url);
        if !single_label && !refused {
            continue;
        }
        let start = range.start + 1;
        let mut label_end = start;
        for (event, inner) in events.by_ref() {
            if event == Event::End(TagEnd::Link) {
                break;
            }
            label_end = label_end.max(inner.end);
        }
        out.push_str(&source[end..range.start]);
        out.push_str(&source[start..label_end]);
        end = range.end;
    }
    if end == 0 {
        return Cow::Borrowed(source);
    }
    out.push_str(&source[end..]);
    Cow::Owned(out)
}

// Keep a link, emphasis or code block intact when it straddles the limit.
// A caption may be empty: the ordinary text sender then gets the full reply.
pub(super) fn fit(source: &str, limit: usize) -> &str {
    let head = prefix(source, limit);
    if head.len() == source.len() || !(markdown(head) || head.contains('[')) {
        return head;
    }
    let context = prefix(source, 32768);
    for (event, range) in Parser::new_ext(context, Options::ENABLE_STRIKETHROUGH).into_offset_iter()
    {
        if range.start >= head.len() {
            break;
        }
        if range.end > head.len()
            && matches!(
                event,
                Event::Code(_)
                    | Event::Start(
                        Tag::Strong
                            | Tag::Emphasis
                            | Tag::Strikethrough
                            | Tag::CodeBlock(_)
                            | Tag::Link { .. }
                            | Tag::Image { .. }
                            | Tag::Heading { .. }
                    )
            )
        {
            return &source[..range.start];
        }
    }
    head
}

#[derive(Clone, Serialize)]
pub(super) struct Entity {
    #[serde(rename = "type")]
    kind: &'static str,
    pub(super) offset: usize,
    length: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Default)]
pub(super) struct Formatted {
    pub text: String,
    pub entities: Vec<Entity>,
    units: usize,
}

impl Formatted {
    fn push(&mut self, text: &str) {
        self.units += text.encode_utf16().count();
        self.text.push_str(text);
    }

    fn open(&self, kind: &'static str) -> Entity {
        Entity {
            kind,
            offset: self.units,
            length: 0,
            url: None,
        }
    }

    fn close(&mut self, mut span: Entity, outer: &[Entity]) {
        if self.units > span.offset && !outer.iter().any(|e| e.kind == span.kind) {
            span.length = self.units - span.offset;
            self.entities.push(span);
        }
    }

    // Telegram forbids code inside other formatting. Resume styles after code.
    fn code(&mut self, active: &mut [Entity], kind: &'static str, text: &str) {
        for (i, span) in active.iter().enumerate() {
            self.close(span.clone(), &active[..i]);
        }
        let code = self.open(kind);
        self.push(text);
        self.close(code, &[]);
        for span in active {
            span.offset = self.units;
        }
    }

    fn markdown(&mut self, source: &str, plain: bool) {
        let mut active = Vec::<Entity>::new();
        let mut events = Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH)
            .into_offset_iter()
            .peekable();
        let mut end = 0;
        while let Some((event, range)) = events.next() {
            // Preserve the source layout between blocks, including blank
            // lines and list markers. Only consume syntax we can render.
            let (kind, url) = match event {
                Event::Start(Tag::Strong | Tag::Heading { .. }) => ("bold", None),
                Event::Start(Tag::Emphasis) => ("italic", None),
                Event::Start(Tag::Strikethrough) => ("strikethrough", None),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    let Some(url) = tauri::Url::parse(&dest_url)
                        .ok()
                        .filter(|url| matches!(url.scheme(), "https" | "http"))
                    else {
                        // Keep paths and unsupported schemes readable as literal text.
                        for (event, inner) in events.by_ref() {
                            if inner == range && event == Event::End(TagEnd::Link) {
                                break;
                            }
                        }
                        continue;
                    };
                    (
                        "text_link",
                        Some(if plain {
                            dest_url.to_string()
                        } else {
                            String::from(url)
                        }),
                    )
                }
                Event::End(
                    TagEnd::Strong
                    | TagEnd::Emphasis
                    | TagEnd::Strikethrough
                    | TagEnd::Heading(_)
                    | TagEnd::Link,
                ) => {
                    if let Some(span) = active.pop() {
                        // A plain message has no text_link entity to carry the
                        // destination. Keep the remaining URLs beside their labels.
                        if let Some(url) = span
                            .url
                            .as_deref()
                            .filter(|url| plain && !self.text.ends_with(*url))
                        {
                            self.push(" (");
                            self.push(url);
                            self.push(")");
                        }
                        self.close(span, &active);
                    }
                    end = source[..range.end].trim_end_matches(['\r', '\n']).len();
                    continue;
                }
                Event::Code(code) => {
                    self.push(&source[end..range.start]);
                    if active.iter().any(|span| span.kind == "text_link") {
                        self.push(&code);
                    } else {
                        self.code(&mut active, "code", &code);
                    }
                    end = range.end;
                    continue;
                }
                Event::Start(Tag::CodeBlock(_)) => {
                    self.push(&source[end..range.start]);
                    let mut code = String::new();
                    for (event, _) in events.by_ref() {
                        match event {
                            Event::Text(text) => code.push_str(&text),
                            Event::End(TagEnd::CodeBlock) => break,
                            _ => {}
                        }
                    }
                    self.code(&mut active, "pre", code.strip_suffix('\n').unwrap_or(&code));
                    end = source[..range.end].trim_end_matches(['\r', '\n']).len();
                    continue;
                }
                Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                    let gap = &source[end..range.start];
                    self.push(gap.strip_suffix('\\').unwrap_or(gap));
                    self.push(&text);
                    end = range.end;
                    continue;
                }
                _ => continue,
            };
            self.push(&source[end..range.start]);
            let mut span = self.open(kind);
            span.url = url;
            active.push(span);
            end = events.peek().map_or(range.end, |(_, next)| next.start);
        }
        self.push(&source[end..]);
    }
}

pub(super) fn render(
    part: Part<'_>,
    limit: usize,
    attempt: Attempt,
) -> std::result::Result<Formatted, PostFailure> {
    let plain = attempt == Attempt::Plain;
    let mut out = Formatted::default();
    let mut source = part.text;
    if part.heading {
        let (heading, rest) = source.split_once('\n').unwrap_or((source, ""));
        let label = heading.strip_prefix("👤 ").unwrap_or(heading);
        out.push(&heading[..heading.len() - label.len()]);
        let bold = out.open("bold");
        out.push(label);
        out.close(bold, &[]);
        if heading.len() != source.len() {
            out.push("\n");
        }
        source = rest;
    }
    if markdown(source) {
        out.markdown(source, plain);
    } else {
        out.push(source);
    }
    // Expanding tabs in indented blocks can grow a fitted caption.
    // Preserve all source text and leave room for the album link.
    if out.units > limit && part.text.encode_utf16().count() <= limit {
        out = Formatted::default();
        out.push(part.text);
    }
    if out.units > limit || (out.text.trim().is_empty() && !part.text.trim().is_empty()) {
        return Err(PostFailure::Rejected(INVALID_ENTITIES, 60));
    }
    if plain {
        out.entities.clear();
    } else {
        out.entities
            .sort_by_key(|e| (e.offset, std::cmp::Reverse(e.length)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(part: Part<'_>) -> Formatted {
        super::render(part, 4096, Attempt::Original).ok().unwrap()
    }

    #[test]
    fn progress_uses_italics_only_for_explicit_emphasis_outside_code() {
        let out = render(Part {
            link: None,
            text: "A _D `a_b` **B**_\n\n```rust\n*x*\n```\n🚀",
            heading: false,
            update: true,
        });
        assert_eq!(out.text, "A D a_b B\n\n*x*\n🚀");
        assert_eq!(
            json!(out.entities),
            json!([
                {"type":"italic","offset":2,"length":2},
                {"type":"code","offset":4,"length":3},
                {"type":"italic","offset":7,"length":2},
                {"type":"bold","offset":8,"length":1},
                {"type":"pre","offset":11,"length":3}
            ])
        );
    }

    #[test]
    fn headings_lists_and_nested_styles_keep_their_layout() {
        let out = render("# Result\n\n- **a *b***\n- ~~old~~\n\n`a_b`".into());
        assert_eq!(out.text, "Result\n\n- a b\n- old\n\na_b");
        assert_eq!(
            json!(out.entities),
            json!([
                {"type":"bold","offset":0,"length":6},
                {"type":"bold","offset":10,"length":3},
                {"type":"italic","offset":12,"length":1},
                {"type":"strikethrough","offset":16,"length":3},
                {"type":"code","offset":21,"length":3}
            ])
        );
    }

    #[test]
    fn only_web_links_become_text_links_and_no_images_are_requested() {
        let out = render(
            "[`site`](https://example.test/a) [path](a.rs) ![img](file:///a) [x](tg://user?id=1)"
                .into(),
        );
        assert_eq!(
            out.text,
            "site [path](a.rs) ![img](file:///a) [x](tg://user?id=1)"
        );
        assert_eq!(
            json!(out.entities),
            json!([
                {"type":"text_link","offset":0,"length":4,"url":"https://example.test/a"}
            ])
        );
    }

    #[test]
    fn single_label_hosts_keep_their_labels_and_other_links_or_styles() {
        let cleaned = unlink("**Test** [local](http://localhost:3000/) [host](https://intranet/a) [site](https://example.test/) [ip](http://127.0.0.1:3000/) [v6](http://[::1]:3000/)", None);
        let out = render(cleaned.as_ref().into());
        assert_eq!(out.text, "Test local host site ip v6");
        assert_eq!(out.entities[0].kind, "bold");
        let links: Vec<_> = out
            .entities
            .iter()
            .filter_map(|e| e.url.as_deref())
            .collect();
        assert_eq!(
            links,
            [
                "https://example.test/",
                "http://127.0.0.1:3000/",
                "http://[::1]:3000/"
            ]
        );
    }

    #[test]
    fn only_matching_targets_are_removed_outside_code() {
        let url = "https://bad.example.test/";
        let source = "[**one**](https://bad.example.test) [two](https://bad.example.test/) [ok](https://bad.example.test/other) `[x](https://bad.example.test/)`";
        assert_eq!(
            unlink(source, Some(url)),
            "**one** two [ok](https://bad.example.test/other) `[x](https://bad.example.test/)`"
        );
        assert_eq!(
            unlink("[a *label*](http://localhost:3000/) [path](a.rs)", None),
            "a *label* [path](a.rs)"
        );
    }

    #[test]
    fn source_boundaries_keep_partial_markdown_in_the_next_message() {
        for limit in [1024, 4096] {
            let start = "🚀".repeat(limit / 2 - 2);
            for span in [
                "**bold**",
                "`code`",
                "[long label](https://example.test)",
                "_test_",
            ] {
                let source = format!("{start}{span}");
                let first = fit(&source, limit);
                assert_eq!(first, start);
                assert_eq!(&source[first.len()..], span);
            }
        }
        let block = format!("```rust\n{}\n```", "a".repeat(1200));
        assert_eq!(fit(&block, 1024), "");
    }
}

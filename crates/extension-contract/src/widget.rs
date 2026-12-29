//! A session widget projects host-owned Activity counters into ordered views.
use super::{Error, Result, ACTIVITY_KINDS};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub title: String,
    pub placements: Vec<String>,
    pub views: Vec<WidgetView>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetView {
    pub name: String,
    pub rows: Vec<WidgetRow>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WidgetRow {
    pub label: String,
    pub count: Vec<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub of: Option<Vec<String>>,
}

// Neither a null widget nor a null denominator may canonicalize to absence.
pub(super) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

fn distinct<T>(items: &[T], max: usize, key: impl Fn(&T) -> &str) -> Result<()> {
    if items.len() > max {
        return Err(Error::Limit);
    }
    if items.is_empty() || items.iter().map(key).collect::<BTreeSet<_>>().len() != items.len() {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn text(value: &str) -> Result<()> {
    if value.chars().count() > Widget::MAX_TEXT_CHARS {
        return Err(Error::Limit);
    }
    if value.is_empty() || value.trim() != value || value.chars().any(|c| {
        c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    }) {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn kinds(values: &[String]) -> Result<()> {
    distinct(values, Widget::MAX_KINDS, String::as_str)?;
    if !values
        .iter()
        .all(|kind| ACTIVITY_KINDS.contains(&kind.as_str()))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Widget {
    pub const QUERY: &'static str = "activity.counts/1";
    pub const PLACEMENTS: &'static [&'static str] = &["inspector", "tab"];
    pub const MAX_TEXT_CHARS: usize = 64;
    pub const MAX_VIEWS: usize = 4;
    pub const MAX_ROWS: usize = 4;
    pub const MAX_KINDS: usize = 8;

    pub fn validate(&self) -> Result<()> {
        text(&self.title)?;
        distinct(&self.placements, Self::PLACEMENTS.len(), String::as_str)?;
        if !self
            .placements
            .iter()
            .all(|p| Self::PLACEMENTS.contains(&p.as_str()))
        {
            return Err(Error::Invalid);
        }
        distinct(&self.views, Self::MAX_VIEWS, |view| &view.name)?;
        for view in &self.views {
            text(&view.name)?;
            distinct(&view.rows, Self::MAX_ROWS, |row| &row.label)?;
            for row in &view.rows {
                text(&row.label)?;
                kinds(&row.count)?;
                if let Some(of) = &row.of {
                    kinds(of)?;
                    if !row.count.iter().all(|kind| of.contains(kind)) {
                        return Err(Error::Invalid);
                    }
                }
            }
        }
        Ok(())
    }
}

use std::ops::Range;

use pin_core::{Details, EntryId, FormatKind, JsonStyle};

use super::{App, Command};

/// Details of the selected history entry; only that entry is decrypted beyond its preview.
pub(crate) struct Preview {
    id: EntryId,
    shown: Option<Shown>,
}

pub(crate) struct Shown {
    pub details: Details,
    /// Per path in `details.files`: whether the file is gone. Checked once per selection, not
    /// per frame, since the popup repaints on every pointer move.
    pub missing: Vec<bool>,
    /// The start of the text laid out as JSON, when that is shown instead of the copied text.
    json: Option<(JsonStyle, String)>,
    /// Search matches in `text()` and the query they are for; up to 16 KiB is too much
    /// to scan again on every repaint.
    hits: (String, Vec<Range<usize>>),
}

impl Shown {
    /// The text on screen: as copied, or laid out in `json_style`.
    pub fn text(&self) -> Option<&str> {
        match &self.json {
            Some((_, text)) => Some(text),
            None => self.details.text.as_deref(),
        }
    }

    pub fn json_style(&self) -> Option<JsonStyle> {
        self.json.as_ref().map(|(style, _)| *style)
    }

    pub fn hits(&self) -> &[Range<usize>] {
        &self.hits.1
    }
}

impl App {
    /// Details of the selected entry, with search matches in its text for `query`.
    pub(crate) fn selected_preview(&mut self, query: &str) -> Option<&Shown> {
        let entry = self.entries.get(self.selected)?;
        let (id, is_text) = (entry.id, entry.kind == FormatKind::Text);
        if self.preview.as_ref().is_none_or(|p| p.id != id) {
            let shown = self
                .store
                .details(id)
                .inspect_err(|err| tracing::warn!(%err, "preview unavailable"))
                .ok()
                .map(|mut details| {
                    // An image or file entry shows no text, so there is nothing to lay out.
                    details.json &= is_text;
                    details
                })
                .map(|details| Shown {
                    missing: details
                        .files
                        .iter()
                        .map(|path| std::fs::symlink_metadata(path).is_err())
                        .collect(),
                    details,
                    json: None,
                    hits: (String::new(), Vec::new()),
                });
            self.preview = Some(Preview { id, shown });
        }
        let shown = self.preview.as_mut()?.shown.as_mut()?;
        if shown.hits.0 != query {
            let ranges = shown
                .text()
                .map(|text| pin_core::match_ranges(text, query))
                .unwrap_or_default();
            shown.hits = (query.to_owned(), ranges);
        }
        Some(shown)
    }

    fn shown(&self, id: EntryId) -> Option<&Shown> {
        let preview = self.preview.as_ref().filter(|p| p.id == id)?;
        preview.shown.as_ref()
    }

    /// Whether `id` can be laid out as JSON; known only for the entry in the preview.
    pub(crate) fn is_json(&self, id: EntryId) -> bool {
        self.shown(id).is_some_and(|shown| shown.details.json)
    }

    /// Turns a plain copy of the previewed entry into a copy of the layout it is shown in. Must
    /// be applied before the preview can move on to another entry.
    pub(crate) fn as_shown(&self, command: Command) -> Command {
        let Command::Copy(id) = command else {
            return command;
        };
        match self.shown(id).and_then(Shown::json_style) {
            Some(style) => Command::CopyJson(id, style),
            None => command,
        }
    }

    /// Shows the previewed entry in `style`, or as copied for `None`.
    pub(crate) fn show_json(&mut self, style: Option<JsonStyle>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let Some(shown) = preview.shown.as_mut().filter(|s| s.details.json) else {
            return;
        };
        let json = style
            .map(|style| {
                let text = self.store.json_preview(preview.id, style);
                text.map(|text| (style, text))
            })
            .transpose();
        match json {
            Ok(json) => {
                shown.json = json;
                shown.hits = (String::new(), Vec::new());
            }
            Err(err) => self.report(&err),
        }
    }

    /// Steps the selected entry through as copied, beautified and minified.
    pub(crate) fn next_json_style(&mut self) {
        let query = self.query.trim().to_owned();
        let Some(shown) = self.selected_preview(&query) else {
            return;
        };
        let next = match shown.json_style() {
            None => Some(JsonStyle::Beautified),
            Some(JsonStyle::Beautified) => Some(JsonStyle::Minified),
            Some(JsonStyle::Minified) => None,
        };
        self.show_json(next);
    }

    pub(super) fn drop_preview(&mut self) {
        self.preview = None;
    }

    /// Ids are reused after a delete, so a cached preview must go with its entry: otherwise the
    /// next copy would show the old, possibly secret, text.
    pub(super) fn prune_preview(&mut self) {
        if let Some(preview) = &self.preview
            && !self.entries.iter().any(|entry| entry.id == preview.id)
        {
            self.preview = None;
        }
    }
}

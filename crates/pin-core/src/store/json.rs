use rusqlite::{OptionalExtension, params};

use super::Store;
use super::details::MAX_DETAIL_TEXT_BYTES;
use crate::content;
use crate::error::{Error, Result};
use crate::json::{self, JsonStyle};
use crate::model::{EntryId, FormatKind};

/// Indentation can multiply a deeply nested text; formatting runs on the UI thread.
const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;

impl Store {
    /// The entry's JSON text laid out in `style`; `Error::NotJson` unless `Details::json` is set.
    pub fn json(&self, id: EntryId, style: JsonStyle) -> Result<String> {
        let text = self.json_up_to(id, style, MAX_RESULT_BYTES)?;
        if text.len() > MAX_RESULT_BYTES {
            return Err(Error::JsonTooLarge);
        }
        Ok(text)
    }

    /// The start of `json`, cut like `Details::text`.
    pub fn json_preview(&self, id: EntryId, style: JsonStyle) -> Result<String> {
        let text = self.json_up_to(id, style, MAX_DETAIL_TEXT_BYTES)?;
        Ok(content::display_text(
            text.as_bytes(),
            MAX_DETAIL_TEXT_BYTES,
        ))
    }

    fn json_up_to(&self, id: EntryId, style: JsonStyle, max: usize) -> Result<String> {
        let row = self
            .conn
            .prepare_cached("SELECT id FROM formats WHERE entry_id = ?1 AND kind = ?2")?
            .query_row(params![id, FormatKind::Text], |row| row.get(0))
            .optional()?;
        let Some(row) = row else {
            self.get(id)?;
            return Err(Error::NotJson);
        };
        let data = self.read_prefix(row, json::MAX_BYTES + 1)?;
        let text = json::parse(&data).ok_or(Error::NotJson)?;
        Ok(json::format(text, style, max))
    }
}

use std::fmt;

use rusqlite::params;

use super::Store;
use crate::error::{Error, Result};
use crate::model::Timestamp;
use crate::tools::{Tool, ToolForm};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PresetId(pub(crate) i64);

/// A tool with its settings saved under a name.
#[derive(Clone, PartialEq, Eq)]
pub struct Preset {
    pub id: PresetId,
    pub name: String,
    pub form: ToolForm,
}

impl fmt::Debug for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Preset")
            .field("id", &self.id)
            .field("form", &self.form)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Saved presets by name, without those of tools this version doesn't know.
    pub fn presets(&self) -> Result<Vec<Preset>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id, name, tool, params FROM tool_presets")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut presets = Vec::new();
        for row in rows {
            let (id, name, tool, params) = row?;
            let (Some(tool), Ok(params)) = (Tool::from_id(&tool), serde_json::from_str(&params))
            else {
                tracing::warn!(id, "skipped an unreadable tool preset");
                continue;
            };
            presets.push(Preset {
                id: PresetId(id),
                name,
                form: ToolForm::from_json(tool, &params),
            });
        }
        presets.sort_by_cached_key(|preset| preset.name.to_lowercase());
        Ok(presets)
    }

    /// Saves the settings of `form` under `name`, replacing a preset of that name. Typed keys and
    /// one-off data are not stored.
    pub fn save_preset(&mut self, name: &str, form: &ToolForm) -> Result<PresetId> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyPresetName);
        }
        let id = self
            .conn
            .prepare_cached(
                "INSERT INTO tool_presets (name, tool, params, created_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (name) DO UPDATE SET tool = excluded.tool, params = excluded.params
                 RETURNING id",
            )?
            .query_row(
                params![
                    name,
                    form.tool().id(),
                    form.to_json().to_string(),
                    Timestamp::now()
                ],
                |row| row.get(0),
            )?;
        Ok(PresetId(id))
    }

    pub fn delete_preset(&mut self, id: PresetId) -> Result<()> {
        self.conn
            .execute("DELETE FROM tool_presets WHERE id = ?1", [id.0])?;
        Ok(())
    }
}

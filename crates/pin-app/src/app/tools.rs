use eframe::egui;
use pin_clipboard::Privacy;
use pin_core::tools::{Encoding, Param, Tool, ToolError, ToolForm};
use pin_core::{
    Entry, EntryId, Format, FormatKind, NewEntry, Preset, PresetId, Secret, SecretId, VaultStatus,
};
use zeroize::Zeroizing;

use super::vault::Then;
use super::{App, Focus, Mode};

/// Longer texts are laid out again on every edit, which would make typing lag.
const MAX_INPUT_BYTES: usize = 64 * 1024;
const RECENT: usize = 12;

type ActionResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolItem {
    Preset(PresetId),
    Tool(Tool),
}

/// One line of the tools list: a saved preset or a tool.
pub(crate) struct ToolRow {
    pub item: ToolItem,
    pub tool: Tool,
    pub name: String,
    pub detail: &'static str,
}

/// Where the key in the form comes from.
pub(crate) enum KeySource {
    Typed,
    Secret(Zeroizing<String>),
    /// It names a secret that can't be read until the vault is unlocked.
    Locked,
    /// The secret was deleted or holds no text.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormFocus {
    /// In the search, or nowhere.
    Outside,
    Field,
    /// The field that takes several lines.
    Lines,
    /// A drop-down or button, which has its own use for Enter.
    Control,
}

/// The selected tool with its arguments and what they give.
pub(crate) struct OpenTool {
    pub item: ToolItem,
    pub form: ToolForm,
    pub result: Result<Zeroizing<String>, ToolError>,
    pub key: KeySource,
    /// The name being typed to save the settings under.
    pub naming: Option<String>,
    pub note: Option<&'static str>,
    /// Where the keyboard was in the last frame: egui drops the focus on Esc before the key can be
    /// handled.
    pub focus: FormFocus,
}

#[derive(Default)]
pub(crate) struct Tools {
    presets: Vec<Preset>,
    pub rows: Vec<ToolRow>,
    pub open: Option<OpenTool>,
    /// The data to work on, carried from tool to tool; at first the last copied text.
    input: Option<Zeroizing<String>>,
    /// Texts from history to fill a field with.
    pub recent: Vec<Entry>,
    /// Secrets that can be used as a key, once the vault is unlocked.
    pub keys: Option<Vec<Secret>>,
}

impl OpenTool {
    fn run(&mut self) {
        self.result = self.form.run();
    }
}

impl Tools {
    fn list(&mut self, query: &str) {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let named = |name: &str| {
            let name = name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        };
        let presets = self
            .presets
            .iter()
            .filter(|preset| named(&preset.name))
            .map(|preset| ToolRow {
                item: ToolItem::Preset(preset.id),
                tool: preset.form.tool(),
                name: preset.name.clone(),
                detail: preset.form.tool().label(),
            });
        let tools = Tool::ALL
            .iter()
            .filter(|tool| tool.matches(query))
            .map(|&tool| ToolRow {
                item: ToolItem::Tool(tool),
                tool,
                name: tool.label().to_owned(),
                detail: tool.description(),
            });
        self.rows = presets.chain(tools).collect();
    }

    /// Whether `name` belongs to a saved preset other than the open one.
    pub fn replaces_other(&self, name: &str, open: ToolItem) -> bool {
        self.presets
            .iter()
            .any(|p| p.name == name.trim() && ToolItem::Preset(p.id) != open)
    }

    fn form(&self, item: ToolItem) -> Option<ToolForm> {
        match item {
            ToolItem::Tool(tool) => Some(ToolForm::new(tool)),
            ToolItem::Preset(id) => self
                .presets
                .iter()
                .find(|preset| preset.id == id)
                .map(|preset| preset.form.clone()),
        }
    }
}

impl App {
    pub(super) fn refresh_tools(&mut self) -> pin_core::Result<()> {
        // Every command ends with a refresh, also one that hid the window and dropped the form.
        if !self.is_shown() {
            return Ok(());
        }
        self.vault_status = self.store.vault().status()?;
        // Asking for the status already ends an expired session, so `tick` won't report it.
        if self.vault_status != VaultStatus::Unlocked {
            self.lock_key();
        }
        self.tools.presets = self.store.presets()?;
        let query = self.search_text().trim().to_owned();
        self.tools.list(&query);
        self.selected = self.selected.min(self.tools.rows.len().saturating_sub(1));
        self.open_tool();
        if self.vault_status == VaultStatus::Unlocked
            && let Some(open) = &self.tools.open
            && matches!(open.key, KeySource::Locked)
        {
            self.load_key();
        }
        Ok(())
    }

    /// Opens the selected tool unless it is open already.
    pub(crate) fn open_tool(&mut self) {
        // The frame in which the window hides is still drawn.
        if !self.is_shown() {
            return;
        }
        let item = self.tools.rows.get(self.selected).map(|row| row.item);
        if self.tools.open.as_ref().map(|open| open.item) == item {
            return;
        }
        if self.tools.open.take().is_some() {
            self.forget_text_state = true;
        }
        let Some((item, mut form)) = item.and_then(|item| Some((item, self.tools.form(item)?)))
        else {
            return;
        };
        if self.tools.input.is_none() {
            self.tools.input = Some(self.last_copied());
            self.tools.recent = self
                .store
                .latest_texts(RECENT)
                .inspect_err(|err| tracing::warn!(%err, "recent texts unavailable"))
                .unwrap_or_default();
        }
        if let (Some(data), Some(input)) = (form.bytes_mut(Param::Data), &self.tools.input)
            && data.encoding != Encoding::Template
        {
            data.text.clone_from(input);
        }
        self.tools.open = Some(OpenTool {
            item,
            result: form.run(),
            form,
            key: KeySource::Typed,
            naming: None,
            note: None,
            focus: FormFocus::Outside,
        });
        self.load_key();
    }

    fn last_copied(&self) -> Zeroizing<String> {
        let text = self.store.latest().and_then(|entry| match entry {
            Some(entry) if entry.kind == FormatKind::Text => {
                self.store.text(entry.id, MAX_INPUT_BYTES)
            }
            _ => Ok(None),
        });
        Zeroizing::new(
            text.inspect_err(|err| tracing::warn!(%err, "last copied text unavailable"))
                .ok()
                .flatten()
                .unwrap_or_default(),
        )
    }

    /// Opens tools with the text of a history entry as the data.
    pub(super) fn use_in_tools(&mut self, id: EntryId) -> ActionResult {
        let text = self
            .store
            .text(id, MAX_INPUT_BYTES)?
            .ok_or("This text is too large for tools.")?;
        self.drop_tools();
        self.tools.recent = self.store.latest_texts(RECENT)?;
        self.tools.input = Some(Zeroizing::new(text));
        self.query = Mode::Tools.query("");
        self.selected = 0;
        self.scroll_to_selected = true;
        self.focus = Focus::Search;
        Ok(())
    }

    /// The whole text of a history entry, to fill a field with.
    pub(crate) fn text_of(&mut self, id: EntryId) -> Option<Zeroizing<String>> {
        match self.store.text(id, MAX_INPUT_BYTES) {
            Ok(Some(text)) => return Some(Zeroizing::new(text)),
            Ok(None) => self.error = Some("This text is too large for tools.".to_owned()),
            Err(err) => self.report(&err),
        }
        None
    }

    /// Runs the tool again after an edit of its form.
    pub(crate) fn tool_edited(&mut self) {
        let Some(open) = &mut self.tools.open else {
            return;
        };
        open.form.sync_variables();
        open.note = None;
        if let Some(data) = open.form.bytes(Param::Data)
            && data.encoding != Encoding::Template
        {
            self.tools.input = Some(data.text.clone());
        }
        open.run();
    }

    /// Runs the tool again for another random result.
    pub(crate) fn run_tool_again(&mut self) {
        if let Some(open) = &mut self.tools.open {
            open.run();
        }
    }

    pub(crate) fn detect_settings(&mut self) {
        let Some(open) = &mut self.tools.open else {
            return;
        };
        let missing = |param| {
            let bytes = open.form.bytes(param);
            bytes.is_none_or(|bytes| bytes.text.is_empty())
        };
        if missing(Param::Data) || missing(Param::Key) {
            return;
        }
        if let Some(found) = open.form.detect() {
            open.form = found.form;
            open.run();
            open.note = Some(if found.certain {
                "Found settings that decrypt this data"
            } else {
                "Reads as text; if the start is cut, enter the IV"
            });
        } else {
            open.note = Some("None of the usual settings decrypt this data with this key");
        }
    }

    /// Fills the key from the secret the form names, if there is one.
    fn load_key(&mut self) {
        let reference = self.tools.open.as_ref().and_then(|open| {
            let key = open.form.bytes(Param::Key)?;
            key.secret.clone()
        });
        let Some(reference) = reference else {
            return;
        };
        let mut vault = self.store.vault();
        let found = vault.resolve(&reference).and_then(|id| {
            let Some(id) = id else {
                return Ok(None);
            };
            let name = vault.secrets()?.into_iter().find(|s| s.id == id);
            let name = name.map(|s| Zeroizing::new(s.name.clone()));
            Ok(name.zip(vault.text(id)?))
        });
        let (source, text) = match found {
            Ok(Some((name, text))) => (KeySource::Secret(name), text),
            Ok(None) => (KeySource::Gone, Zeroizing::default()),
            Err(pin_core::Error::VaultLocked | pin_core::Error::VaultMissing) => {
                (KeySource::Locked, Zeroizing::default())
            }
            Err(err) => {
                self.report(&err);
                (KeySource::Gone, Zeroizing::default())
            }
        };
        if let Some(open) = &mut self.tools.open {
            if let Some(key) = open.form.bytes_mut(Param::Key) {
                key.text = text;
            }
            open.key = source;
            open.run();
        }
    }

    /// Lists the secrets a key can be taken from, once per unlock: listing counts as vault use.
    pub(crate) fn load_key_choices(&mut self) {
        if self.tools.keys.is_some() || self.vault_status != VaultStatus::Unlocked {
            return;
        }
        let secrets = self.store.vault().secrets().unwrap_or_else(|err| {
            self.report(&err);
            Vec::new()
        });
        let texts = secrets.into_iter().filter(|s| s.kind == FormatKind::Text);
        self.tools.keys = Some(texts.collect());
    }

    pub(crate) fn pick_key(&mut self, id: SecretId) {
        match self.store.vault().reference(id) {
            Ok(reference) => {
                if let Some(open) = &mut self.tools.open
                    && let Some(key) = open.form.bytes_mut(Param::Key)
                {
                    key.secret = Some(reference);
                    open.note = None;
                }
                self.load_key();
            }
            Err(err) => self.report(&err),
        }
    }

    /// Goes back to typing the key.
    pub(crate) fn type_key(&mut self) {
        if let Some(open) = &mut self.tools.open {
            if let Some(key) = open.form.bytes_mut(Param::Key) {
                key.clear();
            }
            open.key = KeySource::Typed;
            open.run();
        }
    }

    pub(crate) fn unlock_for_key(&mut self) {
        self.open_vault_sheet(Then::UseKey);
    }

    /// Takes a key that came from the vault, and what it decrypted, off the screen and memory.
    pub(super) fn lock_key(&mut self) {
        self.tools.keys = None;
        if let Some(open) = &mut self.tools.open
            && let Some(key) = open.form.bytes_mut(Param::Key)
            && key.secret.is_some()
        {
            key.text = Zeroizing::default();
            open.key = KeySource::Locked;
            open.run();
        }
    }

    pub(super) fn copy_result(&mut self, ctx: &egui::Context) -> ActionResult {
        let Some(open) = &self.tools.open else {
            return Ok(());
        };
        let Ok(text) = &open.result else {
            return Ok(());
        };
        let formats = Zeroizing::new(vec![Format::new(FormatKind::Text, text.as_bytes())]);
        if open.form.tool().reveals_secret() {
            self.copy_concealed(&formats)?;
        } else {
            self.write_clipboard(&formats, Privacy::Normal)?;
            self.store.insert(NewEntry {
                formats: formats.to_vec(),
                source_app: Some("Pin".to_owned()),
            })?;
        }
        self.hide(ctx);
        Ok(())
    }

    /// Starts typing a name for the open settings; those of a preset start with its own name.
    pub(crate) fn name_preset(&mut self) {
        let name = self
            .tools
            .rows
            .get(self.selected)
            .and_then(|row| matches!(row.item, ToolItem::Preset(_)).then(|| row.name.clone()));
        if let Some(open) = &mut self.tools.open {
            open.naming = Some(name.unwrap_or_default());
            self.focus = Focus::Tool;
        }
    }

    pub(super) fn save_preset(&mut self) -> ActionResult {
        let Some(open) = &mut self.tools.open else {
            return Ok(());
        };
        let Some(name) = &open.naming else {
            return Ok(());
        };
        let id = self.store.save_preset(name, &open.form)?;
        open.naming = None;
        open.item = ToolItem::Preset(id);
        open.note = Some("Saved without typed keys and one-off data");
        self.query = Mode::Tools.query("");
        self.tools.presets = self.store.presets()?;
        self.tools.list("");
        let saved = |row: &ToolRow| row.item == ToolItem::Preset(id);
        self.selected = self.tools.rows.iter().position(saved).unwrap_or(0);
        self.scroll_to_selected = true;
        self.focus = Focus::Search;
        Ok(())
    }

    /// Forgets everything entered and computed, along with egui's undo history of it.
    pub(super) fn drop_tools(&mut self) {
        if self.tools.input.is_some() || self.tools.open.is_some() {
            self.forget_text_state = true;
        }
        self.tools.open = None;
        self.tools.input = None;
        self.tools.keys = None;
        self.tools.recent.clear();
    }
}

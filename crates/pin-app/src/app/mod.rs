mod actions;
mod mode;
mod preview;
mod thumbs;
mod tools;
mod vault;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use anyhow::Context as _;
use eframe::egui;
use pin_clipboard::{Clipboard, DEFAULT_INTERVAL, Privacy, WatchHandle};
use pin_core::{
    Entry, EntryId, Filter, Format, FormatKind, JsonStyle, Key, Keychain, NewEntry, Options,
    PinSlot, PresetId, Secret, SecretId, Store, VaultStatus,
};

pub use self::actions::{Actions, EntryAction, Item, Page, Target, entry_items, secret_items};
pub use self::mode::Mode;
pub(crate) use self::preview::Shown;
pub(crate) use self::tools::{FormFocus, KeySource, OpenTool, ToolItem, Tools};

use crate::events::{Event, Events};
use crate::hotkeys::{Action, Hotkeys};
use crate::platform;

use self::vault::{AltHold, PendingClear};
pub use self::vault::{LabelTarget, Revealed, Sheet, SheetAction, Then};

const LIST_LIMIT: usize = 200;

/// The database and its key. The key is read from the keychain only here, so macOS asks at
/// most once per launch; the thumbnail worker opens its connection with the same key.
pub struct Database {
    pub store: Store,
    key: Key,
    path: PathBuf,
}

pub fn open_database() -> anyhow::Result<Database> {
    let path = pin_core::default_database_path().context("locate history database")?;
    let keychain = Keychain::new(Keychain::DATABASE_ACCOUNT).context("open keychain")?;
    let key = Store::load_key(&path, &keychain).context("read the database key")?;
    let store = Store::open(&path, &key, Options::default()).context("open history database")?;
    Ok(Database { store, key, path })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Copy(EntryId),
    CopyJson(EntryId, JsonStyle),
    SetPinned(EntryId, bool),
    SetSlot(EntryId, Option<PinSlot>),
    Delete(EntryId),
    MoveToVault(EntryId),
    CopySecret(SecretId),
    EditSecret(SecretId),
    DeleteSecret(SecretId),
    LockSecrets,
    UseInTools(EntryId),
    CopyResult,
    SavePreset,
    DeletePreset(PresetId),
    SetLaunchAtLogin(bool),
    Sheet(SheetAction),
    Hide,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    None,
    Search,
    Sheet,
    /// The first field of the open tool that is still empty.
    Tool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    Hidden,
    Shown { had_focus: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reopen {
    Hotkey,
    Dock,
}

pub struct App {
    store: Store,
    clipboard: Option<Clipboard>,
    events: Receiver<Event>,
    pub(crate) query: String,
    pub(crate) filter: Filter,
    pub(crate) entries: Vec<Entry>,
    preview: Option<preview::Preview>,
    pub(crate) actions: Option<Actions>,
    pub(crate) selected: usize,
    pub(crate) focus: Focus,
    pub(crate) error: Option<String>,
    pub(crate) scroll_to_selected: bool,
    pub(crate) secrets: Vec<Secret>,
    pub(crate) vault_status: VaultStatus,
    pub(crate) sheet: Option<Sheet>,
    pub(crate) sheet_error: Option<String>,
    pub(crate) revealed: Option<Revealed>,
    alt_hold: AltHold,
    shown_until: Option<(SecretId, std::time::Instant)>,
    lock_at: Option<std::time::Instant>,
    pending_clear: Option<PendingClear>,
    quiet_until: Option<std::time::Instant>,
    pub(crate) forget_text_state: bool,
    pub(crate) tools: Tools,
    thumbs: thumbs::Thumbnails,
    window: Window,
    reopen: Reopen,
    /// Whether pin starts at login; `None` when this copy can't, e.g. a build from source.
    pub(crate) launch_at_login: Option<bool>,
    quitting: bool,
    _hotkeys: Option<Hotkeys>,
    watch: Option<WatchHandle>,
}

impl App {
    /// `background`: started at login, so the window stays hidden until the hotkey.
    pub fn new(cc: &eframe::CreationContext<'_>, database: Database, background: bool) -> Self {
        let Database { store, key, path } = database;
        crate::view::install(&cc.egui_ctx);
        place_window(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let events = Events::new(tx, cc.egui_ctx.clone());
        let watch = {
            let events = events.clone();
            pin_clipboard::watch(DEFAULT_INTERVAL, move |entry| {
                events.send(Event::Captured(entry));
            })
        };
        let watch = watch
            .inspect_err(|err| tracing::warn!(%err, "clipboard history disabled"))
            .ok();
        let thumbs = thumbs::Thumbnails::spawn(events.clone(), path, key);
        {
            let events = events.clone();
            platform::watch_activation(move || events.send(Event::Activated));
        }
        let hotkeys = Hotkeys::register(events)
            .inspect_err(|err| tracing::warn!(%err, "global hotkeys disabled"))
            .ok();
        let reopen = if hotkeys.as_ref().is_some_and(Hotkeys::has_toggle) {
            Reopen::Hotkey
        } else {
            platform::show_in_dock();
            Reopen::Dock
        };
        crate::autostart::refresh();
        let launch_at_login = crate::autostart::available().then(crate::autostart::enabled);
        // Without a working hotkey a hidden window could never be opened.
        let window = if background && reopen == Reopen::Hotkey {
            Window::Hidden
        } else {
            if background {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
            Window::Shown { had_focus: false }
        };
        let clipboard = Clipboard::general()
            .inspect_err(|err| tracing::warn!(%err, "copying back disabled"))
            .ok();
        let mut app = Self {
            store,
            clipboard,
            events: rx,
            query: String::new(),
            filter: Filter::All,
            entries: Vec::new(),
            preview: None,
            actions: None,
            selected: 0,
            focus: Focus::Search,
            error: None,
            scroll_to_selected: true,
            secrets: Vec::new(),
            vault_status: VaultStatus::Locked,
            sheet: None,
            sheet_error: None,
            revealed: None,
            alt_hold: AltHold::Up,
            shown_until: None,
            lock_at: None,
            pending_clear: None,
            quiet_until: None,
            forget_text_state: false,
            tools: Tools::default(),
            thumbs,
            reopen,
            launch_at_login,
            window,
            quitting: false,
            _hotkeys: hotkeys,
            watch,
        };
        app.refresh();
        app
    }

    /// Returns whether `target` should grab keyboard focus this frame.
    pub(crate) fn take_focus(&mut self, target: Focus) -> bool {
        if self.focus == target {
            self.focus = Focus::None;
            true
        } else {
            false
        }
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.window != Window::Hidden
    }

    pub(crate) fn len(&self) -> usize {
        match self.mode() {
            Mode::History => self.entries.len(),
            Mode::Secrets => self.secrets.len(),
            Mode::Tools => self.tools.rows.len(),
        }
    }

    pub(crate) fn refresh(&mut self) {
        let mode = self.mode();
        if mode != Mode::Secrets {
            self.leave_secrets();
        }
        if mode != Mode::Tools {
            self.drop_tools();
        }
        let refreshed = match mode {
            Mode::History => self.refresh_history(),
            Mode::Secrets => self.refresh_secrets(),
            Mode::Tools => self.refresh_tools(),
        };
        if let Err(err) = refreshed {
            self.report(&err);
        }
        self.prune_actions();
        self.selected = self.selected.min(self.len().saturating_sub(1));
    }

    fn refresh_history(&mut self) -> pin_core::Result<()> {
        self.entries = self.store.search(&self.query, self.filter, LIST_LIMIT)?;
        self.prune_thumbnails();
        self.prune_preview();
        Ok(())
    }

    pub(crate) fn set_filter(&mut self, filter: Filter) {
        if self.filter != filter {
            self.filter = filter;
            self.selected = 0;
            self.scroll_to_selected = true;
            self.refresh();
        }
    }

    pub(crate) fn run(&mut self, ctx: &egui::Context, command: Command) {
        let result = match self.as_shown(command) {
            Command::Copy(id) => self.copy(id).map(|()| self.hide(ctx)),
            Command::CopyJson(id, style) => self.copy_json(id, style).map(|()| self.hide(ctx)),
            Command::SetPinned(id, pinned) => self.store.set_pinned(id, pinned).map_err(Into::into),
            Command::SetSlot(id, slot) => self.store.set_slot(id, slot).map_err(Into::into),
            Command::Delete(id) => self.store.delete(id).map_err(Into::into),
            Command::MoveToVault(id) => self.start_move(id),
            Command::CopySecret(id) => self.copy_secret(id).map(|()| self.hide(ctx)),
            Command::EditSecret(id) => {
                self.start_edit(id);
                Ok(())
            }
            Command::DeleteSecret(id) => {
                self.start_delete(id);
                Ok(())
            }
            Command::LockSecrets => {
                self.lock_now();
                Ok(())
            }
            Command::UseInTools(id) => self.use_in_tools(id),
            Command::CopyResult => self.copy_result(ctx),
            Command::SavePreset => self.save_preset(),
            Command::DeletePreset(id) => self.store.delete_preset(id).map_err(Into::into),
            Command::SetLaunchAtLogin(on) => crate::autostart::set(on)
                .map(|()| self.launch_at_login = Some(crate::autostart::enabled()))
                .map_err(Into::into),
            Command::Sheet(action) => {
                self.sheet_action(action);
                Ok(())
            }
            Command::Hide => {
                self.hide(ctx);
                Ok(())
            }
            Command::Quit if self.recovery_key_open() => Ok(()),
            Command::Quit => {
                self.clear_pending_secret();
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Ok(())
            }
        };
        match result {
            Ok(()) => self.error = None,
            Err(err) => self.report(&*err),
        }
        self.refresh();
    }

    pub(crate) fn track_focus(&mut self, ctx: &egui::Context) {
        match (self.window, ctx.input(|i| i.viewport().focused)) {
            (Window::Shown { .. }, Some(true)) => self.window = Window::Shown { had_focus: true },
            (Window::Shown { had_focus: true }, Some(false)) => self.hide(ctx),
            _ => {}
        }
    }

    pub(crate) fn intercept_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide(ctx);
        }
    }

    fn handle(&mut self, ctx: &egui::Context, event: Event) {
        match event {
            Event::Captured(entry) => {
                if let Err(err) = self.store.insert(entry) {
                    self.report(&err);
                }
                // Listing secrets counts as vault use; background copies must not hold it unlocked.
                if !self.secrets_mode() {
                    self.refresh_if_shown();
                }
            }
            Event::Thumbnail(id, thumb) => self.thumbnail_ready(ctx, id, thumb),
            Event::Activated if self.window == Window::Hidden => self.show(ctx),
            Event::Activated => {}
            Event::Hotkey(Action::Toggle) => match self.window {
                Window::Hidden => self.show(ctx),
                Window::Shown { had_focus: false } => {
                    platform::reveal();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Window::Shown { had_focus: true } => self.hide(ctx),
            },
            Event::Hotkey(Action::Slot(slot)) => {
                let copied = match self.store.by_slot(slot) {
                    Ok(Some(entry)) => self.copy(entry.id),
                    Ok(None) => Ok(()),
                    Err(err) => Err(err.into()),
                };
                if let Err(err) = copied {
                    self.report(&*err);
                }
                if !self.secrets_mode() {
                    self.refresh_if_shown();
                }
            }
        }
    }

    fn copy(&mut self, id: EntryId) -> Result<(), Box<dyn std::error::Error>> {
        let formats = self.store.formats(id)?;
        let written = self.write_clipboard(&formats, Privacy::Normal)?;
        tracing::debug!(%id, kinds = ?formats.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(), ?written, "copied entry to clipboard");
        self.store.touch(id)?;
        Ok(())
    }

    /// Copies the entry's JSON laid out in `style` and keeps the result as an entry of its own.
    fn copy_json(
        &mut self,
        id: EntryId,
        style: JsonStyle,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let formats = vec![Format::new(FormatKind::Text, self.store.json(id, style)?)];
        self.write_clipboard(&formats, Privacy::Normal)?;
        self.keep_result(id, formats)?;
        Ok(())
    }

    /// Stores `formats` made from the entry `id` as a new entry.
    fn keep_result(&mut self, id: EntryId, formats: Vec<Format>) -> pin_core::Result<EntryId> {
        let source_app = self.store.get(id)?.source_app;
        // In a full history the insert drops the least recently used entry, which could be `id`.
        self.store.touch(id)?;
        self.store.insert(NewEntry {
            formats,
            source_app,
        })
    }

    fn write_clipboard(
        &self,
        formats: &[Format],
        privacy: Privacy,
    ) -> Result<pin_clipboard::ChangeCount, pin_clipboard::Error> {
        let clipboard = self
            .clipboard
            .as_ref()
            .ok_or(pin_clipboard::Error::Unsupported)?;
        let written = clipboard.write(formats, privacy)?;
        if let Some(watch) = &self.watch {
            watch.ignore(written);
        }
        Ok(written)
    }

    fn show(&mut self, ctx: &egui::Context) {
        self.window = Window::Shown { had_focus: false };
        self.focus = Focus::Search;
        self.query.clear();
        self.filter = Filter::All;
        self.actions = None;
        self.error = None;
        self.selected = 0;
        self.scroll_to_selected = true;
        self.refresh();
        place_window(ctx);
        platform::reveal();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn hide(&mut self, ctx: &egui::Context) {
        platform::yield_focus();
        self.actions = None;
        self.hide_value();
        self.drop_preview();
        self.drop_tools();
        if self.mode() == Mode::Tools {
            // The Dock fallback keeps the window up; tools left open there would fill in again.
            self.query.clear();
            self.selected = 0;
        }
        self.forget_typed_text(ctx);
        if self.reopen == Reopen::Dock {
            self.window = Window::Shown { had_focus: false };
            return;
        }
        self.window = Window::Hidden;
        self.drop_thumbnails();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    /// Drops egui's undo history of every text field, so typed passwords and keys don't linger.
    pub(crate) fn forget_typed_text(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.forget_text_state) {
            ctx.data_mut(egui::util::IdTypeMap::remove_by_type::<egui::text_edit::TextEditState>);
        }
    }

    fn refresh_if_shown(&mut self) {
        if self.window != Window::Hidden {
            self.refresh();
        }
    }

    fn report(&mut self, err: &dyn std::error::Error) {
        tracing::warn!(%err, "action failed");
        self.error = Some(err.to_string());
    }
}

fn place_window(ctx: &egui::Context) {
    if let Some(origin) = platform::popup_origin(crate::view::WINDOW_SIZE) {
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(origin));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            self.handle(ctx, event);
        }
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show_ui(ui);
    }

    fn on_exit(&mut self) {
        self.clear_pending_secret();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        crate::view::transparent()
    }
}

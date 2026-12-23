use std::sync::mpsc;

use eframe::egui::{self, Event, Modifiers, RawInput, Rect, pos2, vec2};
use pin_core::tools::{Encoding, Param, ToolError};
use pin_core::{Format, FormatKind, KdfParams, Key, MasterPassword, NewSecret, Options, Store};

use super::*;

fn app(dir: &std::path::Path) -> App {
    let mut options = Options::default();
    options.vault.kdf = KdfParams {
        memory_kib: 64,
        iterations: 1,
        parallelism: 1,
    };
    let mut store = Store::open(
        dir.join("pin.db"),
        &Key::from_bytes(&mut [7; Key::LEN]),
        options,
    )
    .unwrap();
    let _recovery = store
        .vault()
        .create(&MasterPassword::new("pw".into()).unwrap())
        .unwrap();
    store
        .vault()
        .add(NewSecret {
            name: "url".into(),
            note: String::new(),
            formats: vec![Format::new(FormatKind::Text, "hunter2")],
        })
        .unwrap();
    let (_tx, events) = mpsc::channel();
    App {
        store,
        clipboard: None,
        events,
        query: Mode::Secrets.query(""),
        filter: Filter::All,
        entries: Vec::new(),
        preview: None,
        actions: None,
        selected: 0,
        focus: Focus::Search,
        error: None,
        scroll_to_selected: false,
        secrets: Vec::new(),
        vault_status: VaultStatus::Locked,
        sheet: None,
        sheet_error: None,
        revealed: None,
        alt_hold: vault::AltHold::Up,
        shown_until: None,
        lock_at: None,
        pending_clear: None,
        quiet_until: None,
        forget_text_state: false,
        tools: Tools::default(),
        thumbs: thumbs::Thumbnails::default(),
        window: Window::Shown { had_focus: true },
        reopen: Reopen::Hotkey,
        launch_at_login: None,
        quitting: false,
        _hotkeys: None,
        watch: None,
    }
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(780.0, 480.0))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.tick(ui.ctx());
        app.show_ui(ui);
    });
    out.textures_delta.clear();
}

#[test]
fn holding_alt_reveals_the_selected_secret() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.refresh();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, Vec::new());
    assert!(app.revealed.is_none());
    let alt = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };
    frame(&ctx, &mut app, vec![Event::ModifiersChanged(alt)]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    frame(&ctx, &mut app, Vec::new());
    let shown = app
        .revealed
        .as_ref()
        .and_then(|r| r.text.as_deref().cloned());
    assert_eq!(shown.as_deref(), Some("hunter2"), "error: {:?}", app.error);
    frame(
        &ctx,
        &mut app,
        vec![Event::ModifiersChanged(Modifiers::NONE)],
    );
    assert!(app.revealed.is_none());
}

#[test]
fn show_button_reveals_until_clicked_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.refresh();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, Vec::new());
    let click = |app: &mut App, pos| {
        for pressed in [true, false] {
            let event = Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(&ctx, app, vec![Event::PointerMoved(pos), event]);
        }
        frame(&ctx, app, Vec::new());
    };
    // The Show button sits at the right of the value well in the preview.
    let button = pos2(720.0, 197.0);
    click(&mut app, button);
    let shown = app
        .revealed
        .as_ref()
        .and_then(|r| r.text.as_deref().cloned());
    assert_eq!(shown.as_deref(), Some("hunter2"), "error: {:?}", app.error);
    click(&mut app, button);
    assert!(app.revealed.is_none());
}

fn backspace() -> Event {
    Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn backspace_leaves_secrets_even_from_a_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.refresh();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, Vec::new());
    let id = app.secrets[0].id;
    app.start_delete(id);
    frame(&ctx, &mut app, Vec::new());
    frame(&ctx, &mut app, vec![backspace()]);
    assert!(!app.secrets_mode());
    assert!(app.sheet.is_none());
}

#[test]
fn unsaved_recovery_key_keeps_secrets_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.refresh();
    app.sheet = Some(Sheet::RecoveryKey {
        key: zeroize::Zeroizing::new("AAAA-BBBB".to_owned()),
        then: Then::Browse,
        saved: false,
    });
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, Vec::new());
    frame(&ctx, &mut app, vec![backspace()]);
    assert!(app.secrets_mode());
    assert!(app.sheet.is_some());
}

#[test]
fn json_layout_follows_the_shortcut_and_resets_with_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    app.query.clear();
    for text in ["plain", r#"{"a": [1]}"#] {
        app.store
            .insert(NewEntry {
                formats: vec![Format::new(FormatKind::Text, text)],
                source_app: None,
            })
            .unwrap();
    }
    app.refresh();
    let ctx = egui::Context::default();
    frame(&ctx, &mut app, Vec::new());
    let id = app.entries[0].id;
    let cycle = |app: &mut App| {
        let key = Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        frame(&ctx, app, vec![key]);
        let shown = app.selected_preview("").unwrap();
        shown.text().unwrap().to_owned()
    };
    assert_eq!(cycle(&mut app), "{\n  \"a\": [\n    1\n  ]\n}");
    assert_eq!(cycle(&mut app), r#"{"a":[1]}"#);
    assert_eq!(
        app.as_shown(Command::Copy(id)),
        Command::CopyJson(id, JsonStyle::Minified)
    );
    assert_eq!(cycle(&mut app), r#"{"a": [1]}"#);
    cycle(&mut app);

    let copies = |app: &App| {
        app.action_items()
            .iter()
            .filter(|item| matches!(item.action, EntryAction::CopyJson(_)))
            .count()
    };
    app.toggle_actions();
    assert_eq!(copies(&app), 2);
    app.close_actions();

    app.selected = 1;
    assert_eq!(cycle(&mut app), "plain");
    app.toggle_actions();
    assert_eq!(copies(&app), 0);
    app.close_actions();
    app.selected = 0;
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(app.as_shown(Command::Copy(id)), Command::Copy(id));
}

#[test]
fn keeping_a_result_in_a_full_history_spares_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let text = |text: &str| vec![Format::new(FormatKind::Text, text)];
    let limit = Options::default().history_limit.get();
    let ids: Vec<_> = (0..limit)
        .map(|n| {
            let entry = NewEntry {
                formats: text(&format!("[ {n} ]")),
                source_app: Some("Notes".into()),
            };
            app.store.insert(entry).unwrap()
        })
        .collect();
    let kept = app.keep_result(ids[0], text("[0]")).unwrap();
    assert!(app.store.get(ids[0]).is_ok());
    assert!(app.store.get(ids[1]).is_err());
    let kept = app.store.get(kept).unwrap();
    assert_eq!(kept.source_app.as_deref(), Some("Notes"));
}

fn key(key: egui::Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn copied(app: &mut App, text: &str) -> EntryId {
    app.store
        .insert(NewEntry {
            formats: vec![Format::new(FormatKind::Text, text)],
            source_app: None,
        })
        .unwrap()
}

/// Opens tools on the first match of `query`.
fn tools(ctx: &egui::Context, app: &mut App, query: &str) {
    app.query = Mode::Tools.query(query);
    app.focus = Focus::Search;
    app.refresh();
    frame(ctx, app, Vec::new());
    frame(ctx, app, Vec::new());
}

fn result(app: &App) -> String {
    let open = app.tools.open.as_ref().unwrap();
    open.result.as_ref().unwrap().to_string()
}

#[test]
fn a_uuid_is_made_from_the_last_copy_and_a_typed_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    copied(&mut app, "www.example.com");
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "newsha1");
    assert_eq!(app.tools.rows.len(), 1);
    let open = app.tools.open.as_ref().unwrap();
    assert!(open.result.as_ref().is_err_and(ToolError::is_missing));

    // Tab goes to the first empty field, which is the namespace.
    let tab = key(egui::Key::Tab, Modifiers::NONE);
    frame(&ctx, &mut app, vec![tab]);
    frame(&ctx, &mut app, vec![Event::Text("dns".into())]);
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(result(&app), "2ed6657d-e927-568b-95e1-2665a8aea6a2");

    // Esc only leaves the field; the next one clears the search, then history is back.
    let escape = || vec![key(egui::Key::Escape, Modifiers::NONE)];
    frame(&ctx, &mut app, escape());
    assert_eq!(result(&app), "2ed6657d-e927-568b-95e1-2665a8aea6a2");
    frame(&ctx, &mut app, Vec::new());
    frame(&ctx, &mut app, escape());
    assert_eq!(app.query, ">");
    frame(&ctx, &mut app, escape());
    assert_eq!(app.mode(), Mode::History);
    assert!(app.tools.open.is_none());
}

#[test]
fn a_preset_is_saved_found_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "uuid v5");
    let form = &mut app.tools.open.as_mut().unwrap().form;
    form.bytes_mut(Param::Namespace).unwrap().text = zeroize::Zeroizing::new("dns".into());
    let data = form.bytes_mut(Param::Data).unwrap();
    data.encoding = Encoding::Template;
    data.text = zeroize::Zeroizing::new("{host}.example.com".into());
    app.tool_edited();

    let save = key(egui::Key::S, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![save]);
    frame(&ctx, &mut app, Vec::new());
    frame(&ctx, &mut app, vec![Event::Text("host id".into())]);
    let enter = key(egui::Key::Enter, Modifiers::NONE);
    frame(&ctx, &mut app, vec![enter]);
    assert_eq!(app.error, None);
    let saved = app.tools.rows[0].item;
    assert!(matches!(saved, ToolItem::Preset(_)));

    app.query.clear();
    app.refresh();
    tools(&ctx, &mut app, "host");
    assert_eq!(app.tools.rows.len(), 1);
    let tab = key(egui::Key::Tab, Modifiers::NONE);
    frame(&ctx, &mut app, vec![tab]);
    frame(&ctx, &mut app, vec![Event::Text("www".into())]);
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(result(&app), "2ed6657d-e927-568b-95e1-2665a8aea6a2");

    frame(
        &ctx,
        &mut app,
        vec![key(egui::Key::Escape, Modifiers::NONE)],
    );
    frame(&ctx, &mut app, Vec::new());
    let delete = key(egui::Key::Backspace, Modifiers::COMMAND);
    frame(&ctx, &mut app, vec![delete]);
    assert!(app.store.presets().unwrap().is_empty());
}

#[test]
fn a_key_from_secrets_goes_away_when_they_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    copied(&mut app, "data");
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "hmac");
    let id = app.tools.keys.as_ref().unwrap()[0].id;
    app.pick_key(id);
    let signed = result(&app);
    app.lock_now();
    frame(&ctx, &mut app, Vec::new());
    let open = app.tools.open.as_ref().unwrap();
    assert!(open.result.is_err());
    assert!(open.form.bytes(Param::Key).unwrap().text.is_empty());
    assert!(app.tools.keys.is_none());

    app.unlock_for_key();
    frame(&ctx, &mut app, Vec::new());
    frame(&ctx, &mut app, vec![Event::Text("pw".into())]);
    app.sheet_action(SheetAction::Submit);
    assert!(app.sheet.is_none(), "{:?}", app.sheet_error);
    assert_eq!(app.mode(), Mode::Tools);
    assert_eq!(result(&app), signed);
}

#[test]
fn an_unlock_prompt_for_a_key_does_not_outlive_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "hmac");
    app.lock_now();
    app.unlock_for_key();
    frame(&ctx, &mut app, Vec::new());
    assert!(app.sheet.is_some());
    assert!(app.leave_to_history());
    app.refresh();
    assert_eq!(app.mode(), Mode::History);
    assert!(app.sheet.is_none());
}

#[test]
fn a_history_entry_opens_in_tools_as_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let first = copied(&mut app, "abc");
    copied(&mut app, "later");
    let ctx = egui::Context::default();
    app.query.clear();
    app.refresh();
    app.run(&ctx, Command::UseInTools(first));
    tools(&ctx, &mut app, "hash");
    assert_eq!(
        result(&app),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

/// Saves an HMAC preset that signs with the secret in the vault, and opens it.
fn open_preset_with_secret(ctx: &egui::Context, app: &mut App) {
    copied(app, "data");
    tools(ctx, app, "hmac");
    let id = app.tools.keys.as_ref().unwrap()[0].id;
    app.pick_key(id);
    app.name_preset();
    app.tools.open.as_mut().unwrap().naming = Some("sign".into());
    app.run(ctx, Command::SavePreset);
    assert!(!result(app).is_empty());
}

#[test]
fn hiding_drops_the_form_and_its_key_for_good() {
    for reopen in [Reopen::Hotkey, Reopen::Dock] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app(dir.path());
        app.reopen = reopen;
        let ctx = egui::Context::default();
        open_preset_with_secret(&ctx, &mut app);
        app.run(&ctx, Command::Hide);
        frame(&ctx, &mut app, Vec::new());
        assert!(app.tools.open.is_none());
        assert!(app.tools.keys.is_none());
        assert_eq!(app.mode(), Mode::History);
    }
}

#[test]
fn hiding_forgets_what_was_typed() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    copied(&mut app, "data");
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "hmac");
    frame(&ctx, &mut app, vec![key(egui::Key::Tab, Modifiers::NONE)]);
    frame(&ctx, &mut app, vec![Event::Text("hunter3".into())]);
    let states = || ctx.data(egui::util::IdTypeMap::count::<egui::text_edit::TextEditState>);
    assert!(states() > 0);
    app.hide(&ctx);
    assert_eq!(states(), 0);
}

#[test]
fn a_vault_that_expires_unnoticed_takes_its_key_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let ctx = egui::Context::default();
    open_preset_with_secret(&ctx, &mut app);
    // Unlike `lock_now`, this doesn't tell the app.
    app.store.vault().lock();
    app.refresh();
    let open = app.tools.open.as_ref().unwrap();
    assert!(open.result.is_err());
    assert!(open.form.bytes(Param::Key).unwrap().text.is_empty());
}

#[test]
fn keys_in_a_drop_down_do_not_reach_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    copied(&mut app, "data");
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "hmac");
    app.query = Mode::Tools.query("");
    app.selected = app.tools.rows.len() - 1;
    app.refresh();
    let hmac = |row: &tools::ToolRow| row.tool == pin_core::tools::Tool::Hmac;
    app.selected = app.tools.rows.iter().position(hmac).unwrap();
    let selected = app.selected;
    let press = |app: &mut App, k| frame(&ctx, app, vec![key(k, Modifiers::NONE)]);
    frame(&ctx, &mut app, Vec::new());
    press(&mut app, egui::Key::Tab);
    frame(&ctx, &mut app, vec![Event::Text("key".into())]);
    frame(&ctx, &mut app, Vec::new());
    let signed = result(&app);
    press(&mut app, egui::Key::Tab);
    frame(&ctx, &mut app, Vec::new());
    let focus = app.tools.open.as_ref().unwrap().focus;
    assert_eq!(focus, FormFocus::Control);
    press(&mut app, egui::Key::ArrowDown);
    press(&mut app, egui::Key::Escape);
    assert_eq!(app.selected, selected);
    assert_eq!(result(&app), signed);
}

#[test]
fn shift_enter_adds_a_line_to_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app(dir.path());
    let ctx = egui::Context::default();
    tools(&ctx, &mut app, "hash");
    frame(&ctx, &mut app, vec![key(egui::Key::Tab, Modifiers::NONE)]);
    frame(&ctx, &mut app, vec![Event::Text("a".into())]);
    let shift = Event::ModifiersChanged(Modifiers::SHIFT);
    let enter = key(egui::Key::Enter, Modifiers::SHIFT);
    frame(&ctx, &mut app, vec![shift, enter]);
    let open = app.tools.open.as_ref().unwrap();
    assert_eq!(open.form.bytes(Param::Data).unwrap().text.as_str(), "a\n");
    assert_eq!(app.error, None);
}

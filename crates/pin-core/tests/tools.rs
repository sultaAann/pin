#![expect(clippy::unwrap_used)]

mod common;

use common::{MemoryKeys, key, options, raw};
use pin_core::tools::{Encoding, Param, Tool, ToolForm};
use pin_core::{
    Error, Format, FormatKind, KeyStore as _, MasterPassword, NewEntry, NewSecret, Store,
};
use zeroize::Zeroizing;

fn store(dir: &std::path::Path) -> Store {
    let keys = MemoryKeys::default();
    keys.save(&key()).unwrap();
    Store::open_with_keys(dir.join("pin.db"), &keys, options()).unwrap()
}

fn set(form: &mut ToolForm, param: Param, encoding: Encoding, text: &str) {
    let bytes = form.bytes_mut(param).unwrap();
    bytes.encoding = encoding;
    bytes.text = Zeroizing::new(text.into());
    form.sync_variables();
}

#[test]
fn a_preset_keeps_settings_but_not_the_typed_key_or_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    let mut form = ToolForm::new(Tool::Hmac);
    set(&mut form, Param::Key, Encoding::Hex, "deadbeef");
    set(&mut form, Param::Data, Encoding::Base64, "aHVudGVyMg==");
    store.save_preset(" sign ", &form).unwrap();

    let preset = store.presets().unwrap().remove(0);
    assert_eq!(preset.name, "sign");
    let key = preset.form.bytes(Param::Key).unwrap();
    assert_eq!((key.encoding, key.text.as_str()), (Encoding::Hex, ""));
    let data = preset.form.bytes(Param::Data).unwrap();
    assert_eq!((data.encoding, data.text.as_str()), (Encoding::Base64, ""));
    let stored: String = raw(dir.path())
        .query_row("SELECT params FROM tool_presets", [], |row| row.get(0))
        .unwrap();
    assert!(!stored.contains("deadbeef") && !stored.contains("aHVudGVyMg"));
}

#[test]
fn a_preset_keeps_its_namespace_and_template() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    let mut form = ToolForm::new(Tool::UuidV5);
    set(&mut form, Param::Namespace, Encoding::Uuid, "dns");
    set(
        &mut form,
        Param::Data,
        Encoding::Template,
        "{user}.example.com",
    );
    form.variables[0].value = Zeroizing::new("one-off".into());
    let id = store.save_preset("host", &form).unwrap();

    let mut loaded = store.presets().unwrap().remove(0).form;
    assert_eq!(loaded.variables[0].name, "user");
    assert!(loaded.variables[0].value.is_empty());
    loaded.variables[0].value = Zeroizing::new("www".into());
    assert_eq!(
        *loaded.run().unwrap(),
        "2ed6657d-e927-568b-95e1-2665a8aea6a2"
    );

    let again = store.save_preset("host", &ToolForm::new(Tool::UuidV4));
    assert_eq!(again.unwrap(), id);
    let presets = store.presets().unwrap();
    assert_eq!((presets.len(), presets[0].form.tool()), (1, Tool::UuidV4));
    store.delete_preset(id).unwrap();
    assert!(store.presets().unwrap().is_empty());
    assert!(matches!(
        store.save_preset(" ", &form),
        Err(Error::EmptyPresetName)
    ));
}

#[test]
fn a_nonce_is_kept_for_decrypting_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    for (tool, kept) in [(Tool::Encrypt, ""), (Tool::Decrypt, "00ff")] {
        let mut form = ToolForm::new(tool);
        set(&mut form, Param::Nonce, Encoding::Hex, "00ff");
        store.save_preset("nonce", &form).unwrap();
        let loaded = store.presets().unwrap().remove(0).form;
        assert_eq!(loaded.bytes(Param::Nonce).unwrap().text.as_str(), kept);
    }
}

#[test]
fn presets_of_unknown_tools_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    store
        .save_preset("known", &ToolForm::new(Tool::Hash))
        .unwrap();
    raw(dir.path())
        .execute_batch(
            "INSERT INTO tool_presets (name, tool, params, created_at) VALUES
             ('new', 'from-the-future', '{}', 0), ('broken', 'hash', '{', 0),
             ('partial', 'hash', '{\"algorithm\":\"sha3\"}', 0);",
        )
        .unwrap();
    let names: Vec<_> = store
        .presets()
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["known", "partial"]);
}

#[test]
fn a_secret_reference_never_moves_to_another_secret() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    let _recovery = store
        .vault()
        .create(&MasterPassword::new("pw".into()).unwrap())
        .unwrap();
    let secret = |text: &str| NewSecret {
        name: "key".into(),
        note: String::new(),
        formats: vec![Format::new(FormatKind::Text, text)],
    };
    let old = store.vault().add(secret("old key\n")).unwrap();
    let reference = store.vault().reference(old).unwrap();
    let mut form = ToolForm::new(Tool::Decrypt);
    form.bytes_mut(Param::Key).unwrap().secret = Some(reference.clone());
    store.save_preset("open", &form).unwrap();

    let loaded = store.presets().unwrap().remove(0).form;
    let stored = loaded.bytes(Param::Key).unwrap().secret.clone().unwrap();
    assert_eq!(stored, reference);
    assert_eq!(store.vault().resolve(&stored).unwrap(), Some(old));
    assert_eq!(
        store
            .vault()
            .text(old)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("old key\n")
    );

    store.vault().delete(old).unwrap();
    let new = store.vault().add(secret("new key")).unwrap();
    assert_eq!(new, old, "SQLite reuses the row id");
    assert_eq!(store.vault().resolve(&stored).unwrap(), None);
    store.vault().lock();
    assert!(matches!(
        store.vault().resolve(&stored),
        Err(Error::VaultLocked)
    ));
}

#[test]
fn an_entry_text_is_whole_or_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store(dir.path());
    assert!(store.latest().unwrap().is_none());
    let mut add = |kind, text: &str| {
        let formats = vec![Format::new(kind, text)];
        store
            .insert(NewEntry {
                formats,
                source_app: None,
            })
            .unwrap()
    };
    let pinned = add(FormatKind::Text, "pinned");
    let id = add(FormatKind::Text, " a\r\nb \n");
    let html = add(FormatKind::Html, "<b>x</b>");
    assert_eq!(store.latest().unwrap().unwrap().id, html);
    store.set_pinned(pinned, true).unwrap();
    store.touch(id).unwrap();
    assert_eq!(store.latest().unwrap().unwrap().id, id);
    let texts: Vec<_> = store
        .latest_texts(5)
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(texts, [id, pinned]);
    assert_eq!(store.text(id, 8).unwrap().as_deref(), Some(" a\r\nb \n"));
    assert_eq!(store.text(id, 6).unwrap(), None);
    assert_eq!(store.text(html, 100).unwrap(), None);
}

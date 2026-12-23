use std::mem;

use rusqlite::{Connection, OptionalExtension, params};
use zeroize::{Zeroize, Zeroizing};

use super::Vault;
use super::codec::{Reader, encode};
use super::model::{NewSecret, Secret, SecretId, SecretLabel, SecretRef};
use super::session::{SecretUid, Session, active_session};
use crate::content;
use crate::error::{Error, Result};
use crate::model::{EntryId, Format, FormatKind, Timestamp};
use crate::store::{checkpoint, delete_entry, load_formats, write_tx};

const AAD_SECRET_META: &[u8] = b"pin/secret/meta";
const AAD_SECRET_FORMAT: &[u8] = b"pin/secret/format";
const REVEAL_BYTES: usize = 16 * 1024;

struct MetaRef<'a> {
    name: &'a str,
    note: &'a str,
    kind: &'a FormatKind,
    size: u64,
    formats: u64,
}

struct Meta {
    name: String,
    note: String,
    kind: FormatKind,
    size: u64,
    formats: u64,
}

impl Drop for Meta {
    fn drop(&mut self) {
        self.name.zeroize();
        self.note.zeroize();
    }
}

type SecretRow = (SecretId, Vec<u8>, Vec<u8>, Timestamp, Timestamp);

impl Vault<'_> {
    pub fn add(&mut self, mut new: NewSecret) -> Result<SecretId> {
        let tx = write_tx(self.conn)?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let id = insert(
            &tx,
            session,
            &new.name,
            &new.note,
            mem::take(&mut new.formats),
        )?;
        tx.commit()?;
        Ok(id)
    }

    #[expect(clippy::needless_pass_by_value)]
    pub fn move_from_history(&mut self, entry: EntryId, label: SecretLabel) -> Result<SecretId> {
        let tx = write_tx(self.conn)?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let formats = load_formats(&tx, entry)?;
        let id = insert(&tx, session, &label.name, &label.note, formats)?;
        delete_entry(&tx, entry)?;
        tx.commit()?;
        checkpoint(self.conn);
        Ok(id)
    }

    pub fn secrets(&mut self) -> Result<Vec<Secret>> {
        let tx = self.conn.transaction()?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let rows = {
            let mut stmt =
                tx.prepare_cached("SELECT id, uid, meta, created_at, updated_at FROM secrets")?;
            stmt.query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<SecretRow>>>()?
        };
        tx.commit()?;
        let mut secrets = rows
            .into_iter()
            .map(|(id, uid, meta, created_at, updated_at)| {
                let mut meta = open_meta(session, &SecretUid::from_slice(&uid)?, &meta)?;
                Ok(Secret {
                    id,
                    name: mem::take(&mut meta.name),
                    note: mem::take(&mut meta.note),
                    kind: mem::replace(&mut meta.kind, FormatKind::Text),
                    size: meta.size,
                    created_at,
                    updated_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        secrets.sort_by(|a, b| {
            a.name
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(b.name.chars().flat_map(char::to_lowercase))
                .then(a.id.cmp(&b.id))
        });
        Ok(secrets)
    }

    pub fn formats(&mut self, id: SecretId) -> Result<Zeroizing<Vec<Format>>> {
        let tx = self.conn.transaction()?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let (uid, meta) = load_meta(&tx, session, id)?;
        let sealed = {
            let mut stmt = tx.prepare_cached(
                "SELECT data FROM secret_formats WHERE secret_id = ?1 ORDER BY id",
            )?;
            stmt.query_map([id], |row| row.get::<_, Vec<u8>>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        if u64::try_from(sealed.len()).ok() != Some(meta.formats) {
            return Err(Error::Corrupt);
        }
        let mut formats = Zeroizing::new(Vec::with_capacity(sealed.len()));
        for (index, data) in sealed.iter().enumerate() {
            let plain = open_format(session, &uid, index, sealed.len(), data)?;
            let mut reader = Reader::new(&plain);
            let kind = FormatKind::from_mime(reader.take_str()?);
            let data = reader.take()?.to_vec();
            reader.finish()?;
            formats.push(Format { kind, data });
        }
        Ok(formats)
    }

    /// The secret's value as text for a deliberate reveal: its plain text cut to 16 KiB, or its
    /// file paths one per line. Images have no text form and give `None`.
    pub fn reveal(&mut self, id: SecretId) -> Result<Option<Zeroizing<String>>> {
        let formats = self.formats(id)?;
        let text = if formats.iter().any(|f| f.kind == FormatKind::Png) {
            None
        } else if let Some(text) = formats.iter().find(|f| f.kind == FormatKind::Text) {
            Some(content::display_text(&text.data, REVEAL_BYTES))
        } else {
            formats
                .iter()
                .find(|f| f.kind == FormatKind::Files)
                .map(|files| Zeroizing::new(content::file_paths(&files.data)).join("\n"))
        };
        Ok(text.map(Zeroizing::new))
    }

    /// The secret's whole plain text; `None` when it has none or it is not UTF-8.
    pub fn text(&mut self, id: SecretId) -> Result<Option<Zeroizing<String>>> {
        let formats = self.formats(id)?;
        let text = formats.iter().find(|f| f.kind == FormatKind::Text);
        Ok(text
            .and_then(|f| std::str::from_utf8(&f.data).ok())
            .map(|text| Zeroizing::new(text.to_owned())))
    }

    pub fn reference(&mut self, id: SecretId) -> Result<SecretRef> {
        let tx = self.conn.transaction()?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let (uid, _) = load_meta(&tx, session, id)?;
        Ok(SecretRef(uid.as_bytes().to_vec()))
    }

    /// The secret `reference` names, unless it was deleted.
    pub fn resolve(&mut self, reference: &SecretRef) -> Result<Option<SecretId>> {
        let tx = self.conn.transaction()?;
        active_session(self.session, &tx, self.options.auto_lock)?;
        Ok(tx
            .prepare_cached("SELECT id FROM secrets WHERE uid = ?1")?
            .query_row([&reference.0], |row| row.get(0))
            .optional()?)
    }

    #[expect(clippy::needless_pass_by_value)]
    pub fn update(&mut self, id: SecretId, label: SecretLabel) -> Result<()> {
        let tx = write_tx(self.conn)?;
        let session = active_session(self.session, &tx, self.options.auto_lock)?;
        let (uid, old) = load_meta(&tx, session, id)?;
        let meta = MetaRef {
            name: checked_name(&label.name)?,
            note: &label.note,
            kind: &old.kind,
            size: old.size,
            formats: old.formats,
        };
        tx.execute(
            "UPDATE secrets SET meta = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, seal_meta(session, &uid, &meta)?, Timestamp::now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete(&mut self, id: SecretId) -> Result<()> {
        let tx = write_tx(self.conn)?;
        active_session(self.session, &tx, self.options.auto_lock)?;
        if tx.execute("DELETE FROM secrets WHERE id = ?1", [id])? == 0 {
            return Err(Error::SecretNotFound(id));
        }
        tx.commit()?;
        Ok(())
    }
}

fn insert(
    conn: &Connection,
    session: &Session,
    name: &str,
    note: &str,
    formats: Vec<Format>,
) -> Result<SecretId> {
    let formats = Zeroizing::new(content::normalize(formats));
    let name = checked_name(name)?;
    if formats.is_empty() {
        return Err(Error::Empty);
    }
    let uid = SecretUid::random()?;
    let kind = content::primary_kind(&formats);
    let meta = MetaRef {
        name,
        note,
        kind: &kind,
        size: u64::try_from(content::size(&formats)).unwrap_or(u64::MAX),
        formats: u64::try_from(formats.len()).unwrap_or(u64::MAX),
    };
    let now = Timestamp::now();
    conn.execute(
        "INSERT INTO secrets (uid, meta, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
        params![uid.as_bytes(), seal_meta(session, &uid, &meta)?, now],
    )?;
    let id = SecretId(conn.last_insert_rowid());
    let mut stmt =
        conn.prepare_cached("INSERT INTO secret_formats (secret_id, data) VALUES (?1, ?2)")?;
    for (index, format) in formats.iter().enumerate() {
        let plain = encode(&[format.kind.as_str().as_bytes(), &format.data]);
        stmt.execute(params![
            id,
            seal_format(session, &uid, index, formats.len(), &plain)?
        ])?;
    }
    Ok(id)
}

// Index and count bind each format to its position, so rows cannot be reordered or duplicated
// without failing decryption; the count sealed in the meta catches dropped rows.
fn position(index: usize, count: usize) -> [[u8; 8]; 2] {
    let as_bytes = |n: usize| u64::try_from(n).unwrap_or(u64::MAX).to_le_bytes();
    [as_bytes(index), as_bytes(count)]
}

fn seal_format(
    session: &Session,
    uid: &SecretUid,
    index: usize,
    count: usize,
    plain: &[u8],
) -> Result<Vec<u8>> {
    let [index, count] = position(index, count);
    session.seal(AAD_SECRET_FORMAT, &[uid.as_bytes(), &index, &count], plain)
}

fn open_format(
    session: &Session,
    uid: &SecretUid,
    index: usize,
    count: usize,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let [index, count] = position(index, count);
    session.open(AAD_SECRET_FORMAT, &[uid.as_bytes(), &index, &count], sealed)
}

fn seal_meta(session: &Session, uid: &SecretUid, meta: &MetaRef<'_>) -> Result<Vec<u8>> {
    let plain = encode(&[
        meta.name.as_bytes(),
        meta.note.as_bytes(),
        meta.kind.as_str().as_bytes(),
        &meta.size.to_le_bytes(),
        &meta.formats.to_le_bytes(),
    ]);
    session.seal(AAD_SECRET_META, &[uid.as_bytes()], &plain)
}

fn open_meta(session: &Session, uid: &SecretUid, sealed: &[u8]) -> Result<Meta> {
    let plain = session.open(AAD_SECRET_META, &[uid.as_bytes()], sealed)?;
    let mut reader = Reader::new(&plain);
    let mut name = Zeroizing::new(reader.take_str()?.to_owned());
    let mut note = Zeroizing::new(reader.take_str()?.to_owned());
    let kind = FormatKind::from_mime(reader.take_str()?);
    let size = reader.take_u64()?;
    let formats = reader.take_u64()?;
    reader.finish()?;
    Ok(Meta {
        name: mem::take(&mut *name),
        note: mem::take(&mut *note),
        kind,
        size,
        formats,
    })
}

fn load_meta(conn: &Connection, session: &Session, id: SecretId) -> Result<(SecretUid, Meta)> {
    let (uid, sealed): (Vec<u8>, Vec<u8>) = conn
        .prepare_cached("SELECT uid, meta FROM secrets WHERE id = ?1")?
        .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .ok_or(Error::SecretNotFound(id))?;
    let uid = SecretUid::from_slice(&uid)?;
    let meta = open_meta(session, &uid, &sealed)?;
    Ok((uid, meta))
}

fn checked_name(name: &str) -> Result<&str> {
    if name.trim().is_empty() {
        Err(Error::EmptyName)
    } else {
        Ok(name)
    }
}

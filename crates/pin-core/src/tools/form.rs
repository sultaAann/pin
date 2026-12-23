use std::fmt;

use serde_json::json;
use zeroize::Zeroizing;

use super::choice::{Choice, choices};
use super::cipher::{Call, Cipher};
use super::encoding::Encoding;
use super::hash::HashAlgorithm;
use super::{Tool, ToolError, ids, template};
use crate::random;
use crate::vault::SecretRef;

/// Room for a typed key, so growing the string leaves no copies of it behind.
const TEXT_CAPACITY: usize = 256;

choices! {
    /// An argument of a tool.
    pub enum Param {
        Namespace = "namespace", "Namespace";
        Data = "data", "Data";
        Algorithm = "algorithm", "Algorithm";
        Key = "key", "Key";
        KeyForm = "key_form", "Use Key";
        Cipher = "cipher", "Cipher";
        NonceAt = "nonce_at", "Nonce / IV";
        Nonce = "nonce", "Nonce Value";
        TagAt = "tag_at", "Auth Tag";
        Aad = "aad", "Additional Data";
        Output = "output", "Result As";
    }
}

choices! {
    /// How the key bytes become the cipher key.
    pub enum KeyForm {
        AsIs = "as-is", "As is";
        Sha256 = "sha256", "SHA-256 of it";
        Md5 = "md5", "MD5 of it";
    }
}

choices! {
    pub enum NonceAt {
        Start = "start", "Before the data";
        Separate = "separate", "Separate";
    }
}

choices! {
    pub enum TagAt {
        End = "end", "After the ciphertext";
        Start = "start", "Before the ciphertext";
    }
}

/// A value entered as text in some encoding, or taken from a secret.
#[derive(Clone, PartialEq, Eq)]
pub struct Bytes {
    pub text: Zeroizing<String>,
    pub encoding: Encoding,
    /// The secret `text` comes from. Only this reference is stored in a preset.
    pub secret: Option<SecretRef>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    Bytes(Bytes),
    /// Index into the parameter's choices.
    Choice(usize),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    pub param: Param,
    pub value: Value,
}

/// A placeholder of the data template and what it is filled with.
#[derive(Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: Zeroizing<String>,
}

/// One call: a tool and all its arguments.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolForm {
    tool: Tool,
    pub fields: Vec<Field>,
    pub variables: Vec<Variable>,
}

impl fmt::Debug for ToolForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolForm")
            .field("tool", &self.tool)
            .finish_non_exhaustive()
    }
}

impl Bytes {
    fn empty(encoding: Encoding) -> Self {
        Self {
            text: Zeroizing::new(String::with_capacity(TEXT_CAPACITY)),
            encoding,
            secret: None,
        }
    }

    /// Back to nothing entered, in the same encoding.
    pub fn clear(&mut self) {
        *self = Self::empty(self.encoding);
    }
}

impl Param {
    /// Whether the value is a key: shown masked, never stored, and offered from Secrets.
    pub const fn is_secret(self) -> bool {
        matches!(self, Self::Key)
    }

    pub const fn encodings(self, tool: Tool) -> &'static [Encoding] {
        use Encoding::{Base64, Base64Url, Hex, Percent, Template, Text, Uuid};
        match (self, tool) {
            (Self::Namespace, _) => &[Uuid],
            (Self::Data, Tool::Decrypt) => &[Base64, Base64Url, Hex],
            (Self::Data, _) => &[Text, Template, Hex, Base64, Base64Url, Percent, Uuid],
            (Self::Nonce, _) => &[Hex, Base64, Base64Url, Text],
            _ => &[Text, Hex, Base64, Base64Url],
        }
    }

    pub fn choices(self, tool: Tool) -> Vec<Choice> {
        match self {
            Self::Algorithm => HashAlgorithm::ALL.iter().map(|&c| c.into()).collect(),
            Self::KeyForm => KeyForm::ALL.iter().map(|&c| c.into()).collect(),
            Self::Cipher => Cipher::ALL.iter().map(|&c| c.into()).collect(),
            Self::NonceAt => NonceAt::ALL.iter().map(|&c| c.into()).collect(),
            Self::TagAt => TagAt::ALL.iter().map(|&c| c.into()).collect(),
            Self::Output => outputs(tool).iter().map(|&c| c.into()).collect(),
            _ => Vec::new(),
        }
    }

    fn is_choice(self) -> bool {
        !matches!(
            self,
            Self::Namespace | Self::Data | Self::Key | Self::Nonce | Self::Aad
        )
    }
}

const fn outputs(tool: Tool) -> &'static [Encoding] {
    use Encoding::{Base64, Base64Url, Hex, Percent, Text, Uuid};
    match tool {
        Tool::Decrypt => &[Text, Hex, Base64, Base64Url],
        Tool::Encrypt => &[Base64, Base64Url, Hex],
        Tool::Convert => &[Text, Hex, Base64, Base64Url, Percent, Uuid],
        _ => &[Hex, Base64, Base64Url],
    }
}

const fn params(tool: Tool) -> &'static [Param] {
    use Param::{
        Aad, Algorithm, Cipher, Data, Key, KeyForm, Namespace, Nonce, NonceAt, Output, TagAt,
    };
    match tool {
        Tool::UuidV5 | Tool::UuidV3 => &[Namespace, Data],
        Tool::UuidV4 | Tool::UuidV7 => &[],
        Tool::Hash => &[Data, Algorithm, Output],
        Tool::Hmac => &[Data, Key, Algorithm, Output],
        Tool::Decrypt | Tool::Encrypt => &[
            Data, Key, KeyForm, Cipher, NonceAt, Nonce, TagAt, Aad, Output,
        ],
        Tool::Convert => &[Data, Output],
    }
}

impl ToolForm {
    pub fn new(tool: Tool) -> Self {
        let fields = params(tool)
            .iter()
            .map(|&param| Field {
                param,
                value: if param.is_choice() {
                    Value::Choice(0)
                } else {
                    let first = param.encodings(tool).first();
                    Value::Bytes(Bytes::empty(first.copied().unwrap_or(Encoding::Text)))
                },
            })
            .collect();
        Self {
            tool,
            fields,
            variables: Vec::new(),
        }
    }

    pub const fn tool(&self) -> Tool {
        self.tool
    }

    /// Whether `param` matters with the other settings as they are.
    pub fn applies(&self, param: Param) -> bool {
        match param {
            Param::Nonce => self.nonce_at() == NonceAt::Separate,
            Param::TagAt | Param::Aad => self.cipher().authenticates(),
            _ => true,
        }
    }

    pub fn bytes(&self, param: Param) -> Option<&Bytes> {
        self.fields.iter().find_map(|field| match &field.value {
            Value::Bytes(bytes) if field.param == param => Some(bytes),
            _ => None,
        })
    }

    pub fn bytes_mut(&mut self, param: Param) -> Option<&mut Bytes> {
        self.fields
            .iter_mut()
            .find_map(|field| match &mut field.value {
                Value::Bytes(bytes) if field.param == param => Some(bytes),
                _ => None,
            })
    }

    /// How many bytes `param` stands for, once it is complete and valid.
    pub fn len_of(&self, param: Param) -> Option<usize> {
        self.decoded(param).ok().map(|bytes| bytes.len())
    }

    /// Keeps `variables` in step with the template; call after every edit of the data.
    pub fn sync_variables(&mut self) {
        let names: Vec<String> = match self.bytes(Param::Data) {
            Some(data) if data.encoding == Encoding::Template => template::names(&data.text)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        let mut old = std::mem::take(&mut self.variables);
        self.variables = names
            .into_iter()
            .map(|name| match old.iter().position(|v| v.name == name) {
                Some(at) => old.swap_remove(at),
                None => Variable {
                    name,
                    value: Zeroizing::new(String::new()),
                },
            })
            .collect();
    }

    pub fn run(&self) -> Result<Zeroizing<String>, ToolError> {
        let data = || self.decoded(Param::Data);
        let id = |id: uuid::Uuid| Zeroizing::new(id.to_string());
        match self.tool {
            Tool::UuidV5 => Ok(id(ids::v5(&self.decoded(Param::Namespace)?, &data()?))),
            Tool::UuidV3 => Ok(id(ids::v3(&self.decoded(Param::Namespace)?, &data()?))),
            Tool::UuidV4 => ids::v4().map(id),
            Tool::UuidV7 => ids::v7().map(id),
            Tool::Hash => self.output().encode(&self.algorithm().hash(&data()?)),
            Tool::Hmac => {
                let mac = self.algorithm().hmac(&self.decoded(Param::Key)?, &data()?);
                self.output().encode(&mac)
            }
            Tool::Encrypt => self.output().encode(&self.encrypt(&data()?)?),
            Tool::Decrypt => self.output().encode(&self.decrypt()?),
            Tool::Convert => self.output().encode(&data()?),
        }
    }

    fn encrypt(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, ToolError> {
        let cipher = self.cipher();
        let (key, aad) = (self.cipher_key()?, self.aad()?);
        let separate = self.nonce_at() == NonceAt::Separate;
        let nonce = if separate {
            self.decoded(Param::Nonce)?
        } else {
            let mut nonce = Zeroizing::new(vec![0; cipher.nonce_len()]);
            random::fill(&mut nonce).map_err(|_| ToolError::Random)?;
            nonce
        };
        let sealed = Call {
            cipher,
            key: &key,
            nonce: &nonce,
            aad: &aad,
            tag_first: self.tag_at() == TagAt::Start,
        }
        .seal(data)?;
        if separate {
            return Ok(sealed);
        }
        Ok(Zeroizing::new([nonce.as_slice(), &sealed].concat()))
    }

    pub(super) fn decrypt(&self) -> Result<Zeroizing<Vec<u8>>, ToolError> {
        let cipher = self.cipher();
        let (data, key, aad) = (self.decoded(Param::Data)?, self.cipher_key()?, self.aad()?);
        // Checked first so a wrong key is reported as such even when the data is short.
        if !cipher.takes_key(key.len()) {
            return Err(ToolError::KeyLength {
                cipher,
                got: key.len(),
            });
        }
        let separate;
        let (nonce, body) = if self.nonce_at() == NonceAt::Separate {
            separate = self.decoded(Param::Nonce)?;
            (separate.as_slice(), data.as_slice())
        } else {
            data.split_at_checked(cipher.nonce_len())
                .ok_or(ToolError::TooShort)?
        };
        Call {
            cipher,
            key: &key,
            nonce,
            aad: &aad,
            tag_first: self.tag_at() == TagAt::Start,
        }
        .open(body)
    }

    fn cipher_key(&self) -> Result<Zeroizing<Vec<u8>>, ToolError> {
        let key = self.decoded(Param::Key)?;
        Ok(match KeyForm::ALL.get(self.choice(Param::KeyForm)) {
            Some(KeyForm::Sha256) => Zeroizing::new(HashAlgorithm::Sha256.hash(&key)),
            Some(KeyForm::Md5) => Zeroizing::new(HashAlgorithm::Md5.hash(&key)),
            _ => key,
        })
    }

    fn aad(&self) -> Result<Zeroizing<Vec<u8>>, ToolError> {
        if self.applies(Param::Aad) {
            self.decoded(Param::Aad)
        } else {
            Ok(Zeroizing::default())
        }
    }

    /// The bytes `param` stands for. Empty data and additional data are values of their own; an
    /// empty key, namespace, nonce or ciphertext is one not entered yet.
    fn decoded(&self, param: Param) -> Result<Zeroizing<Vec<u8>>, ToolError> {
        let missing = |name: &str| ToolError::Missing(name.to_owned());
        let field = self.bytes(param).ok_or_else(|| missing(param.label()))?;
        let optional = match param {
            Param::Data => self.tool != Tool::Decrypt,
            Param::Aad => true,
            _ => false,
        };
        if field.text.is_empty() && !optional {
            return Err(missing(param.label()));
        }
        if field.text.is_empty() {
            return Ok(Zeroizing::default());
        }
        if param == Param::Namespace
            && let Some(namespace) = ids::named_namespace(&field.text)
        {
            return Ok(Zeroizing::new(namespace.to_vec()));
        }
        if field.encoding == Encoding::Template {
            let text = template::fill(&field.text, |name| {
                self.variables
                    .iter()
                    .find(|v| v.name == name && !v.value.is_empty())
                    .map(|v| v.value.as_str())
                    .ok_or_else(|| missing(name))
            })?;
            return Ok(Zeroizing::new(text.as_bytes().to_vec()));
        }
        field
            .encoding
            .decode(&field.text)
            .ok_or(ToolError::Encoding {
                field: param.label(),
                encoding: field.encoding.label(),
            })
    }

    fn choice(&self, param: Param) -> usize {
        self.fields
            .iter()
            .find_map(|field| match field.value {
                Value::Choice(index) if field.param == param => Some(index),
                _ => None,
            })
            .unwrap_or(0)
    }

    pub(super) fn set_choice(&mut self, param: Param, id: &str) {
        let index = param.choices(self.tool).iter().position(|c| c.id == id);
        if let Some(index) = index
            && let Some(field) = self.fields.iter_mut().find(|f| f.param == param)
        {
            field.value = Value::Choice(index);
        }
    }

    /// The settings as JSON for a preset. A typed key and data that is no template belong to one
    /// call and are left out; a key from Secrets is kept as a reference.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let fields = self.fields.iter().map(|field| {
            let value = match &field.value {
                Value::Choice(index) => {
                    let choices = field.param.choices(self.tool);
                    json!(choices.get(*index).map(|choice| choice.id))
                }
                Value::Bytes(bytes) => {
                    let keep = match field.param {
                        Param::Data => bytes.encoding == Encoding::Template,
                        // Encrypting two messages with one key and nonce breaks most ciphers.
                        Param::Nonce => self.tool != Tool::Encrypt,
                        param => !param.is_secret(),
                    };
                    json!({
                        "encoding": bytes.encoding.id(),
                        "text": if keep { bytes.text.as_str() } else { "" },
                        "secret": bytes.secret.as_ref().map(|secret| hex::encode(&secret.0)),
                    })
                }
            };
            (field.param.id().to_owned(), value)
        });
        serde_json::Value::Object(fields.collect())
    }

    /// A form from `to_json`. Settings this version doesn't know keep their defaults.
    pub(crate) fn from_json(tool: Tool, stored: &serde_json::Value) -> Self {
        let mut form = Self::new(tool);
        for field in &mut form.fields {
            let stored = &stored[field.param.id()];
            match &mut field.value {
                Value::Choice(index) => {
                    let choices = field.param.choices(tool);
                    let known = choices.iter().position(|c| Some(c.id) == stored.as_str());
                    *index = known.unwrap_or(0);
                }
                Value::Bytes(bytes) => {
                    let encodings = field.param.encodings(tool).iter();
                    if let Some(encoding) = encodings
                        .copied()
                        .find(|e| Some(e.id()) == stored["encoding"].as_str())
                    {
                        bytes.encoding = encoding;
                    }
                    if let Some(text) = stored["text"].as_str() {
                        bytes.text.push_str(text);
                    }
                    bytes.secret = stored["secret"]
                        .as_str()
                        .and_then(|uid| hex::decode(uid).ok())
                        .map(SecretRef);
                }
            }
        }
        form.sync_variables();
        form
    }

    fn algorithm(&self) -> HashAlgorithm {
        let index = self.choice(Param::Algorithm);
        HashAlgorithm::ALL
            .get(index)
            .copied()
            .unwrap_or(HashAlgorithm::Sha256)
    }

    pub(super) fn cipher(&self) -> Cipher {
        let index = self.choice(Param::Cipher);
        Cipher::ALL.get(index).copied().unwrap_or(Cipher::AesGcm)
    }

    fn nonce_at(&self) -> NonceAt {
        let index = self.choice(Param::NonceAt);
        NonceAt::ALL.get(index).copied().unwrap_or(NonceAt::Start)
    }

    fn tag_at(&self) -> TagAt {
        let index = self.choice(Param::TagAt);
        TagAt::ALL.get(index).copied().unwrap_or(TagAt::End)
    }

    fn output(&self) -> Encoding {
        outputs(self.tool)
            .get(self.choice(Param::Output))
            .copied()
            .unwrap_or(Encoding::Text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(tool: Tool, values: &[(Param, Encoding, &str)], choices: &[(Param, &str)]) -> ToolForm {
        let mut form = ToolForm::new(tool);
        for (param, encoding, text) in values {
            let bytes = form.bytes_mut(*param).unwrap();
            bytes.encoding = *encoding;
            bytes.text = Zeroizing::new((*text).to_owned());
        }
        for (param, id) in choices {
            assert!(param.choices(tool).iter().any(|c| c.id == *id), "{id}");
            form.set_choice(*param, id);
        }
        form.sync_variables();
        form
    }

    fn run(form: &ToolForm) -> String {
        form.run().unwrap().to_string()
    }

    #[test]
    fn name_based_uuids_match_the_rfc() {
        for (tool, expected) in [
            (Tool::UuidV5, "2ed6657d-e927-568b-95e1-2665a8aea6a2"),
            (Tool::UuidV3, "5df41881-3aed-3515-88a7-2f4a814cf09e"),
        ] {
            for namespace in ["dns", "6ba7b810-9dad-11d1-80b4-00c04fd430c8"] {
                let form = form(
                    tool,
                    &[
                        (Param::Namespace, Encoding::Uuid, namespace),
                        (Param::Data, Encoding::Text, "www.example.com"),
                    ],
                    &[],
                );
                assert_eq!(run(&form), expected);
            }
        }
    }

    #[test]
    fn a_uuid_as_text_and_as_bytes_differ() {
        let id = "6ba7b810-9dad-11d1-80b4-00c04fd430c8";
        let of = |encoding| {
            run(&form(
                Tool::UuidV5,
                &[
                    (Param::Namespace, Encoding::Uuid, id),
                    (Param::Data, encoding, id),
                ],
                &[],
            ))
        };
        assert_ne!(of(Encoding::Text), of(Encoding::Uuid));
    }

    #[test]
    fn a_template_gives_the_same_as_the_finished_text() {
        let of = |encoding, data| {
            form(
                Tool::UuidV5,
                &[
                    (Param::Namespace, Encoding::Uuid, "url"),
                    (Param::Data, encoding, data),
                ],
                &[],
            )
        };
        let mut template = of(Encoding::Template, "{user}:{order}");
        assert_eq!(template.run(), Err(ToolError::Missing("user".into())));
        template.variables[0].value = Zeroizing::new("7".into());
        template.variables[1].value = Zeroizing::new("{user}".into());
        assert_eq!(run(&template), run(&of(Encoding::Text, "7:{user}")));
        template.bytes_mut(Param::Data).unwrap().text = Zeroizing::new("{order}".into());
        template.sync_variables();
        assert_eq!(template.variables.len(), 1);
        assert_eq!(*template.variables[0].value, "{user}");
    }

    #[test]
    fn random_uuids_have_their_version() {
        for (tool, version) in [(Tool::UuidV4, 4), (Tool::UuidV7, 7)] {
            let id = uuid::Uuid::parse_str(&run(&ToolForm::new(tool))).unwrap();
            assert_eq!(id.get_version_num(), version);
        }
    }

    #[test]
    fn hashes_match_known_values() {
        for (algorithm, expected) in [
            ("md5", "900150983cd24fb0d6963f7d28e17f72"),
            ("sha1", "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                "sha256",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
        ] {
            let form = form(
                Tool::Hash,
                &[(Param::Data, Encoding::Text, "abc")],
                &[(Param::Algorithm, algorithm)],
            );
            assert_eq!(run(&form), expected);
        }
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        let form = form(
            Tool::Hmac,
            &[
                (Param::Key, Encoding::Text, "Jefe"),
                (Param::Data, Encoding::Text, "what do ya want for nothing?"),
            ],
            &[],
        );
        assert_eq!(
            run(&form),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    // NIST SP 800-38A F.2.5, F.5.5 (first block) and the GCM specification's test case 4.
    #[test]
    fn ciphers_match_known_values() {
        let key = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
        let block = "6bc1bee22e409f96e93d7e117393172a";
        let encrypt = |values: &[(Param, Encoding, &str)], cipher| {
            let choices = [
                (Param::Cipher, cipher),
                (Param::NonceAt, "separate"),
                (Param::Output, "hex"),
            ];
            run(&form(Tool::Encrypt, values, &choices))
        };
        let of = |cipher, nonce| {
            encrypt(
                &[
                    (Param::Key, Encoding::Hex, key),
                    (Param::Data, Encoding::Hex, block),
                    (Param::Nonce, Encoding::Hex, nonce),
                ],
                cipher,
            )
        };
        assert!(
            of("aes-cbc", "000102030405060708090a0b0c0d0e0f")
                .starts_with("f58c4c04d6e5f1ba779eabfb5f7bfbd6")
        );
        assert_eq!(
            of("aes-ctr", "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"),
            "601ec313775789a5b7a7f504bbf3d228"
        );
        let gcm = encrypt(
            &[
                (
                    Param::Key,
                    Encoding::Hex,
                    "feffe9928665731c6d6a8f9467308308",
                ),
                (
                    Param::Data,
                    Encoding::Hex,
                    "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72\
                     1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
                ),
                (Param::Nonce, Encoding::Hex, "cafebabefacedbaddecaf888"),
                (
                    Param::Aad,
                    Encoding::Hex,
                    "feedfacedeadbeeffeedfacedeadbeefabaddad2",
                ),
            ],
            "aes-gcm",
        );
        assert_eq!(
            gcm,
            "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e\
             21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091\
             5bc94fbc3221a5db94fae95ae7121a47"
        );
    }

    #[test]
    fn every_setting_decrypts_what_it_encrypted() {
        for cipher in Cipher::ALL {
            for tag in TagAt::ALL {
                for nonce_at in NonceAt::ALL {
                    let choices = [
                        (Param::Cipher, cipher.id()),
                        (Param::TagAt, tag.id()),
                        (Param::NonceAt, nonce_at.id()),
                        (Param::KeyForm, "sha256"),
                    ];
                    let nonce = "ab".repeat(cipher.nonce_len());
                    let fill = |tool, data: &str| {
                        let encoding = Param::Data.encodings(tool)[0];
                        form(
                            tool,
                            &[
                                (Param::Data, encoding, data),
                                (Param::Key, Encoding::Text, "passphrase"),
                                (Param::Nonce, Encoding::Hex, &nonce),
                                (Param::Aad, Encoding::Text, "context"),
                            ],
                            &choices,
                        )
                    };
                    let sealed = run(&fill(Tool::Encrypt, "hello"));
                    let mut open = fill(Tool::Decrypt, &sealed);
                    assert_eq!(run(&open), "hello", "{cipher:?} {tag:?} {nonce_at:?}");
                    open.bytes_mut(Param::Key).unwrap().text.push('x');
                    assert_ne!(
                        open.run().ok().as_deref().map(String::as_str),
                        Some("hello")
                    );
                }
            }
        }
    }

    #[test]
    fn wrong_input_is_explained_without_quoting_it() {
        let of = |data, key| {
            form(
                Tool::Decrypt,
                &[
                    (Param::Data, Encoding::Base64, data),
                    (Param::Key, Encoding::Text, key),
                ],
                &[],
            )
            .run()
            .unwrap_err()
        };
        assert!(of("", "k").is_missing());
        assert!(of("aGk=", "").is_missing());
        assert_eq!(of("aGk=", "0123456789abcdef"), ToolError::TooShort);
        assert_eq!(
            of("aGk=", "short").to_string(),
            "AES-GCM needs a key of 16, 24 or 32 bytes, this one has 5"
        );
        assert_eq!(of("?!", "k").to_string(), "Data is not valid Base64");
    }

    #[test]
    fn debug_output_never_contains_values() {
        let form = form(Tool::Hmac, &[(Param::Key, Encoding::Text, "hunter2")], &[]);
        assert!(!format!("{form:?}").contains("hunter2"));
    }
}

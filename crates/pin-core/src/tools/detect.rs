use super::Tool;
use super::cipher::Cipher;
use super::encoding::Encoding;
use super::form::{KeyForm, NonceAt, Param, TagAt, ToolForm};

/// Shorter results of an unauthenticated cipher could be readable by chance.
const MIN_PLAUSIBLE: usize = 8;

/// Settings that decrypt the data.
pub struct Detected {
    pub form: ToolForm,
    /// The cipher authenticates, so they are right. Otherwise the result only reads as text: with a
    /// nonce that is sent separately but not entered, its start would be missing.
    pub certain: bool,
}

impl ToolForm {
    /// Tries the usual ways to write and lay out keys and ciphertexts, for when it is not known how
    /// the data was encrypted. The values themselves stay as entered.
    pub fn detect(&self) -> Option<Detected> {
        if self.tool() != Tool::Decrypt {
            return None;
        }
        // An authenticated cipher proves the settings right, so those go before a guess by
        // whether the result reads as text.
        let (sure, guess): (Vec<Cipher>, Vec<Cipher>) =
            Cipher::ALL.iter().partition(|c| c.authenticates());
        let readings = self.readings();
        [(sure, true), (guess, false)]
            .into_iter()
            .find_map(|(ciphers, certain)| {
                let form = self.search(&readings, &ciphers)?;
                Some(Detected { form, certain })
            })
    }

    /// This form with every different reading of the data, key and nonce that is valid.
    fn readings(&self) -> Vec<Self> {
        let mut forms = vec![self.clone()];
        for param in [Param::Data, Param::Key, Param::Nonce] {
            if param == Param::Nonce && !self.has_nonce() {
                continue;
            }
            let Some(text) = self.bytes(param).map(|bytes| &bytes.text) else {
                continue;
            };
            let mut readings = Vec::new();
            for &encoding in param.encodings(Tool::Decrypt) {
                if let Some(bytes) = encoding.decode(text)
                    && !readings.iter().any(|(_, known)| *known == bytes)
                {
                    readings.push((encoding, bytes));
                }
            }
            forms = forms
                .iter()
                .flat_map(|form| {
                    readings.iter().map(|&(encoding, _)| {
                        let mut form = form.clone();
                        if let Some(field) = form.bytes_mut(param) {
                            field.encoding = encoding;
                        }
                        form
                    })
                })
                .collect();
        }
        forms
    }

    fn has_nonce(&self) -> bool {
        self.bytes(Param::Nonce)
            .is_some_and(|nonce| !nonce.text.is_empty())
    }

    fn search(&self, readings: &[Self], ciphers: &[Cipher]) -> Option<Self> {
        // With the first block taken for the nonce, AES-CBC still decrypts all the rest into
        // readable text, so an entered nonce is tried in every reading first.
        let nonces: &[NonceAt] = if self.has_nonce() {
            &[NonceAt::Separate, NonceAt::Start]
        } else {
            &[NonceAt::Start]
        };
        for nonce_at in nonces {
            for form in readings {
                for key_form in KeyForm::ALL {
                    for cipher in ciphers {
                        for tag_at in TagAt::ALL {
                            if *tag_at == TagAt::Start && !cipher.authenticates() {
                                continue;
                            }
                            let mut form = form.clone();
                            form.set_choice(Param::KeyForm, key_form.id());
                            form.set_choice(Param::Cipher, cipher.id());
                            form.set_choice(Param::NonceAt, nonce_at.id());
                            form.set_choice(Param::TagAt, tag_at.id());
                            if form.works(*cipher) {
                                return Some(form);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn works(&mut self, cipher: Cipher) -> bool {
        let Ok(plain) = self.decrypt() else {
            return false;
        };
        let text = std::str::from_utf8(&plain).ok();
        let output = if text.is_some() {
            Encoding::Text
        } else {
            Encoding::Hex
        };
        self.set_choice(Param::Output, output.id());
        cipher.authenticates()
            || text.is_some_and(|text| {
                text.len() >= MIN_PLAUSIBLE
                    && !text.contains(|c: char| c.is_control() && !c.is_whitespace())
            })
    }
}

#[cfg(test)]
mod tests {
    use zeroize::Zeroizing;

    use super::*;

    fn sealed(cipher: &str, key: (&str, Encoding), key_form: &str, tag: &str, out: &str) -> String {
        let mut form = ToolForm::new(Tool::Encrypt);
        form.bytes_mut(Param::Data).unwrap().text =
            Zeroizing::new("{\"id\": 42, \"ok\": 1}".into());
        let field = form.bytes_mut(Param::Key).unwrap();
        field.text = Zeroizing::new(key.0.into());
        field.encoding = key.1;
        form.set_choice(Param::Cipher, cipher);
        form.set_choice(Param::KeyForm, key_form);
        form.set_choice(Param::TagAt, tag);
        form.set_choice(Param::Output, out);
        form.run().unwrap().to_string()
    }

    fn detected(data: &str, key: &str) -> Option<String> {
        let mut form = ToolForm::new(Tool::Decrypt);
        form.bytes_mut(Param::Data).unwrap().text = Zeroizing::new(data.into());
        form.bytes_mut(Param::Key).unwrap().text = Zeroizing::new(key.into());
        let found = form.detect()?;
        assert_eq!(found.certain, found.form.cipher().authenticates());
        Some(found.form.run().unwrap().to_string())
    }

    #[test]
    fn finds_common_settings() {
        let hex = "00112233445566778899aabbccddeeff";
        for (cipher, key, key_form, tag, out) in [
            ("aes-gcm", (hex, Encoding::Hex), "as-is", "end", "hex"),
            ("aes-gcm", (hex, Encoding::Text), "as-is", "start", "base64"),
            (
                "aes-gcm-16",
                (hex, Encoding::Hex),
                "as-is",
                "end",
                "base64url",
            ),
            (
                "xchacha20-poly1305",
                ("pass", Encoding::Text),
                "sha256",
                "end",
                "base64",
            ),
            ("aes-cbc", ("pass", Encoding::Text), "md5", "end", "base64"),
            ("aes-ctr", (hex, Encoding::Hex), "as-is", "end", "hex"),
        ] {
            let data = sealed(cipher, key, key_form, tag, out);
            assert_eq!(
                detected(&data, key.0).as_deref(),
                Some("{\"id\": 42, \"ok\": 1}"),
                "{cipher}"
            );
        }
    }

    #[test]
    fn a_wrong_key_finds_nothing() {
        let data = sealed(
            "aes-gcm",
            ("pass", Encoding::Text),
            "sha256",
            "end",
            "base64",
        );
        assert_eq!(detected(&data, "other"), None);
        assert_eq!(detected("", "pass"), None);
        assert_eq!(detected(&data, ""), None);
    }

    #[test]
    fn a_separate_iv_does_not_cost_the_first_block() {
        let text = r#"{"user":"alice","role":"admin","n":1}"#;
        let key = "00112233445566778899aabbccddeeff";
        // Not valid as hex, the first encoding a nonce is read in.
        let iv = "AAECAwQFBgcICQoLDA0ODw==";
        let mut form = ToolForm::new(Tool::Encrypt);
        for (param, encoding, value) in [
            (Param::Data, Encoding::Text, text),
            (Param::Key, Encoding::Hex, key),
            (Param::Nonce, Encoding::Base64, iv),
        ] {
            let field = form.bytes_mut(param).unwrap();
            field.encoding = encoding;
            field.text = Zeroizing::new(value.into());
        }
        form.set_choice(Param::Cipher, "aes-cbc");
        form.set_choice(Param::NonceAt, "separate");
        let sealed = form.run().unwrap();

        let mut open = ToolForm::new(Tool::Decrypt);
        open.bytes_mut(Param::Data).unwrap().text = sealed;
        open.bytes_mut(Param::Key).unwrap().text = Zeroizing::new(key.into());
        assert!(!open.detect().unwrap().certain);
        open.bytes_mut(Param::Nonce).unwrap().text = Zeroizing::new(iv.into());
        assert_eq!(*open.detect().unwrap().form.run().unwrap(), text);
    }
}

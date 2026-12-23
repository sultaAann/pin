use aes::{Aes128, Aes192, Aes256};
use aes_gcm::AesGcm;
use aes_gcm::aead::consts::{U12, U16};
use aes_gcm::aead::{Aead, KeyInit, Nonce, Payload};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, StreamCipher};
use chacha20poly1305::{ChaCha20Poly1305, XChaCha20Poly1305};
use ctr::Ctr128BE;
use zeroize::Zeroizing;

use super::ToolError;
use super::choice::choices;

const TAG_LEN: usize = 16;

choices! {
    pub enum Cipher {
        AesGcm = "aes-gcm", "AES-GCM";
        AesGcm16 = "aes-gcm-16", "AES-GCM, 16-byte nonce";
        AesCbc = "aes-cbc", "AES-CBC";
        AesCtr = "aes-ctr", "AES-CTR";
        ChaCha20 = "chacha20-poly1305", "ChaCha20-Poly1305";
        XChaCha20 = "xchacha20-poly1305", "XChaCha20-Poly1305";
    }
}

type Bytes = Zeroizing<Vec<u8>>;

#[derive(Clone, Copy)]
enum Way {
    Seal,
    Open,
}

/// One cipher call. The nonce is passed apart and is never part of the data here.
pub(super) struct Call<'a> {
    pub cipher: Cipher,
    pub key: &'a [u8],
    pub nonce: &'a [u8],
    pub aad: &'a [u8],
    /// The authentication tag comes before the ciphertext instead of after it.
    pub tag_first: bool,
}

impl Cipher {
    pub(super) const fn nonce_len(self) -> usize {
        match self {
            Self::AesGcm | Self::ChaCha20 => 12,
            Self::AesGcm16 | Self::AesCbc | Self::AesCtr => 16,
            Self::XChaCha20 => 24,
        }
    }

    /// Whether decrypting proves the key and settings right.
    pub(super) const fn authenticates(self) -> bool {
        !matches!(self, Self::AesCbc | Self::AesCtr)
    }

    pub(super) const fn key_sizes(self) -> &'static str {
        match self {
            Self::ChaCha20 | Self::XChaCha20 => "32",
            _ => "16, 24 or 32",
        }
    }

    pub(super) const fn takes_key(self, len: usize) -> bool {
        match self {
            Self::ChaCha20 | Self::XChaCha20 => len == 32,
            _ => matches!(len, 16 | 24 | 32),
        }
    }
}

impl Call<'_> {
    pub(super) fn seal(&self, data: &[u8]) -> Result<Bytes, ToolError> {
        let mut sealed = self.run(Way::Seal, data)?;
        if self.tag_first && self.cipher.authenticates() {
            sealed.rotate_right(TAG_LEN);
        }
        Ok(sealed)
    }

    pub(super) fn open(&self, data: &[u8]) -> Result<Bytes, ToolError> {
        if !self.cipher.authenticates() {
            return self.run(Way::Open, data);
        }
        if data.len() < TAG_LEN {
            return Err(ToolError::TooShort);
        }
        if !self.tag_first {
            return self.run(Way::Open, data);
        }
        let mut data = data.to_vec();
        data.rotate_left(TAG_LEN);
        self.run(Way::Open, &data)
    }

    fn run(&self, way: Way, data: &[u8]) -> Result<Bytes, ToolError> {
        let cipher = self.cipher;
        let wrong_key = ToolError::KeyLength {
            cipher,
            got: self.key.len(),
        };
        if !cipher.takes_key(self.key.len()) {
            return Err(wrong_key);
        }
        if self.nonce.len() != cipher.nonce_len() {
            return Err(ToolError::NonceLength {
                cipher,
                got: self.nonce.len(),
            });
        }
        match (cipher, self.key.len()) {
            (Cipher::AesGcm, 16) => self.aead::<AesGcm<Aes128, U12>>(way, data),
            (Cipher::AesGcm, 24) => self.aead::<AesGcm<Aes192, U12>>(way, data),
            (Cipher::AesGcm, 32) => self.aead::<AesGcm<Aes256, U12>>(way, data),
            (Cipher::AesGcm16, 16) => self.aead::<AesGcm<Aes128, U16>>(way, data),
            (Cipher::AesGcm16, 24) => self.aead::<AesGcm<Aes192, U16>>(way, data),
            (Cipher::AesGcm16, 32) => self.aead::<AesGcm<Aes256, U16>>(way, data),
            (Cipher::ChaCha20, 32) => self.aead::<ChaCha20Poly1305>(way, data),
            (Cipher::XChaCha20, 32) => self.aead::<XChaCha20Poly1305>(way, data),
            (Cipher::AesCbc, 16) => {
                self.cbc::<cbc::Encryptor<Aes128>, cbc::Decryptor<Aes128>>(way, data)
            }
            (Cipher::AesCbc, 24) => {
                self.cbc::<cbc::Encryptor<Aes192>, cbc::Decryptor<Aes192>>(way, data)
            }
            (Cipher::AesCbc, 32) => {
                self.cbc::<cbc::Encryptor<Aes256>, cbc::Decryptor<Aes256>>(way, data)
            }
            (Cipher::AesCtr, 16) => self.stream::<Ctr128BE<Aes128>>(data),
            (Cipher::AesCtr, 24) => self.stream::<Ctr128BE<Aes192>>(data),
            (Cipher::AesCtr, 32) => self.stream::<Ctr128BE<Aes256>>(data),
            _ => Err(wrong_key),
        }
    }

    fn aead<C: Aead + KeyInit>(&self, way: Way, msg: &[u8]) -> Result<Bytes, ToolError> {
        let cipher = C::new_from_slice(self.key).map_err(|_| ToolError::Rejected)?;
        let nonce = Nonce::<C>::try_from(self.nonce).map_err(|_| ToolError::Rejected)?;
        let payload = Payload { msg, aad: self.aad };
        match way {
            Way::Seal => cipher
                .encrypt(&nonce, payload)
                .map_err(|_| ToolError::TooLarge),
            Way::Open => cipher
                .decrypt(&nonce, payload)
                .map_err(|_| ToolError::Rejected),
        }
        .map(Zeroizing::new)
    }

    fn cbc<E, D>(&self, way: Way, data: &[u8]) -> Result<Bytes, ToolError>
    where
        E: BlockModeEncrypt + KeyIvInit,
        D: BlockModeDecrypt + KeyIvInit,
    {
        match way {
            Way::Seal => E::new_from_slices(self.key, self.nonce)
                .map(|cipher| cipher.encrypt_padded_vec::<Pkcs7>(data))
                .map_err(|_| ToolError::Rejected),
            Way::Open => D::new_from_slices(self.key, self.nonce)
                .map_err(|_| ToolError::Rejected)?
                .decrypt_padded_vec::<Pkcs7>(data)
                .map_err(|_| ToolError::Rejected),
        }
        .map(Zeroizing::new)
    }

    fn stream<C: StreamCipher + KeyIvInit>(&self, data: &[u8]) -> Result<Bytes, ToolError> {
        let mut cipher =
            C::new_from_slices(self.key, self.nonce).map_err(|_| ToolError::Rejected)?;
        let mut data = Zeroizing::new(data.to_vec());
        cipher
            .try_apply_keystream(&mut data)
            .map_err(|_| ToolError::TooLarge)?;
        Ok(data)
    }
}

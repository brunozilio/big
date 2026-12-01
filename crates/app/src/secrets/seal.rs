use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

use super::Secrets;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Sealed {
    pub nonce: String,
    pub sealed: String,
}

pub(super) struct Seal {
    cipher: XChaCha20Poly1305,
    named: String,
}

impl Seal {
    pub(super) fn new(key: [u8; 32]) -> Self {
        let digest = agent_engine::checkpoints::digest_of(&[b"secrets key ".as_slice(), key.as_slice()].concat());
        let named = digest.chars().take(16).collect();
        Self { cipher: XChaCha20Poly1305::new(&key.into()), named }
    }

    pub(super) fn named(&self) -> &str {
        &self.named
    }

    pub(super) fn sealed(&self, name: &str, secrets: &Secrets) -> Result<Sealed, String> {
        let json = serde_json::to_vec(secrets).map_err(|error| error.to_string())?;
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(|error| error.to_string())?;
        let sealed = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &json, aad: name.as_bytes() })
            .map_err(|_| "could not seal the secrets".to_owned())?;
        Ok(Sealed { nonce: hex(&nonce), sealed: hex(&sealed) })
    }

    pub(super) fn opened(&self, name: &str, entry: &Sealed) -> Option<Secrets> {
        let nonce: [u8; 24] = unhex(&entry.nonce)?.try_into().ok()?;
        let opened = self
            .cipher
            .decrypt(XNonce::from_slice(&nonce), Payload { msg: &unhex(&entry.sealed)?, aad: name.as_bytes() })
            .ok()?;
        serde_json::from_slice(&opened).ok()
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| text.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
        .collect()
}

//! Meshtastic channel encryption: AES-CTR with a pre-shared channel key.

use aes::cipher::{KeyIvInit, StreamCipher};
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};

/// The publicly known key behind the default "AQ==" channel setting.
const DEFAULT_KEY: [u8; 16] = [
    0xd4, 0xf1, 0xbb, 0x3a, 0x20, 0x29, 0x07, 0x59, 0xf0, 0xbc, 0xff, 0xab, 0xcf, 0x4e, 0x69, 0x01,
];

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelKey {
    /// Only use the key for this channel; `None` tries it on every channel.
    channel: Option<String>,
    key: Vec<u8>,
}

impl ChannelKey {
    pub fn default_key() -> Self {
        Self { channel: None, key: DEFAULT_KEY.to_vec() }
    }

    /// Parses `BASE64` or `CHANNEL:BASE64`.
    pub fn parse(spec: &str) -> Result<Self> {
        let (channel, b64) = match spec.rsplit_once(':') {
            Some((name, b64)) => (Some(name.to_owned()), b64),
            None => (None, spec),
        };
        let raw = STANDARD.decode(b64).context("key is not valid base64")?;
        Ok(Self { channel, key: expand(&raw)? })
    }

    /// Decrypts if this key fits the channel, judged by the one-byte channel
    /// hash that the sender puts in the packet.
    pub fn decrypt(&self, channel: &str, hash: u32, from: u32, id: u32, data: &[u8]) -> Option<Vec<u8>> {
        if self.channel.as_deref().is_some_and(|c| c != channel)
            || u32::from(channel_hash(channel, &self.key)) != hash
        {
            return None;
        }
        Some(apply(&self.key, from, id, data))
    }
}

/// Expands a configured PSK the way the firmware does.
fn expand(raw: &[u8]) -> Result<Vec<u8>> {
    Ok(match raw.len() {
        0 => Vec::new(),
        // One byte selects a variant of the default key; 0 means no encryption.
        1 if raw[0] == 0 => Vec::new(),
        1 => {
            let mut key = DEFAULT_KEY.to_vec();
            key[15] = key[15].wrapping_add(raw[0] - 1);
            key
        }
        n @ 2..=32 => {
            let mut key = raw.to_vec();
            key.resize(if n <= 16 { 16 } else { 32 }, 0);
            key
        }
        n => bail!("key is {n} bytes; the maximum is 32"),
    })
}

pub fn channel_hash(name: &str, key: &[u8]) -> u8 {
    name.bytes().chain(key.iter().copied()).fold(0, |h, b| h ^ b)
}

/// CTR mode is symmetric, so this both encrypts and decrypts.
fn apply(key: &[u8], from: u32, id: u32, data: &[u8]) -> Vec<u8> {
    let mut nonce = [0u8; 16];
    nonce[..8].copy_from_slice(&u64::from(id).to_le_bytes());
    nonce[8..12].copy_from_slice(&from.to_le_bytes());

    let mut out = data.to_vec();
    match key.len() {
        0 => {}
        16 => ctr::Ctr128BE::<aes::Aes128>::new_from_slices(key, &nonce)
            .expect("key and nonce sizes are fixed")
            .apply_keystream(&mut out),
        32 => ctr::Ctr128BE::<aes::Aes256>::new_from_slices(key, &nonce)
            .expect("key and nonce sizes are fixed")
            .apply_keystream(&mut out),
        n => unreachable!("expand() never yields a {n}-byte key"),
    }
    out
}

#[cfg(test)]
pub fn encrypt_default(from: u32, id: u32, data: &[u8]) -> Vec<u8> {
    apply(&DEFAULT_KEY, from, id, data)
}

#[cfg(test)]
pub fn default_hash(channel: &str) -> u32 {
    channel_hash(channel, &DEFAULT_KEY).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_key_expands_to_default() {
        assert_eq!(ChannelKey::parse("AQ==").unwrap(), ChannelKey::default_key());
        assert_eq!(ChannelKey::parse("Ag==").unwrap().key[15], 0x02);
    }

    #[test]
    fn longfast_hash_is_8() {
        // Well-known value: LongFast with the default key.
        assert_eq!(default_hash("LongFast"), 8);
    }

    #[test]
    fn key_specs() {
        assert_eq!(ChannelKey::parse("Home:AQ==").unwrap().channel.as_deref(), Some("Home"));
        assert!(ChannelKey::parse("not base64!").is_err());
        assert!(ChannelKey::parse(&STANDARD.encode([0; 33])).is_err());
        assert_eq!(expand(&[7; 20]).unwrap().len(), 32);
    }

    #[test]
    fn named_key_only_fits_its_channel() {
        let k = ChannelKey::parse("Home:AQ==").unwrap();
        assert!(k.decrypt("Home", default_hash("Home"), 1, 2, b"x").is_some());
        assert!(k.decrypt("LongFast", 8, 1, 2, b"x").is_none());
        assert!(k.decrypt("Home", default_hash("Home") ^ 1, 1, 2, b"x").is_none());
    }
}

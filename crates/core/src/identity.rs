//! Long-lived device identity.
//!
//! Each installation owns one X25519 static key pair. The private key never
//! leaves the machine; the public key authenticates every Noise handshake and
//! its BLAKE3 fingerprint is the human-visible device id.

use crate::protocol::DeviceId;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use snow::Builder;

pub const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";

pub fn noise_params() -> snow::params::NoiseParams {
    NOISE_PARAMS
        .parse()
        .expect("static Noise pattern string is valid")
}

/// Serialized as the contents of `identity.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity {
    /// 32-byte X25519 private key, lowercase hex.
    pub private_key: String,
    /// 32-byte X25519 public key, lowercase hex.
    pub public_key: String,
}

impl Identity {
    pub fn generate() -> Result<Self> {
        let keypair = Builder::new(noise_params())
            .generate_keypair()
            .context("生成设备密钥失败")?;
        Self::from_bytes(&keypair.private, &keypair.public)
    }

    pub fn from_bytes(private: &[u8], public: &[u8]) -> Result<Self> {
        if private.len() != 32 || public.len() != 32 {
            bail!("设备密钥长度无效（应为 32 字节）");
        }
        Ok(Self {
            private_key: hex::encode(private),
            public_key: hex::encode(public),
        })
    }

    pub fn private_bytes(&self) -> Result<Vec<u8>> {
        let bytes = hex::decode(&self.private_key).context("identity.private_key 不是有效的十六进制")?;
        if bytes.len() != 32 {
            bail!("identity.private_key 长度无效");
        }
        Ok(bytes)
    }

    pub fn public_bytes(&self) -> Result<Vec<u8>> {
        let bytes = hex::decode(&self.public_key).context("identity.public_key 不是有效的十六进制")?;
        if bytes.len() != 32 {
            bail!("identity.public_key 长度无效");
        }
        Ok(bytes)
    }

    /// Stable 16-hex-character id derived from the public key.
    pub fn device_id(&self) -> DeviceId {
        match self.public_bytes() {
            Ok(pk) => device_id_from_public(&pk),
            Err(_) => String::new(),
        }
    }
}

/// First 8 bytes of BLAKE3(static public key), lowercase hex.
pub fn device_id_from_public(public: &[u8]) -> DeviceId {
    let hash = blake3::hash(public);
    hex::encode(&hash.as_bytes()[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_identity_roundtrips() {
        let id = Identity::generate().unwrap();
        assert_eq!(id.private_bytes().unwrap().len(), 32);
        assert_eq!(id.public_bytes().unwrap().len(), 32);
        assert_eq!(id.device_id().len(), 16);
        assert!(id.device_id().bytes().all(|b| b.is_ascii_hexdigit()));
        let encoded = serde_json::to_string(&id).unwrap();
        let back: Identity = serde_json::from_str(&encoded).unwrap();
        assert_eq!(back.device_id(), id.device_id());
        assert_ne!(Identity::generate().unwrap().device_id(), id.device_id());
    }

    #[test]
    fn device_id_is_stable_for_same_public_key() {
        let id = Identity::generate().unwrap();
        let a = device_id_from_public(&id.public_bytes().unwrap());
        let b = device_id_from_public(&id.public_bytes().unwrap());
        assert_eq!(a, b);
    }
}

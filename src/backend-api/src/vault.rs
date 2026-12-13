//! 個人的加密憑證庫：存遠端桌面（RDP / VNC）的登入帳密，只有後端在握手時解開，瀏覽器永遠拿不到密碼。
//! AES-256-GCM，金鑰由 `SECRET_KEY` 衍生（和 TOTP 的金鑰分開），AAD 綁「擁有者 + 這一列」，密文搬到別人或別列就解不開。
//! 換掉 `SECRET_KEY` 之後舊的密文解不開（和 TOTP 一樣），使用者重新存一次即可。
//! Per-user encrypted credential vault for remote desktop logins. AES-256-GCM with a key derived from
//! SECRET_KEY (separate from the TOTP key) and AAD bound to the owner and the row.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

/// 主要金鑰 + 舊金鑰（解得開舊資料，見 `secret_key`）。/ The primary key plus the old one (opens old data, see `secret_key`).
pub struct Vault(Aes256Gcm, Option<Aes256Gcm>);

/// 每一列的 AAD。/ The AAD of one row.
pub fn aad(user_id: i64, credential_id: i64) -> String {
    format!("telepy-credential:{user_id}:{credential_id}")
}

impl Vault {
    pub fn new(secret_key: &str) -> Self {
        Self(Self::cipher(secret_key), crate::secret_key::fallback_for(secret_key).map(Self::cipher))
    }

    fn cipher(secret_key: &str) -> Aes256Gcm {
        let key = Sha256::digest(format!("telepy-vault-v1:{secret_key}").as_bytes());
        Aes256Gcm::new(&key)
    }

    /// 還是用舊金鑰加密的：改用目前的金鑰重新加密（已經是新的或解不開 = None）。
    /// Sealed with the old key: re-sealed under the current one (already current, or unreadable = None).
    pub fn reseal(&self, aad: &str, sealed: &str) -> Option<String> {
        if Self::open_with(&self.0, aad, sealed).is_some() {
            return None;
        }
        let plain = Self::open_with(self.1.as_ref()?, aad, sealed)?;
        Some(self.seal(aad, &plain))
    }

    // AES-GCM 只在明文超過 64 GiB 時才回錯；這裡封的是記憶體裡的密碼、金鑰。/ AES-GCM only fails on a plaintext beyond 64 GiB; what is sealed here is passwords and keys held in memory.
    #[allow(clippy::expect_used)]
    pub fn seal(&self, aad: &str, plaintext: &[u8]) -> String {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = self.0.encrypt(Nonce::from_slice(&nonce), Payload { msg: plaintext, aad: aad.as_bytes() }).expect("AES-GCM encryption cannot fail");
        let mut blob = nonce.to_vec();
        blob.extend(ct);
        format!("v1:{}", STANDARD.encode(blob))
    }

    pub fn open(&self, aad: &str, sealed: &str) -> Option<Vec<u8>> {
        Self::open_with(&self.0, aad, sealed).or_else(|| Self::open_with(self.1.as_ref()?, aad, sealed))
    }

    fn open_with(cipher: &Aes256Gcm, aad: &str, sealed: &str) -> Option<Vec<u8>> {
        let blob = STANDARD.decode(sealed.strip_prefix("v1:")?).ok()?;
        if blob.len() < 12 + 16 {
            return None;
        }
        let (nonce, ct) = blob.split_at_checked(12)?;
        cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: aad.as_bytes() }).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_binding() {
        let v = Vault::new("k");
        let sealed = v.seal(&aad(1, 7), b"hunter2");
        assert!(!sealed.contains("hunter2"));
        assert_eq!(v.open(&aad(1, 7), &sealed).as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(v.open(&aad(2, 7), &sealed), None, "another owner");
        assert_eq!(v.open(&aad(1, 8), &sealed), None, "another row");
        assert_eq!(Vault::new("other").open(&aad(1, 7), &sealed), None, "another SECRET_KEY");
        assert_ne!(v.seal(&aad(1, 7), b"hunter2"), sealed, "fresh nonce every time");
    }

    #[test]
    fn data_sealed_with_the_old_default_opens_and_is_resealed() {
        let old = Vault::new(crate::config::DJANGO_DEFAULT_SECRET_KEY);
        let sealed = old.seal(&aad(1, 7), b"hunter2");
        let new = Vault::new("a-new-key");
        assert_eq!(new.open(&aad(1, 7), &sealed).as_deref(), Some(&b"hunter2"[..]), "the old default still opens");
        let fresh = new.reseal(&aad(1, 7), &sealed).expect("re-sealed");
        assert_eq!(old.open(&aad(1, 7), &fresh), None, "the public default no longer opens it");
        assert_eq!(new.open(&aad(1, 7), &fresh).as_deref(), Some(&b"hunter2"[..]));
        assert_eq!(new.reseal(&aad(1, 7), &fresh), None, "already current");
        assert_eq!(Vault::new("x").reseal(&aad(1, 7), &Vault::new("y").seal(&aad(1, 7), b"z")), None, "neither key opens it");
    }
}

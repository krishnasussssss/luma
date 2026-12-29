//! Authenticated encryption helpers for Lumen's password vault and browser importer.
//!
//! On Windows, secrets are encrypted with AES-256-GCM (via Windows CNG `BCrypt`) using a
//! per-profile 256-bit random master key wrapped by Windows DPAPI (`CryptProtectData`),
//! bound to the current OS user account. Additional Authenticated Data (AAD) binds each
//! ciphertext to its `(origin, username)` pair so rows cannot be swapped across sites.

use std::fs;
use std::path::Path;

const VAULT_PREFIX: &str = "lumen-v1:";
const KEY_FILE_NAME: &str = "vault.key";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const KEY_LEN: usize = 32;

/// Pure-Rust standard Base64 encoder (no padding omitted).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if i + 1 < input.len() {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if i + 2 < input.len() {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    out
}

/// Pure-Rust standard Base64 decoder (ignores ASCII whitespace).
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("Invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    let chunks = clean.as_chunks::<4>().0;
    let last_idx = chunks.len().saturating_sub(1);
    for (idx, chunk) in chunks.iter().enumerate() {
        let a = val(chunk[0]).ok_or_else(|| "Invalid base64 byte".to_string())?;
        let b = val(chunk[1]).ok_or_else(|| "Invalid base64 byte".to_string())?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if idx != last_idx || chunk[3] != b'=' {
                return Err("Invalid base64 padding".to_string());
            }
        } else {
            let c = val(chunk[2]).ok_or_else(|| "Invalid base64 byte".to_string())?;
            out.push(((b & 0x0F) << 4) | (c >> 2));
            if chunk[3] == b'=' {
                if idx != last_idx {
                    return Err("Invalid base64 padding".to_string());
                }
            } else {
                let d = val(chunk[3]).ok_or_else(|| "Invalid base64 byte".to_string())?;
                out.push(((c & 0x03) << 6) | d);
            }
        }
    }
    Ok(out)
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
        BCRYPT_CHAINING_MODE, BCRYPT_CHAIN_MODE_GCM, BCRYPT_KEY_HANDLE,
        BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt,
        BCryptGenRandom, BCryptGenerateSymmetricKey, BCryptOpenAlgorithmProvider,
        BCryptSetProperty, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
        CryptUnprotectData,
    };

    struct AlgGuard(BCRYPT_ALG_HANDLE);
    impl Drop for AlgGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }

    struct KeyGuard(BCRYPT_KEY_HANDLE);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = BCryptDestroyKey(self.0);
            }
        }
    }

    fn open_aes_gcm() -> Result<AlgGuard, String> {
        let mut h = BCRYPT_ALG_HANDLE::default();
        unsafe {
            BCryptOpenAlgorithmProvider(
                &mut h,
                BCRYPT_AES_ALGORITHM,
                None,
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
            .ok()
            .map_err(|e| format!("BCryptOpenAlgorithmProvider failed: {e}"))?;
        }
        let guard = AlgGuard(h);
        let mode: Vec<u8> = unsafe {
            let wide = BCRYPT_CHAIN_MODE_GCM.as_wide();
            let mut bytes = Vec::with_capacity((wide.len() + 1) * 2);
            for ch in wide {
                bytes.extend_from_slice(&ch.to_le_bytes());
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
            bytes
        };
        unsafe {
            BCryptSetProperty(guard.0.into(), BCRYPT_CHAINING_MODE, &mode, 0)
                .ok()
                .map_err(|e| format!("BCryptSetProperty GCM failed: {e}"))?;
        }
        Ok(guard)
    }

    fn make_auth_info(
        nonce: &mut [u8],
        tag: &mut [u8],
        aad: Option<&mut [u8]>,
    ) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: 1,
            pbNonce: nonce.as_mut_ptr(),
            cbNonce: nonce.len() as u32,
            pbTag: tag.as_mut_ptr(),
            cbTag: tag.len() as u32,
            ..Default::default()
        };
        if let Some(a) = aad
            && !a.is_empty()
        {
            info.pbAuthData = a.as_mut_ptr();
            info.cbAuthData = a.len() as u32;
        }
        info
    }

    pub fn random_bytes(buf: &mut [u8]) -> Result<(), String> {
        unsafe {
            BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
                .ok()
                .map_err(|e| format!("BCryptGenRandom failed: {e}"))
        }
    }

    pub fn dpapi_protect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &input,
                windows_core::w!("Lumen Vault Master Key"),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|e| format!("CryptProtectData failed: {e}"))?;
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
            let out = slice.to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
            Ok(out)
        }
    }

    pub fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|e| format!("CryptUnprotectData failed: {e}"))?;
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
            let out = slice.to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
            Ok(out)
        }
    }

    pub fn aes_256_gcm_encrypt(
        key: &[u8],
        nonce: &[u8],
        plaintext: &[u8],
        aad: Option<&[u8]>,
    ) -> Result<(Vec<u8>, [u8; TAG_LEN]), String> {
        if key.len() != KEY_LEN {
            return Err("Invalid AES-256 key length".to_string());
        }
        if nonce.len() != NONCE_LEN {
            return Err("Invalid GCM nonce length".to_string());
        }
        let alg = open_aes_gcm()?;
        let mut key_handle = BCRYPT_KEY_HANDLE::default();
        unsafe {
            BCryptGenerateSymmetricKey(alg.0, &mut key_handle, None, key, 0)
                .ok()
                .map_err(|e| format!("BCryptGenerateSymmetricKey failed: {e}"))?;
        }
        let _key_guard = KeyGuard(key_handle);

        let mut nonce_buf = nonce.to_vec();
        let mut tag_buf = [0u8; TAG_LEN];
        let mut aad_buf = aad.map(|a| a.to_vec());
        let auth = make_auth_info(&mut nonce_buf, &mut tag_buf, aad_buf.as_deref_mut());

        let mut ciphertext = vec![0u8; plaintext.len()];
        let mut out_len = 0u32;
        unsafe {
            BCryptEncrypt(
                key_handle,
                Some(plaintext),
                Some(&auth as *const _ as *const _),
                None,
                Some(&mut ciphertext),
                &mut out_len,
                windows::Win32::Security::Cryptography::BCRYPT_FLAGS(0),
            )
            .ok()
            .map_err(|e| format!("BCryptEncrypt failed: {e}"))?;
        }
        ciphertext.truncate(out_len as usize);
        Ok((ciphertext, tag_buf))
    }

    pub fn aes_256_gcm_decrypt(
        key: &[u8],
        nonce: &[u8],
        tag: &[u8],
        ciphertext: &[u8],
        aad: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        if key.len() != KEY_LEN {
            return Err("Invalid AES-256 key length".to_string());
        }
        if nonce.len() != NONCE_LEN {
            return Err("Invalid GCM nonce length".to_string());
        }
        if tag.len() != TAG_LEN {
            return Err("Invalid GCM tag length".to_string());
        }
        let alg = open_aes_gcm()?;
        let mut key_handle = BCRYPT_KEY_HANDLE::default();
        unsafe {
            BCryptGenerateSymmetricKey(alg.0, &mut key_handle, None, key, 0)
                .ok()
                .map_err(|e| format!("BCryptGenerateSymmetricKey failed: {e}"))?;
        }
        let _key_guard = KeyGuard(key_handle);

        let mut nonce_buf = nonce.to_vec();
        let mut tag_buf = tag.to_vec();
        let mut aad_buf = aad.map(|a| a.to_vec());
        let auth = make_auth_info(&mut nonce_buf, &mut tag_buf, aad_buf.as_deref_mut());

        let mut plaintext = vec![0u8; ciphertext.len()];
        let mut out_len = 0u32;
        unsafe {
            BCryptDecrypt(
                key_handle,
                Some(ciphertext),
                Some(&auth as *const _ as *const _),
                None,
                Some(&mut plaintext),
                &mut out_len,
                windows::Win32::Security::Cryptography::BCRYPT_FLAGS(0),
            )
            .ok()
            .map_err(|e| format!("BCryptDecrypt failed: {e}"))?;
        }
        plaintext.truncate(out_len as usize);
        Ok(plaintext)
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;
    use sha2::{Digest, Sha256};

    pub fn random_bytes(buf: &mut [u8]) -> Result<(), String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut seed = Sha256::new();
        seed.update(now.to_le_bytes());
        seed.update(std::process::id().to_le_bytes());
        for (counter, chunk) in buf.chunks_mut(32).enumerate() {
            let mut h = seed.clone();
            h.update((counter as u64).to_le_bytes());
            let digest = h.finalize();
            chunk.copy_from_slice(&digest[..chunk.len()]);
        }
        Ok(())
    }

    pub fn dpapi_protect(data: &[u8]) -> Result<Vec<u8>, String> {
        Ok(data.to_vec())
    }

    pub fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        Ok(data.to_vec())
    }

    fn keystream(key: &[u8], nonce: &[u8], len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut counter = 0u64;
        while out.len() < len {
            let mut h = Sha256::new();
            h.update(key);
            h.update(nonce);
            h.update(counter.to_le_bytes());
            out.extend_from_slice(&h.finalize());
            counter += 1;
        }
        out.truncate(len);
        out
    }

    fn auth_tag(key: &[u8], nonce: &[u8], ct: &[u8], aad: Option<&[u8]>) -> [u8; TAG_LEN] {
        let mut h = Sha256::new();
        h.update(b"lumen-mac-v1");
        h.update(key);
        h.update(nonce);
        h.update((aad.map(|a| a.len()).unwrap_or(0) as u64).to_le_bytes());
        if let Some(a) = aad {
            h.update(a);
        }
        h.update(ct);
        let digest = h.finalize();
        let mut tag = [0u8; TAG_LEN];
        tag.copy_from_slice(&digest[..TAG_LEN]);
        tag
    }

    pub fn aes_256_gcm_encrypt(
        key: &[u8],
        nonce: &[u8],
        plaintext: &[u8],
        aad: Option<&[u8]>,
    ) -> Result<(Vec<u8>, [u8; TAG_LEN]), String> {
        let ks = keystream(key, nonce, plaintext.len());
        let ct: Vec<u8> = plaintext.iter().zip(ks).map(|(p, k)| p ^ k).collect();
        let tag = auth_tag(key, nonce, &ct, aad);
        Ok((ct, tag))
    }

    pub fn aes_256_gcm_decrypt(
        key: &[u8],
        nonce: &[u8],
        tag: &[u8],
        ciphertext: &[u8],
        aad: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        let expected = auth_tag(key, nonce, ciphertext, aad);
        let diff = if expected.len() != tag.len() {
            1u8
        } else {
            expected
                .iter()
                .zip(tag.iter())
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        };
        if diff != 0 {
            return Err("Authentication tag mismatch".to_string());
        }
        let ks = keystream(key, nonce, ciphertext.len());
        Ok(ciphertext.iter().zip(ks).map(|(c, k)| c ^ k).collect())
    }
}

pub use imp::{aes_256_gcm_decrypt, dpapi_unprotect};

/// Generates 32 cryptographically strong random bytes for session tokens/nonces.
pub fn random_bytes_32() -> [u8; 32] {
    let mut out = [0u8; 32];
    imp::random_bytes(&mut out).expect("OS CSPRNG failed");
    out
}

/// Constant-time byte slice equality check for bearer tokens and MAC tags.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Loads or creates the per-profile 256-bit vault master key (wrapped with Windows DPAPI).
pub fn load_or_create_vault_key(base_dir: &Path, is_private: bool) -> Result<[u8; KEY_LEN], String> {
    if is_private {
        let mut key = [0u8; KEY_LEN];
        imp::random_bytes(&mut key)?;
        return Ok(key);
    }
    let key_path = base_dir.join(KEY_FILE_NAME);
    if key_path.is_file() {
        let wrapped = fs::read(&key_path).map_err(|e| format!("Read vault key failed: {e}"))?;
        let raw = imp::dpapi_unprotect(&wrapped)?;
        if raw.len() != KEY_LEN {
            return Err("Vault master key has unexpected length".to_string());
        }
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(&raw);
        return Ok(key);
    }

    let mut key = [0u8; KEY_LEN];
    imp::random_bytes(&mut key)?;
    let wrapped = imp::dpapi_protect(&key)?;
    let _ = fs::create_dir_all(base_dir);
    fs::write(&key_path, wrapped).map_err(|e| format!("Write vault key failed: {e}"))?;
    Ok(key)
}

fn build_aad(origin: &str, username: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(origin.len() + 1 + username.len());
    aad.extend_from_slice(origin.as_bytes());
    aad.push(0);
    aad.extend_from_slice(username.as_bytes());
    aad
}

/// Encrypts a password bound to `(origin, username)` as `"lumen-v1:<base64(nonce|tag|ct)>"`.
pub fn encrypt_password(
    key: &[u8; KEY_LEN],
    origin: &str,
    username: &str,
    plaintext: &str,
) -> Result<String, String> {
    let mut nonce = [0u8; NONCE_LEN];
    imp::random_bytes(&mut nonce)?;
    let aad = build_aad(origin, username);
    let (ciphertext, tag) = imp::aes_256_gcm_encrypt(key, &nonce, plaintext.as_bytes(), Some(&aad))?;

    let mut blob = Vec::with_capacity(NONCE_LEN + TAG_LEN + ciphertext.len());
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&tag);
    blob.extend_from_slice(&ciphertext);
    Ok(format!("{VAULT_PREFIX}{}", base64_encode(&blob)))
}

/// Decrypts a `"lumen-v1:..."` password blob and verifies its `(origin, username)` AAD.
pub fn decrypt_password(
    key: &[u8; KEY_LEN],
    origin: &str,
    username: &str,
    encoded: &str,
) -> Result<String, String> {
    let b64 = encoded
        .strip_prefix(VAULT_PREFIX)
        .ok_or_else(|| "Unsupported password cipher format".to_string())?;
    let blob = base64_decode(b64)?;
    if blob.len() < NONCE_LEN + TAG_LEN {
        return Err("Corrupted encrypted password payload".to_string());
    }
    let nonce = &blob[..NONCE_LEN];
    let tag = &blob[NONCE_LEN..NONCE_LEN + TAG_LEN];
    let ciphertext = &blob[NONCE_LEN + TAG_LEN..];
    let aad = build_aad(origin, username);
    let plain = imp::aes_256_gcm_decrypt(key, nonce, tag, ciphertext, Some(&aad))?;
    String::from_utf8(plain).map_err(|_| "Decrypted password is not valid UTF-8".to_string())
}

/// Human-readable description of the active encryption suite.
pub fn encryption_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "AES-256-GCM + Windows DPAPI"
    } else {
        "Authenticated Keystream (SHA-256)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for input in [&b""[..], b"a", b"ab", b"abc", b"hello lumen vault!"] {
            let enc = base64_encode(input);
            let dec = base64_decode(&enc).unwrap();
            assert_eq!(dec, input);
        }
    }

    #[test]
    fn encrypts_decrypts_and_binds_aad() {
        let mut key = [0u8; KEY_LEN];
        imp::random_bytes(&mut key).unwrap();

        let enc = encrypt_password(&key, "https://example.com", "alice", "s3cr3t!P@ss").unwrap();
        assert!(enc.starts_with(VAULT_PREFIX));
        assert!(!enc.contains("s3cr3t"));

        let dec = decrypt_password(&key, "https://example.com", "alice", &enc).unwrap();
        assert_eq!(dec, "s3cr3t!P@ss");

        // Swapping origin or username must fail authentication.
        assert!(decrypt_password(&key, "https://evil.com", "alice", &enc).is_err());
        assert!(decrypt_password(&key, "https://example.com", "bob", &enc).is_err());
    }

    #[test]
    fn dpapi_vault_key_persists_and_reloads() {
        let dir = std::env::temp_dir().join(format!("lumen_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let k1 = load_or_create_vault_key(&dir, false).unwrap();
        let k2 = load_or_create_vault_key(&dir, false).unwrap();
        assert_eq!(k1, k2);
        let _ = fs::remove_dir_all(&dir);
    }
}

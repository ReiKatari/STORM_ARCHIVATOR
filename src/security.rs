use std::sync::atomic::{compiler_fence, Ordering};

#[cfg(target_os = "windows")]
const CRYPTPROTECT_UI_FORBIDDEN_FLAG: u32 = 0x1;
#[cfg(target_os = "windows")]
const DPAPI_VAULT_ENTROPY: &[u8] = b"STORM_ARCHIVATOR_VAULT_V1";

/// Explicitly overwrite a byte slice in place with zeros using volatile writes
/// so the compiler cannot elide clearing sensitive plaintext or key material.
pub fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

#[cfg(target_os = "windows")]
struct ZeroizeVec(Vec<u8>);

#[cfg(target_os = "windows")]
impl Drop for ZeroizeVec {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.0);
    }
}

/// Encrypt a secret string using Windows DPAPI bound to the current user and
/// application entropy (`STORM_ARCHIVATOR_VAULT_V1`). Fails closed on error.
pub fn protect_secret(plaintext: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use base64::Engine;
        use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};

        let mut plain_buf = ZeroizeVec(plaintext.as_bytes().to_vec());
        let mut in_blob = CRYPT_INTEGER_BLOB {
            cbData: plain_buf.0.len() as u32,
            pbData: plain_buf.0.as_mut_ptr(),
        };
        let mut entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: DPAPI_VAULT_ENTROPY.len() as u32,
            pbData: DPAPI_VAULT_ENTROPY.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &mut in_blob,
                std::ptr::null(),
                &mut entropy_blob,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN_FLAG,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("CryptProtectData failed".to_string());
        }
        let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
        let b64 = base64::engine::general_purpose::STANDARD.encode(slice);
        unsafe {
            windows_sys::Win32::Foundation::LocalFree(out_blob.pbData as _);
        }
        Ok(b64)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = plaintext;
        Err("DPAPI secret protection is unavailable on non-Windows platforms".to_string())
    }
}

/// Decrypt a Windows DPAPI-protected Base64 secret string with mandatory
/// application entropy verification and volatile zeroization. Fails closed on error.
pub fn unprotect_secret(b64: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use base64::Engine;
        use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

        let raw_decoded = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|_| "Invalid base64 secret payload".to_string())?;
        let mut raw = ZeroizeVec(raw_decoded);

        let mut in_blob = CRYPT_INTEGER_BLOB {
            cbData: raw.0.len() as u32,
            pbData: raw.0.as_mut_ptr(),
        };
        let mut entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: DPAPI_VAULT_ENTROPY.len() as u32,
            pbData: DPAPI_VAULT_ENTROPY.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &mut in_blob,
                std::ptr::null_mut(),
                &mut entropy_blob,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN_FLAG,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            return Err("CryptUnprotectData failed".to_string());
        }
        let slice = unsafe { std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize) };
        let res = std::str::from_utf8(slice)
            .map(|s| s.to_string())
            .map_err(|_| "Decrypted secret is not valid UTF-8".to_string());
        zeroize_bytes(slice);
        unsafe {
            windows_sys::Win32::Foundation::LocalFree(out_blob.pbData as _);
        }
        res
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = b64;
        Err("DPAPI secret decryption is unavailable on non-Windows platforms".to_string())
    }
}

pub fn dpapi_protect(plaintext: &str) -> Option<String> {
    protect_secret(plaintext).ok()
}

pub fn dpapi_unprotect(b64: &str) -> Option<String> {
    unprotect_secret(b64).ok()
}

/// Redact secret tokens, passwords, and vault ciphertexts before writing log lines to disk.
pub fn sanitize_log_line(raw: &str) -> String {
    let mut out = raw.replace(['\r', '\n'], " ");
    let markers = [
        "storm_pat_",
        "token=",
        "password=",
        "secret_b64",
        "\"password\"",
        "\"secret\"",
        "\"token\"",
        "x-storm-token",
        "storm_arc_tok",
        "authorization:",
    ];
    loop {
        let lower = out.to_ascii_lowercase();
        let mut earliest: Option<(usize, usize)> = None;
        for marker in markers {
            if let Some(idx) = lower.find(marker) {
                let cut = (idx + marker.len()).min(out.len());
                if !out[cut..].starts_with("=[REDACTED]")
                    && !out[cut..].starts_with(":[REDACTED]")
                    && !out[cut..].starts_with("[REDACTED]")
                {
                    match earliest {
                        Some((e_idx, _)) if idx >= e_idx => {}
                        _ => earliest = Some((idx, cut)),
                    }
                }
            }
        }
        let Some((_, cut)) = earliest else {
            break;
        };
        out.replace_range(cut.., "[REDACTED]");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_log_line_redacts_secrets_and_json_fields() {
        assert_eq!(
            sanitize_log_line("auth failed x-storm-token: abcdef123456"),
            "auth failed x-storm-token[REDACTED]"
        );
        assert_eq!(
            sanitize_log_line("payload {\"password\":\"MyPass123\",\"user\":\"a\"}"),
            "payload {\"password\"[REDACTED]"
        );
        assert_eq!(
            sanitize_log_line("vault entry secret_b64=\"AAAA==\""),
            "vault entry secret_b64[REDACTED]"
        );
    }

    #[test]
    fn zeroize_bytes_clears_buffer() {
        let mut buf = b"SecretVaultKey2026".to_vec();
        zeroize_bytes(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));
    }
}

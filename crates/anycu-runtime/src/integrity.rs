//! Tamper evidence for `settings.json`: every save is signed with HMAC-SHA256
//! using a random key kept next to it (`settings.key`, 0600). An unsigned or
//! mis-signed file is ignored at launch (defaults apply), and the running app
//! reverts outside edits.
//!
//! This catches an agent or script editing the JSON. It is not protection
//! against a process that deliberately re-signs the file with the key; that
//! needs a key only AnyCU can read (the data-protection keychain with an
//! access group), which requires a Developer ID. Self-signed builds can't use
//! the Keychain without prompting the user, so the key lives in a file for now.

use anycu_sys::{CCHmac, getentropy};
use std::ffi::c_void;
use std::path::Path;

pub enum KeyState {
    Key(Vec<u8>),
    /// No key file yet (first run).
    Missing,
    /// The key file exists but is unreadable or malformed.
    Bad,
}

pub fn read_key(dir: &Path) -> KeyState {
    match std::fs::read(dir.join("settings.key")) {
        Ok(k) if k.len() == 32 => KeyState::Key(k),
        Ok(_) => KeyState::Bad,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => KeyState::Missing,
        Err(_) => KeyState::Bad,
    }
}

pub fn create_key(dir: &Path) -> Option<Vec<u8>> {
    let mut k = vec![0u8; 32];
    if unsafe { getentropy(k.as_mut_ptr() as *mut c_void, 32) } != 0 {
        return None;
    }
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    // The user's own from its first byte on, also where a file with wider rights was.
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dir.join("settings.key"))
        .ok()?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))
        .ok()?;
    f.write_all(&k).ok()?;
    Some(k)
}

pub fn sign(key: &[u8], data: &[u8]) -> String {
    let mut out = [0u8; 32];
    unsafe {
        CCHmac(
            2, /* kCCHmacAlgSHA256 */
            key.as_ptr() as *const c_void,
            key.len(),
            data.as_ptr() as *const c_void,
            data.len(),
            out.as_mut_ptr() as *mut c_void,
        );
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time comparison of two hex signatures.
pub fn verify(key: &[u8], data: &[u8], sig: &str) -> bool {
    let want = sign(key, data);
    let (a, b) = (want.as_bytes(), sig.trim().as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_known_answer() {
        // RFC 4231 test case 2.
        let sig = sign(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            sig,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(verify(b"Jefe", b"what do ya want for nothing?", &sig));
        assert!(!verify(b"Jefe", b"what do ya want for nothing!", &sig));
        assert!(!verify(b"jefe", b"what do ya want for nothing?", &sig));
        // Every character counts: none missing, and two that change places don't cancel out.
        assert_ne!(sig[..1], sig[1..2]);
        let swapped = format!("{}{}{}", &sig[1..2], &sig[..1], &sig[2..]);
        for forged in ["", &sig[..63], &format!("{sig}0"), &swapped] {
            assert!(
                !verify(b"Jefe", b"what do ya want for nothing?", forged),
                "{forged}"
            );
        }
    }

    /// Only a missing file counts as a first run; a damaged key is none (`Runtime::new` then
    /// starts with the default settings).
    #[test]
    fn a_key_is_random_whole_and_the_users_own() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("us-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(read_key(&dir), KeyState::Missing));
        let key = create_key(&dir).unwrap();
        assert!(matches!(read_key(&dir), KeyState::Key(k) if k == key));
        assert_ne!(create_key(&dir).unwrap(), key);
        let path = dir.join("settings.key");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        for bad in [&key[..31], &[]] {
            std::fs::write(&path, bad).unwrap();
            assert!(matches!(read_key(&dir), KeyState::Bad));
        }
        // There, but it can't be read as a file.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(read_key(&dir), KeyState::Bad));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

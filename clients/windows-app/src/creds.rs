//! API keys in Windows Credential Manager: one generic credential per key,
//! named `Freefall/<ENV NAME>` (for example `Freefall/OPENAI_API_KEY`), kept
//! for this Windows user on this PC only. The app reads a key only to hand it
//! to the brain it starts; the popover and setup pages never receive it.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

fn target(env: &str) -> HSTRING {
    HSTRING::from(format!("Freefall/{env}"))
}

pub fn save(env: &str, key: &str) -> Result<(), String> {
    let target = target(env);
    let user = HSTRING::from(env);
    let mut blob = key.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr() as *mut u16),
        Comment: PWSTR::null(),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(user.as_ptr() as *mut u16),
    };
    // SAFETY: every pointer in `cred` outlives the call.
    let result = unsafe { CredWriteW(&cred, 0) };
    blob.fill(0);
    result.map_err(|e| format!("cannot save the key in Credential Manager: {}", e.message()))
}

/// The key, or None when none is saved.
pub fn load(env: &str) -> Option<String> {
    let target = target(env);
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: CredReadW fills `found` on success; CredFree releases it.
    unsafe {
        CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut found).ok()?;
        let c = &*found;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
        CredFree(found as *const _);
        String::from_utf8(bytes).ok()
    }
}

pub fn saved(env: &str) -> bool {
    load(env).is_some_and(|k| !k.is_empty())
}

pub fn remove(env: &str) -> Result<(), String> {
    let target = target(env);
    // SAFETY: a plain call with a live string.
    match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(_) if !saved(env) => Ok(()),
        Err(e) => Err(format!("cannot remove the key: {}", e.message())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes, reads and removes a real credential under a test-only name.
    #[test]
    fn a_key_round_trips_and_is_removed() {
        let env = "FREEFALL_APP_TEST_KEY";
        let _ = remove(env);
        assert!(!saved(env));
        save(env, "sk-test-0123456789").unwrap();
        assert_eq!(load(env).as_deref(), Some("sk-test-0123456789"));
        save(env, "sk-test-replaced").unwrap();
        assert_eq!(load(env).as_deref(), Some("sk-test-replaced"));
        remove(env).unwrap();
        assert!(!saved(env));
        remove(env).unwrap();
    }
}

use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};

fn target(scope: &str) -> Vec<u16> {
    format!("String account {scope}")
        .encode_utf16()
        .chain([0])
        .collect()
}

pub fn load(scope: &str) -> Option<String> {
    let target = target(scope);
    let mut entry = std::ptr::null_mut();
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) == 0 {
            return None;
        }
        let blob = &*entry;
        let result = if !blob.CredentialBlob.is_null() && blob.CredentialBlobSize <= 2048 {
            String::from_utf8(
                std::slice::from_raw_parts(blob.CredentialBlob, blob.CredentialBlobSize as usize)
                    .to_vec(),
            )
            .ok()
        } else {
            None
        };
        CredFree(entry.cast());
        result
    }
}

pub fn save(scope: &str, token: &str) -> bool {
    let mut target = target(scope);
    let mut bytes = token.as_bytes().to_vec();
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlob: bytes.as_mut_ptr(),
        CredentialBlobSize: bytes.len() as u32,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&entry, 0) != 0 }
}

pub fn clear(scope: &str) {
    unsafe { CredDeleteW(target(scope).as_ptr(), CRED_TYPE_GENERIC, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storing_a_refresh_rotation_replaces_the_previous_credential() {
        let scope = format!("test-{:032x}", rand::random::<u128>());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                clear(&self.0);
            }
        }
        let _cleanup = Cleanup(scope.clone());
        assert!(load(&scope).is_none());
        assert!(save(&scope, "first synthetic credential"));
        assert!(save(&scope, "replacement synthetic credential"));
        assert_eq!(
            load(&scope).as_deref(),
            Some("replacement synthetic credential")
        );
        clear(&scope);
        assert!(load(&scope).is_none());
    }
}

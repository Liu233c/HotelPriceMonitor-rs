use base64::{engine::general_purpose::STANDARD, Engine as _};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

pub fn protect(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, windows::core::Error> {
    transform(data, true, entropy)
}

pub fn unprotect(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, windows::core::Error> {
    transform(data, false, entropy)
}

pub fn protect_string(plain: &str, entropy: Option<&[u8]>) -> String {
    if plain.is_empty() {
        return String::new();
    }
    match protect(plain.as_bytes(), entropy) {
        Ok(bytes) => STANDARD.encode(bytes),
        Err(_) => String::new(),
    }
}

pub fn unprotect_string(protected: &str, entropy: Option<&[u8]>) -> String {
    if protected.is_empty() {
        return String::new();
    }
    let Ok(bytes) = STANDARD.decode(protected) else {
        return String::new();
    };
    match unprotect(&bytes, entropy) {
        Ok(plain) => String::from_utf8(plain).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn transform(
    data: &[u8],
    encrypt: bool,
    entropy: Option<&[u8]>,
) -> Result<Vec<u8>, windows::core::Error> {
    let mut input_buf = data.to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: input_buf.len() as u32,
        pbData: if input_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            input_buf.as_mut_ptr()
        },
    };

    let mut entropy_buf = entropy.map(|e| e.to_vec()).unwrap_or_default();
    let entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_buf.len() as u32,
        pbData: if entropy_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            entropy_buf.as_mut_ptr()
        },
    };
    let entropy_ptr = if entropy_buf.is_empty() {
        None
    } else {
        Some(&entropy_blob as *const CRYPT_INTEGER_BLOB)
    };

    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &in_blob,
                None,
                entropy_ptr,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )?;
        } else {
            CryptUnprotectData(
                &in_blob,
                None,
                entropy_ptr,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )?;
        }

        let result = if out_blob.cbData > 0 && !out_blob.pbData.is_null() {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        } else {
            Vec::new()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData as _)));
        }
        Ok(result)
    }
}

use std::fs::File;
use std::os::windows::io::AsRawHandle;

use windows::core::{w, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    HANDLE, HWND, S_OK, TRUST_E_NOSIGNATURE, TRUST_E_PROVIDER_UNKNOWN, TRUST_E_SUBJECT_FORM_UNKNOWN,
};
use windows::Win32::Security::Cryptography::Catalog::{
    CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminEnumCatalogFromHash,
    CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext,
    CATALOG_INFO,
};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Signature {
    By(String),
    Unconfirmed,
    Missing,
}

pub fn of(path: &str) -> Option<Signature> {
    let file = File::open(path).ok()?;
    let name = HSTRING::from(path);
    Some(match by_itself(&name) {
        Signature::Missing => by_catalog(&name, HANDLE(file.as_raw_handle())).unwrap_or(Signature::Missing),
        found => found,
    })
}

fn by_itself(path: &HSTRING) -> Signature {
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        ..Default::default()
    };
    verify(WTD_CHOICE_FILE, WINTRUST_DATA_0 { pFile: &mut file })
}

fn by_catalog(path: &HSTRING, file: HANDLE) -> Option<Signature> {
    unsafe {
        let mut admin = 0;
        CryptCATAdminAcquireContext2(&mut admin, None, w!("SHA256"), None, None).ok()?;
        let found = find_catalog(admin, path, file);
        let _ = CryptCATAdminReleaseContext(admin, 0);
        found
    }
}

unsafe fn find_catalog(admin: isize, path: &HSTRING, file: HANDLE) -> Option<Signature> {
    let mut hash = [0u8; 64];
    let mut length = hash.len() as u32;
    CryptCATAdminCalcHashFromFileHandle2(admin, file, &mut length, Some(hash.as_mut_ptr()), None).ok()?;
    let hash = &mut hash[..length as usize];
    let catalog = CryptCATAdminEnumCatalogFromHash(admin, hash, None, None);
    if catalog == 0 {
        return None;
    }
    let mut info = CATALOG_INFO { cbStruct: size_of::<CATALOG_INFO>() as u32, ..Default::default() };
    let known = CryptCATCatalogInfoFromContext(catalog, &mut info, 0).is_ok();
    let tag = HSTRING::from(hash.iter().map(|b| format!("{b:02X}")).collect::<String>());
    let mut member = WINTRUST_CATALOG_INFO {
        cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
        pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
        pcwszMemberTag: PCWSTR(tag.as_ptr()),
        pcwszMemberFilePath: PCWSTR(path.as_ptr()),
        hMemberFile: file,
        pbCalculatedFileHash: hash.as_mut_ptr(),
        cbCalculatedFileHash: length,
        hCatAdmin: admin,
        ..Default::default()
    };
    let signer = known.then(|| verify(WTD_CHOICE_CATALOG, WINTRUST_DATA_0 { pCatalog: &mut member }));
    let _ = CryptCATAdminReleaseCatalogContext(admin, catalog, 0);
    signer
}

fn verify(choice: WINTRUST_DATA_UNION_CHOICE, subject: WINTRUST_DATA_0) -> Signature {
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: choice,
        Anonymous: subject,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let nobody = HWND(-1isize as _);
    unsafe {
        let result = HRESULT(WinVerifyTrust(nobody, &mut action, (&raw mut data).cast()));
        let found = match result {
            S_OK => signer(data.hWVTStateData).map_or(Signature::Unconfirmed, Signature::By),
            TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => {
                Signature::Missing
            }
            _ => Signature::Unconfirmed,
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nobody, &mut action, (&raw mut data).cast());
        found
    }
}

unsafe fn signer(state: HANDLE) -> Option<String> {
    let provider = WTHelperProvDataFromStateData(state);
    if provider.is_null() {
        return None;
    }
    let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
    if signer.is_null() {
        return None;
    }
    let cert = WTHelperGetProvCertFromChain(signer, 0);
    if cert.is_null() || (*cert).pCert.is_null() {
        return None;
    }
    let mut name = [0u16; 256];
    let length = CertGetNameStringW((*cert).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
    (length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_windows_programs_from_unsigned_ones() {
        if std::env::var("WINEPREFIX").is_ok() {
            return;
        }
        let root = std::env::var("SystemRoot").unwrap();
        for name in [r"System32\cmd.exe", "explorer.exe"] {
            let signature = of(&format!(r"{root}\{name}"));
            assert!(
                matches!(&signature, Some(Signature::By(who)) if who.contains("Microsoft")),
                "{signature:?}"
            );
        }
        let us = std::env::current_exe().unwrap();
        assert_eq!(of(us.to_str().unwrap()), Some(Signature::Missing));
        assert_eq!(of(r"C:\nope.exe"), None);
    }
}

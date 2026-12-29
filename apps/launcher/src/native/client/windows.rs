use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Security::{Cryptography::*, WinTrust::*},
    Storage::FileSystem::GetDriveTypeW,
    System::Registry::*,
};

pub(super) fn signed_by(path: &Path, publisher: &str) -> bool {
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // 从本次校验返回的签名链读取发布者，避免误取同一文件中未经验证的其他签名。
    unsafe {
        let result = WinVerifyTrust(null_mut(), &mut policy, (&raw mut data).cast());
        let valid = result == 0
            && (|| {
                let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
                if provider.is_null() {
                    return false;
                }
                let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                if signer.is_null() {
                    return false;
                }
                let Some(cert) = WTHelperGetProvCertFromChain(signer, 0).as_ref() else {
                    return false;
                };
                if cert.pCert.is_null() {
                    return false;
                }
                [szOID_ORGANIZATION_NAME, szOID_COMMON_NAME]
                    .iter()
                    .any(|&oid| {
                        let mut buf = [0u16; 512];
                        let n = CertGetNameStringW(
                            cert.pCert,
                            CERT_NAME_ATTR_TYPE,
                            0,
                            oid.cast(),
                            buf.as_mut_ptr(),
                            buf.len() as u32,
                        ) as usize;
                        if !(2..buf.len()).contains(&n) {
                            return false;
                        }
                        let subject = String::from_utf16_lossy(&buf[..n - 1]).to_ascii_lowercase();
                        subject
                            .strip_prefix(&publisher.to_ascii_lowercase())
                            .is_some_and(|rest| {
                                !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                            })
                    })
            })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(null_mut(), &mut policy, (&raw mut data).cast());
        valid
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn property(key: HKEY, subkey: &[u16], field: &str) -> String {
    let mut buf = [0u16; 4096];
    let mut bytes = size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            key,
            subkey.as_ptr(),
            wide(field).as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return String::new();
    }
    String::from_utf16_lossy(buf.split(|&c| c == 0).next().unwrap_or_default())
}

pub(super) fn registered() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let icon =
        regex::Regex::new(r#"(?i)^\s*(?:"([^"]+\.exe)"|([^"]+?\.exe))(?:\s*,\s*-?\d+)?\s*$"#)
            .unwrap();
    for (root, flags) in [
        (HKEY_CURRENT_USER, 0),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    ] {
        let subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
        let mut key = null_mut();
        if unsafe { RegOpenKeyExW(root, subkey.as_ptr(), 0, KEY_READ | flags, &mut key) } != 0 {
            continue;
        }
        for i in 0.. {
            let mut child = [0u16; 256];
            let mut len = child.len() as u32;
            if unsafe {
                RegEnumKeyExW(
                    key,
                    i,
                    child.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            } != 0
            {
                break;
            }
            let name = property(key, &child, "DisplayName").to_ascii_lowercase();
            if !["hypergryph", "鹰角", "明日方舟", "arknights"]
                .iter()
                .any(|s| name.contains(*s))
            {
                continue;
            }
            let install = property(key, &child, "InstallLocation");
            if !install.is_empty() {
                paths.push(PathBuf::from(install));
            }
            let display = property(key, &child, "DisplayIcon");
            if let Some(c) = icon.captures(&display)
                && let Some(exe) = c.get(1).or_else(|| c.get(2))
                && let Some(dir) = Path::new(exe.as_str().trim()).parent()
            {
                paths.push(dir.to_owned());
            }
        }
        unsafe {
            RegCloseKey(key);
        }
    }
    paths
}

pub(super) fn common() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for letter in 'C'..='Z' {
        let drive = format!("{letter}:\\");
        if unsafe { GetDriveTypeW(wide(&drive).as_ptr()) } != 3 {
            continue;
        } // DRIVE_FIXED
        for parent in ["", "Game", "Games", "Program Files", "Program Files (x86)"] {
            for name in ["Hypergryph Launcher", "Arknights"] {
                paths.push(Path::new(&drive).join(parent).join(name));
            }
        }
    }
    paths
}

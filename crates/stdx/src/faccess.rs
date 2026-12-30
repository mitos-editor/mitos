//! Functions for managine file metadata.
//! From <https://github.com/Freaky/faccess>

use std::io;
use std::path::Path;

#[cfg(unix)]
mod imp {
    use super::*;

    use rustix::fs::Access;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    pub fn write_access(p: &Path) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            // If mitos has ambient CAP_DAC_OVERRIDE, everything is accessible regardless of mode bits
            use rustix::thread::{capability_is_in_ambient_set, CapabilitySet};
            if capability_is_in_ambient_set(CapabilitySet::DAC_OVERRIDE).unwrap_or(false) {
                return Ok(());
            }
        }

        rustix::fs::access(p, Access::WRITE_OK)?;
        Ok(())
    }

    fn chown(p: &Path, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
        let uid = uid.map(rustix::fs::Uid::from_raw);
        let gid = gid.map(rustix::fs::Gid::from_raw);
        rustix::fs::chown(p, uid, gid)?;
        Ok(())
    }

    pub fn copy_metadata(from: &Path, to: &Path) -> io::Result<()> {
        let from_meta = std::fs::metadata(from)?;
        let to_meta = std::fs::metadata(to)?;
        let from_gid = from_meta.gid();
        let to_gid = to_meta.gid();

        let mut perms = from_meta.permissions();
        perms.set_mode(perms.mode() & 0o0777);
        if from_gid != to_gid && chown(to, None, Some(from_gid)).is_err() {
            let new_perms = (perms.mode() & 0o0707) | ((perms.mode() & 0o07) << 3);
            perms.set_mode(new_perms);
        }

        #[cfg(target_os = "macos")]
        {
            use std::fs::{File, FileTimes};
            use std::os::macos::fs::FileTimesExt;

            let to_file = File::options().write(true).open(to)?;
            let times = FileTimes::new().set_created(from_meta.created()?);
            to_file.set_times(times)?;
        }

        std::fs::set_permissions(to, perms)?;

        Ok(())
    }

    pub fn hardlink_count(p: &Path) -> std::io::Result<u64> {
        let metadata = p.metadata()?;
        Ok(metadata.nlink())
    }
}

// Adapted from faccess, licensed under MIT.
#[cfg(windows)]
mod imp {

    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AccessCheck, EqualSid, GetSecurityDescriptorControl, GetSidIdentifierAuthority,
        ImpersonateSelf, IsValidSid, MapGenericMask, RevertToSelf, SecurityImpersonation, ACL,
        DACL_SECURITY_INFORMATION, GENERIC_MAPPING, GROUP_SECURITY_INFORMATION,
        LABEL_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        PRIVILEGE_SET, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_DESCRIPTOR_CONTROL, SE_DACL_PRESENT, SE_DACL_PROTECTED, SID_IDENTIFIER_AUTHORITY,
        TOKEN_DUPLICATE, TOKEN_QUERY, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ALL_ACCESS,
        FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

    use super::*;

    use std::os::windows::{
        ffi::OsStrExt,
        fs::{FileTimesExt, OpenOptionsExt},
        io::AsRawHandle,
    };

    use std::fs::{File, FileTimes};

    struct SecurityDescriptor {
        path: Vec<u16>,
        sd: PSECURITY_DESCRIPTOR,
        owner: PSID,
        group: PSID,
        dacl: *mut ACL,
    }

    impl Drop for SecurityDescriptor {
        fn drop(&mut self) {
            if !self.sd.is_null() {
                unsafe {
                    LocalFree(self.sd);
                }
            }
        }
    }

    impl SecurityDescriptor {
        fn for_path(p: &Path) -> io::Result<SecurityDescriptor> {
            let path = std::fs::canonicalize(p)?;
            let pathos = path.into_os_string();
            let mut pathw: Vec<u16> = Vec::with_capacity(pathos.len() + 1);
            pathw.extend(pathos.encode_wide());
            pathw.push(0);

            let mut sd = std::ptr::null_mut();
            let mut owner = std::ptr::null_mut();
            let mut group = std::ptr::null_mut();
            let mut dacl = std::ptr::null_mut();

            let err = unsafe {
                GetNamedSecurityInfoW(
                    pathw.as_ptr(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION
                        | GROUP_SECURITY_INFORMATION
                        | DACL_SECURITY_INFORMATION
                        | LABEL_SECURITY_INFORMATION,
                    &mut owner,
                    &mut group,
                    &mut dacl,
                    std::ptr::null_mut(),
                    &mut sd,
                )
            };

            if err == ERROR_SUCCESS {
                Ok(SecurityDescriptor {
                    path: pathw,
                    sd,
                    owner,
                    group,
                    dacl,
                })
            } else {
                Err(io::Error::from_raw_os_error(err as i32))
            }
        }

        fn control(&self) -> io::Result<SECURITY_DESCRIPTOR_CONTROL> {
            let mut control = 0;
            let mut revision = 0;
            // SAFETY: The descriptor returned by GetNamedSecurityInfoW is owned by self.
            if unsafe { GetSecurityDescriptorControl(self.sd, &mut control, &mut revision) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(control)
        }

        fn descriptor(&self) -> &PSECURITY_DESCRIPTOR {
            &self.sd
        }

        fn owner(&self) -> &PSID {
            &self.owner
        }
    }

    struct ThreadToken(HANDLE);
    impl Drop for ThreadToken {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    impl ThreadToken {
        fn new() -> io::Result<Self> {
            unsafe {
                if ImpersonateSelf(SecurityImpersonation) == 0 {
                    return Err(io::Error::last_os_error());
                }

                let mut token: HANDLE = std::ptr::null_mut();
                let err = OpenThreadToken(
                    GetCurrentThread(),
                    TOKEN_DUPLICATE | TOKEN_QUERY,
                    0,
                    &mut token,
                );

                RevertToSelf();

                if err == 0 {
                    return Err(io::Error::last_os_error());
                }

                Ok(Self(token))
            }
        }

        fn as_handle(&self) -> &HANDLE {
            &self.0
        }
    }

    // Based roughly on Tcl's NativeAccess()
    // https://github.com/tcltk/tcl/blob/2ee77587e4dc2150deb06b48f69db948b4ab0584/win/tclWinFile.c
    pub fn write_access(p: &Path) -> io::Result<()> {
        let mut mode = FILE_GENERIC_WRITE;
        let md = p.metadata()?;

        if !md.is_dir() {
            // Read Only is ignored for directories
            if md.permissions().readonly() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "File is read only",
                ));
            }

            return std::fs::OpenOptions::new()
                .access_mode(mode)
                .open(p)
                .map(|_| ());
        }

        let sd = SecurityDescriptor::for_path(p)?;

        // Unmapped Samba users are assigned a top level authority of 22
        // ACL tests are likely to be misleading
        const SAMBA_UNMAPPED: SID_IDENTIFIER_AUTHORITY = SID_IDENTIFIER_AUTHORITY {
            Value: [0, 0, 0, 0, 0, 22],
        };
        unsafe {
            let owner = sd.owner();
            if IsValidSid(*owner) != 0
                && (*GetSidIdentifierAuthority(*owner)).Value == SAMBA_UNMAPPED.Value
            {
                return Ok(());
            }
        }

        let token = ThreadToken::new()?;

        let mut privileges: PRIVILEGE_SET = unsafe { std::mem::zeroed() };
        let mut granted_access: u32 = 0;
        let mut privileges_length = std::mem::size_of::<PRIVILEGE_SET>() as u32;
        let mut result = 0;

        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ,
            GenericWrite: FILE_GENERIC_WRITE,
            GenericExecute: FILE_GENERIC_EXECUTE,
            GenericAll: FILE_ALL_ACCESS,
        };

        unsafe { MapGenericMask(&mut mode, &mapping) };

        if unsafe {
            AccessCheck(
                *sd.descriptor(),
                *token.as_handle(),
                mode,
                &mapping,
                &mut privileges,
                &mut privileges_length,
                &mut granted_access,
                &mut result,
            )
        } != 0
        {
            if result == 0 {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Permission Denied",
                ))
            } else {
                Ok(())
            }
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn chown(p: &Path, sd: SecurityDescriptor) -> io::Result<()> {
        let target = SecurityDescriptor::for_path(p)?;
        // Setting either SID requires WRITE_OWNER, even when it already matches.
        // SAFETY: Both descriptors stay alive and EqualSid only sees valid SIDs.
        let needs_update = |source: PSID, current: PSID| unsafe {
            !source.is_null()
                && IsValidSid(source) != 0
                && (current.is_null() || IsValidSid(current) == 0 || EqualSid(source, current) == 0)
        };

        let mut owner = std::ptr::null_mut();
        let mut group = std::ptr::null_mut();
        let mut dacl = std::ptr::null();

        let mut si = OBJECT_SECURITY_INFORMATION::default();
        if needs_update(sd.owner, target.owner) {
            si |= OWNER_SECURITY_INFORMATION;
            owner = sd.owner;
        }

        if needs_update(sd.group, target.group) {
            si |= GROUP_SECURITY_INFORMATION;
            group = sd.group;
        }

        let control = sd.control()?;
        // A null DACL can be present and must be passed through as null.
        if control & SE_DACL_PRESENT != 0 {
            si |= DACL_SECURITY_INFORMATION;
            si |= if control & SE_DACL_PROTECTED != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            dacl = sd.dacl.cast_const();
        }

        if si == 0 {
            return Ok(());
        }

        let err = unsafe {
            SetNamedSecurityInfoW(
                target.path.as_ptr(),
                SE_FILE_OBJECT,
                si,
                owner,
                group,
                dacl,
                std::ptr::null(),
            )
        };

        if err == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(err as i32))
        }
    }

    pub fn copy_metadata(from: &Path, to: &Path) -> io::Result<()> {
        let sd = SecurityDescriptor::for_path(from)?;
        chown(to, sd)?;

        let meta = std::fs::metadata(from)?;
        let perms = meta.permissions();

        let to_file = File::options().write(true).open(to)?;
        let times = FileTimes::new().set_created(meta.created()?);
        to_file.set_times(times)?;

        std::fs::set_permissions(to, perms)?;

        Ok(())
    }

    pub fn hardlink_count(p: &Path) -> std::io::Result<u64> {
        let file = std::fs::File::open(p)?;
        let handle = file.as_raw_handle();
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };

        if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(info.nNumberOfLinks as u64)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn copy_metadata_does_not_require_write_owner_for_matching_sids() {
            use windows_sys::Win32::Storage::FileSystem::WRITE_OWNER;

            let directory = tempfile::tempdir().unwrap();
            let source = directory.path().join("source.txt");
            let target = directory.path().join("target.txt");
            File::create(&source).unwrap();
            File::create(&target).unwrap();

            // Deny WRITE_OWNER to Everyone on the staged file, even on a CI
            // runner whose temp directory normally grants full control.
            let output = std::process::Command::new("icacls")
                .arg(&target)
                .args(["/deny", "*S-1-1-0:(WO)"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let err = File::options()
                .access_mode(WRITE_OWNER)
                .open(&target)
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

            copy_metadata(&source, &target).unwrap();
        }

        #[test]
        fn copy_metadata_preserves_dacl_inheritance() {
            let directory = tempfile::tempdir().unwrap();
            let inherited = directory.path().join("inherited.txt");
            let protected = directory.path().join("protected.txt");
            let target = directory.path().join("target.txt");
            for path in [&inherited, &protected, &target] {
                File::create(path).unwrap();
            }

            let output = std::process::Command::new("icacls")
                .arg(&protected)
                .arg("/inheritancelevel:d")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");

            let is_protected = |path: &Path| {
                SecurityDescriptor::for_path(path)
                    .unwrap()
                    .control()
                    .unwrap()
                    & SE_DACL_PROTECTED
                    != 0
            };
            assert!(is_protected(&protected));
            assert!(!is_protected(&inherited));
            assert!(!is_protected(&target));

            copy_metadata(&protected, &target).unwrap();
            assert!(is_protected(&target));
            copy_metadata(&inherited, &target).unwrap();
            assert!(!is_protected(&target));
        }
    }
}

// Licensed under MIT from faccess except for `copy_metadata`
#[cfg(not(any(unix, windows)))]
mod imp {
    use super::*;

    pub fn write_access(p: &Path) -> io::Result<()> {
        if std::fs::metadata(p)?.permissions().readonly() {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Path is read only",
            ))
        } else {
            Ok(())
        }
    }

    pub fn copy_metadata(from: &path, to: &Path) -> io::Result<()> {
        let meta = std::fs::metadata(from)?;
        let perms = meta.permissions();
        std::fs::set_permissions(to, perms)?;

        Ok(())
    }
}

pub fn readonly(p: &Path) -> bool {
    match imp::write_access(p) {
        Ok(_) => false,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

pub fn copy_metadata(from: &Path, to: &Path) -> io::Result<()> {
    imp::copy_metadata(from, to)
}

pub fn hardlink_count(p: &Path) -> io::Result<u64> {
    imp::hardlink_count(p)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn writable_directory_passes_acl_check() {
        let directory = tempfile::tempdir().unwrap();
        super::imp::write_access(directory.path()).unwrap();
    }
}

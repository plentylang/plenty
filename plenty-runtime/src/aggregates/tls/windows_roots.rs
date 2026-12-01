//! Snapshot Windows trust anchors for the existing rustls verification pipeline.
use super::{CertificateDer, NO_ROOTS, RootCertStore};
use std::ffi::{CStr, c_char, c_void};
use std::{io, ptr, slice};

#[repr(C)]
struct Certificate {
    encoding: u32,
    encoded: *const u8,
    length: u32,
    info: *const c_void,
    store: *mut c_void,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CertOpenStore(
        provider: *const c_char,
        encoding: u32,
        crypt: usize,
        flags: u32,
        name: *const c_void,
    ) -> *mut c_void;
    fn CertCloseStore(store: *mut c_void, flags: u32) -> i32;
    fn CertEnumCertificatesInStore(
        store: *mut c_void,
        previous: *const Certificate,
    ) -> *const Certificate;
    fn CertFreeCertificateContext(cert: *const Certificate) -> i32;
    fn CertFindCertificateInStore(
        store: *mut c_void,
        encoding: u32,
        flags: u32,
        kind: u32,
        value: *const c_void,
        previous: *const Certificate,
    ) -> *const Certificate;
    fn CertGetValidUsages(
        count: u32,
        certs: *const *const Certificate,
        uses: *mut i32,
        oids: *mut *mut c_char,
        size: *mut u32,
    ) -> i32;
    fn CertVerifyTimeValidity(time: *const c_void, info: *const c_void) -> i32;
}

const CURRENT_USER: u32 = 1 << 16;
const LOCAL_MACHINE: u32 = 2 << 16;
const CRYPT_E_NOT_FOUND: u32 = 0x80092004;

struct Store(*mut c_void);

impl Store {
    fn open(location: u32, name: &CStr) -> io::Result<Self> {
        // CERT_STORE_PROV_SYSTEM_A takes a NUL-terminated ANSI store name.
        // OPEN_EXISTING and READONLY keep enumeration free of registry writes.
        let handle =
            unsafe { CertOpenStore(9 as _, 0, 0, location | 0xc000, name.as_ptr().cast()) };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    fn disallowed(location: u32) -> Result<Option<Self>, i64> {
        match Self::open(location, c"Disallowed") {
            Ok(store) => Ok(Some(store)),
            Err(error)
                if matches!(
                    error.raw_os_error().map(|n| n as u32),
                    Some(2 | 3 | CRYPT_E_NOT_FOUND)
                ) =>
            {
                Ok(None)
            }
            Err(_) => Err(NO_ROOTS),
        }
    }

    fn contains(&self, cert: &Certificate) -> Result<bool, i64> {
        // CERT_FIND_EXISTING returns a new reference to a matching certificate.
        let found = unsafe {
            CertFindCertificateInStore(
                self.0,
                1,
                0,
                13 << 16,
                ptr::from_ref(cert).cast(),
                ptr::null(),
            )
        };
        if !found.is_null() {
            unsafe { CertFreeCertificateContext(found) };
            return Ok(true);
        }
        if io::Error::last_os_error().raw_os_error().map(|n| n as u32) == Some(CRYPT_E_NOT_FOUND) {
            Ok(false)
        } else {
            Err(NO_ROOTS)
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}

struct Cursor(*const Certificate);
impl Drop for Cursor {
    fn drop(&mut self) {
        unsafe { CertFreeCertificateContext(self.0) };
    }
}

pub(super) fn load() -> Result<RootCertStore, i64> {
    let roots = Store::open(CURRENT_USER, c"ROOT").map_err(|_| NO_ROOTS)?;
    let blocked = [
        Store::disallowed(CURRENT_USER)?,
        Store::disallowed(LOCAL_MACHINE)?,
    ];
    snapshot(&roots, &blocked)
}

const SERVER_AUTH: &CStr = c"1.3.6.1.5.5.7.3.1";
const CLIENT_AUTH: &CStr = c"1.3.6.1.5.5.7.3.2";

fn allows_tls_peers(cert: *const Certificate) -> bool {
    let mut count = 0;
    let mut bytes = 0;
    if unsafe { CertGetValidUsages(1, &cert, &mut count, ptr::null_mut(), &mut bytes) } == 0 {
        return false;
    }
    if count == -1 {
        return true;
    }
    if count < 2 || bytes == 0 {
        return false;
    }
    // Crypt32 writes an aligned pointer array followed by its NUL-terminated OIDs.
    let mut buffer = vec![ptr::null_mut(); (bytes as usize).div_ceil(size_of::<*mut c_char>())];
    if unsafe { CertGetValidUsages(1, &cert, &mut count, buffer.as_mut_ptr(), &mut bytes) } == 0 {
        return false;
    }
    let Some(oids) = buffer.get(..count as usize) else {
        return false;
    };
    // A snapshot can verify either kind of TLS peer, so both usages are required.
    let permits = |usage: &CStr| {
        oids.iter()
            .any(|&oid| !oid.is_null() && unsafe { CStr::from_ptr(oid) } == usage)
    };
    permits(SERVER_AUTH) && permits(CLIENT_AUTH)
}

fn snapshot(roots: &Store, blocked: &[Option<Store>]) -> Result<RootCertStore, i64> {
    let mut store = RootCertStore::empty();
    let mut cursor = Cursor(ptr::null());
    loop {
        // Enumeration consumes the previous reference even on EOF or error.
        cursor.0 = unsafe { CertEnumCertificatesInStore(roots.0, cursor.0) };
        let Some(cert) = (unsafe { cursor.0.as_ref() }) else {
            return match io::Error::last_os_error().raw_os_error().map(|n| n as u32) {
                Some(CRYPT_E_NOT_FOUND) => Ok(store),
                _ => Err(NO_ROOTS),
            };
        };
        if !allows_tls_peers(cursor.0)
            || unsafe { CertVerifyTimeValidity(ptr::null(), cert.info) } != 0
        {
            continue;
        }
        let mut denied = false;
        for list in blocked.iter().flatten() {
            denied |= list.contains(cert)?;
        }
        if !denied && !cert.encoded.is_null() && cert.length != 0 {
            // The context owns DER until the next iteration. add() copies the anchor.
            let der = unsafe { slice::from_raw_parts(cert.encoded, cert.length as usize) };
            let _ = store.add(CertificateDer::from(der));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::pem::PemObject;

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CertAddEncodedCertificateToStore(
            store: *mut c_void,
            encoding: u32,
            der: *const u8,
            len: u32,
            disposition: u32,
            cert: *mut *const Certificate,
        ) -> i32;
    }

    fn memory_store(fixtures: &[&[u8]]) -> Store {
        // CERT_STORE_PROV_MEMORY, CERT_STORE_CREATE_NEW_FLAG. Isolated stores
        // exercise real Crypt32 policy without altering the machine's trust.
        let handle = unsafe { CertOpenStore(2 as _, 0, 0, 0x2000, ptr::null()) };
        assert!(!handle.is_null());
        let store = Store(handle);
        for fixture in fixtures {
            let der = CertificateDer::from_pem_slice(fixture).unwrap();
            assert_ne!(
                unsafe {
                    CertAddEncodedCertificateToStore(
                        store.0,
                        1,
                        der.as_ptr(),
                        der.len() as u32,
                        4,
                        ptr::null_mut(),
                    )
                },
                0
            );
        }
        store
    }

    #[repr(C)]
    struct EnhancedKeyUsage {
        count: u32,
        oids: *mut *mut c_char,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CertSetEnhancedKeyUsage(cert: *const Certificate, usage: *const EnhancedKeyUsage)
        -> i32;
    }

    #[test]
    fn windows_anchor_snapshot_requires_both_tls_usages() {
        let trusted = include_bytes!("../../../../tests/fixtures/tls/ca.pem");
        let roots = memory_store(&[trusted]);
        let cert = Cursor(unsafe { CertEnumCertificatesInStore(roots.0, ptr::null()) });
        assert!(!cert.0.is_null());
        for (purposes, accepted) in [
            (vec![CLIENT_AUTH, SERVER_AUTH], true),
            (vec![SERVER_AUTH], false),
            (vec![CLIENT_AUTH], false),
            (vec![SERVER_AUTH, c"1.3.6.1.5.5.7.3.3"], false),
            (vec![], false),
        ] {
            let mut oids: Vec<_> = purposes.iter().map(|oid| oid.as_ptr().cast_mut()).collect();
            let usage = EnhancedKeyUsage {
                count: oids.len() as u32,
                oids: oids.as_mut_ptr(),
            };
            assert_ne!(unsafe { CertSetEnhancedKeyUsage(cert.0, &usage) }, 0);
            assert_eq!(
                snapshot(&roots, &[]).unwrap().len(),
                usize::from(accepted),
                "{purposes:?}"
            );
        }
    }

    #[test]
    fn windows_anchor_snapshot_respects_trust_policy() {
        let trusted = include_bytes!("../../../../tests/fixtures/tls/ca.pem");
        let denied = include_bytes!("../../../../tests/fixtures/tls/other-ca.pem");
        let server_only = include_bytes!("../../../../tests/fixtures/tls/leaf.pem");
        let expired = include_bytes!("../../../../tests/fixtures/tls/expired.pem");
        let roots = memory_store(&[trusted, denied, server_only, expired]);
        let blocked = memory_store(&[denied]);
        let snapshot = snapshot(&roots, &[None, Some(blocked)]).unwrap();
        let mut expected = RootCertStore::empty();
        expected
            .add(CertificateDer::from_pem_slice(trusted).unwrap())
            .unwrap();
        assert_eq!(snapshot.roots, expected.roots);
    }
}

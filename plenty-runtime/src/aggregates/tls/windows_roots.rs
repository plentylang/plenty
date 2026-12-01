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
        let mut uses = 0;
        let mut size = 0;
        // A TrustRoots value can verify both servers and clients. Importing
        // a purpose-restricted anchor would discard its Windows store policy.
        if unsafe { CertGetValidUsages(1, &cursor.0, &mut uses, ptr::null_mut(), &mut size) } == 0
            || uses != -1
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

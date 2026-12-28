//! Only the runtime linked by `plenty profile` contains this allocator.
//! An allocator hook cannot allocate, unwind, or leave locks held when an
//! actor abandons a stack. Site records live for the process's lifetime.
use crate::{Position, Site, actor_heap::Router};
use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering::Relaxed};

#[derive(Default)]
struct Counts {
    site: AtomicPtr<Site>,
    allocations: AtomicU64,
    requested_bytes: AtomicU64,
    failures: AtomicU64,
    text_copies: AtomicU64,
    copied_bytes: AtomicU64,
}

impl Counts {
    const EMPTY: Self = Self {
        site: AtomicPtr::new(std::ptr::null_mut()),
        allocations: AtomicU64::new(0),
        requested_bytes: AtomicU64::new(0),
        failures: AtomicU64::new(0),
        text_copies: AtomicU64::new(0),
        copied_bytes: AtomicU64::new(0),
    };

    fn add(&self, counter: &AtomicU64, amount: u64) {
        if counter.fetch_add(amount, Relaxed) > u64::MAX - amount {
            OVERFLOW.store(true, Relaxed);
        }
    }
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static OVERFLOW: AtomicBool = AtomicBool::new(false);
static OTHER: Counts = Counts::EMPTY;
static SITES: [Counts; 65536] = [const { Counts::EMPTY }; 65536];

thread_local! {
    static SITE: Cell<*const Site> = const { Cell::new(std::ptr::null()) };
}

// Generated code brackets calls so a callback's position never leaks back
// into the enclosing runtime helper.
#[unsafe(no_mangle)]
extern "C" fn plenty_profile_swap(site: *const Site) -> *const Site {
    SITE.with(|slot| slot.replace(site))
}

fn counts() -> Option<&'static Counts> {
    if !ACTIVE.load(Relaxed) {
        return None;
    }
    let site = SITE.with(Cell::get).cast_mut();
    if site.is_null() {
        return Some(&OTHER);
    }
    // Linear probing. Slots are never removed, and every counter is static.
    // Two workers seeing a new site race only to claim the same empty slot.
    let first = site.addr() / size_of::<Site>();
    for probe in 0..SITES.len() {
        let row = &SITES[(first + probe) % SITES.len()];
        let key = row.site.load(Relaxed);
        if key == site
            || (key.is_null()
                && match row.site.compare_exchange(key, site, Relaxed, Relaxed) {
                    Ok(_) => true,
                    Err(winner) => winner == site,
                })
        {
            return Some(row);
        }
    }
    OVERFLOW.store(true, Relaxed);
    ACTIVE.store(false, Relaxed);
    None
}

pub(crate) fn text(bytes: usize) {
    if let Some(row) = counts() {
        row.add(&row.text_copies, 1);
        row.add(&row.copied_bytes, bytes as u64);
    }
}

pub(crate) fn allocation(pointer: *mut u8, size: usize) {
    if let Some(row) = counts() {
        if pointer.is_null() {
            row.add(&row.failures, 1);
        } else {
            row.add(&row.allocations, 1);
            row.add(&row.requested_bytes, size as u64);
        }
    }
}

#[global_allocator]
static ALLOCATOR: Profile = Profile;
struct Profile;

// SAFETY: identical pointer and layout contract to Router. Counter updates
// use only constant TLS and static atomics, even on a failed request.
unsafe impl GlobalAlloc for Profile {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { Router.alloc(layout) };
        allocation(p, layout.size());
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { Router.alloc_zeroed(layout) };
        allocation(p, layout.size());
        p
    }
    unsafe fn realloc(&self, p: *mut u8, old: Layout, size: usize) -> *mut u8 {
        let q = unsafe { Router.realloc(p, old, size) };
        allocation(q, size);
        q
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { Router.dealloc(p, layout) }
    }
}

pub(crate) fn start() {
    ACTIVE.store(true, Relaxed);
}

pub(crate) fn finish() -> io::Result<()> {
    ACTIVE.store(false, Relaxed);
    if OVERFLOW.load(Relaxed) {
        return Err(io::Error::other(
            "profile counter or site capacity exceeded",
        ));
    }
    let path = std::env::var_os("PLENTY_PROFILE_DATA")
        .ok_or_else(|| io::Error::other("missing profile path"))?;
    let mut out = io::BufWriter::new(std::fs::File::create_new(path)?);
    for row in std::iter::once(&OTHER).chain(&SITES) {
        let site = row.site.load(Relaxed);
        let location = if !site.is_null() {
            Position(site).to_string()
        } else if std::ptr::eq(row, &OTHER) {
            "<runtime>".to_owned()
        } else {
            continue;
        };
        // Private transport to the compiler. Length-prefix paths so even a
        // filename containing a newline has a single unambiguous encoding.
        out.write_all(&(location.len() as u64).to_le_bytes())?;
        out.write_all(location.as_bytes())?;
        for counter in [
            &row.allocations,
            &row.requested_bytes,
            &row.failures,
            &row.text_copies,
            &row.copied_bytes,
        ] {
            out.write_all(&counter.load(Relaxed).to_le_bytes())?;
        }
    }
    out.flush()
}

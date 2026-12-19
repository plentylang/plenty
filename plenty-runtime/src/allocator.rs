//! Retained, thread-safe allocator storage for B13 builtin-owner integration.
//!
//! Policies receive checked owned blocks, never arbitrary pointers. All provider
//! state comes from an explicit bootstrap allocator. The system root is static;
//! it bypasses ambient actor heaps. The compiler bridge is private.
use crate::memory::AllocError;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The compiler bridge must additionally certify state, callback effects
/// and destruction. Native callback scopes prohibit nonlocal trap recovery;
/// Send alone still cannot certify arbitrary compiled callbacks.
pub(crate) trait Provider: Send + 'static {
    fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError>;
    fn release(&mut self, block: Block);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CreateError {
    Allocation(AllocError),
    UnsupportedContext,
}

pub(crate) struct Rejected<P> {
    pub error: CreateError,
    pub provider: P,
}

#[derive(Clone, Copy)]
enum Policy {
    Provider {
        allocate: unsafe fn(NonNull<ProviderHeader>, Layout) -> Result<Block, AllocError>,
        release: unsafe fn(NonNull<ProviderHeader>, Block),
    },
    #[cfg(feature = "scoped-alloc-spike")]
    Scratch { bulk: bool },
}

#[repr(C)]
struct ProviderHeader {
    refs: AtomicUsize,
    policy: Policy,
    destroy: unsafe fn(NonNull<ProviderHeader>),
}
#[repr(C)]
struct State<P> {
    header: ProviderHeader,
    active_thread: AtomicUsize,
    provider: Mutex<P>,
    // This block contains this State. Final release moves it out before freeing.
    storage: ManuallyDrop<Block>,
}

/// None denotes the explicitly selected, allocation-free system root. It is
/// never substituted for an exhausted provider or an omitted allocator.
pub(crate) struct Allocator(Option<NonNull<ProviderHeader>>);

// SAFETY: only Send providers enter State; every callback has exclusive access
// under its mutex. Refcounts and final-state destruction synchronize ownership.
unsafe impl Send for Allocator {}
unsafe impl Sync for Allocator {}

fn retain(refs: &AtomicUsize) {
    if refs
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < isize::MAX as usize).then_some(n + 1)
        })
        .is_err()
    {
        crate::fail("allocator reference count overflow");
    }
}
fn final_release(refs: &AtomicUsize) -> bool {
    if refs.fetch_sub(1, Ordering::Release) != 1 {
        return false;
    }
    std::sync::atomic::fence(Ordering::Acquire);
    true
}
impl Clone for Allocator {
    fn clone(&self) -> Self {
        if let Some(header) = self.0 {
            // SAFETY: this handle owns a live reference.
            retain(unsafe { &header.as_ref().refs });
        }
        Self(self.0)
    }
}
impl Drop for Allocator {
    fn drop(&mut self) {
        if let Some(header) = self.0 {
            // SAFETY: the last reference exclusively owns state destruction.
            unsafe {
                if final_release(&header.as_ref().refs) {
                    (header.as_ref().destroy)(header);
                }
            }
        }
    }
}

static NEXT_THREAD: AtomicUsize = AtomicUsize::new(1);
thread_local! {
    static THREAD_ID: Cell<usize> = const { Cell::new(0) };
    static CALLBACK_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// Actor and arena recovery must not discard a provider's lock or moved owners.
/// This is thread-local, allocation-free, and remains active in nested callbacks.
pub(crate) fn callback_active() -> bool {
    CALLBACK_ACTIVE.with(Cell::get)
}
fn with_callback_scope<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CALLBACK_ACTIVE.with(|active| active.set(self.0));
        }
    }
    let _restore = Restore(CALLBACK_ACTIVE.with(|active| active.replace(true)));
    f()
}
fn callback<R>(f: impl FnOnce() -> R) -> R {
    // A callback may run while an outer managed-object drop queue is draining.
    // Its own managed cleanup must finish before its lock and fatal-trap scope
    // end, not be deferred into that outer queue. Preserve the outer queue on
    // both normal return and native unwinding, just as for Plenty user hooks.
    with_callback_scope(|| crate::memory::with_nested_drops(f))
}

fn thread_id() -> usize {
    THREAD_ID.with(|id| {
        if id.get() == 0 {
            // Never reuse IDs: TLS addresses can be reused by later threads,
            // and the pre-lock recursion check may observe an older marker.
            let next = NEXT_THREAD
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .unwrap_or_else(|_| crate::fail("allocator thread identity overflow"));
            id.set(next);
        }
        id.get()
    })
}
struct Access<'a, P> {
    guard: MutexGuard<'a, P>,
    active: &'a AtomicUsize,
}
impl<P> Drop for Access<'_, P> {
    fn drop(&mut self) {
        self.active.store(0, Ordering::Relaxed);
        // The mutex unlocks when guard is dropped, after the marker is cleared.
    }
}
fn access<P>(state: &State<P>) -> Access<'_, P> {
    let thread = thread_id();
    if state.active_thread.load(Ordering::Relaxed) == thread {
        crate::fail("reentrant allocator callback");
    }
    let guard = state.provider.lock().unwrap_or_else(|_| {
        crate::fail("poisoned allocator provider");
    });
    state.active_thread.store(thread, Ordering::Relaxed);
    Access {
        guard,
        active: &state.active_thread,
    }
}
unsafe fn allocate<P: Provider>(
    header: NonNull<ProviderHeader>,
    layout: Layout,
) -> Result<Block, AllocError> {
    // SAFETY: the vtable was installed for this exact State<P> allocation.
    let state = unsafe { header.cast::<State<P>>().as_ref() };
    access(state).guard.allocate(layout)
}
unsafe fn release<P: Provider>(header: NonNull<ProviderHeader>, block: Block) {
    // SAFETY: the retained allocator keeps State<P> alive across the callback.
    let state = unsafe { header.cast::<State<P>>().as_ref() };
    callback(|| access(state).guard.release(block));
}
#[cfg(test)]
unsafe fn destroy<P: Provider>(header: NonNull<ProviderHeader>) {
    let state = header.cast::<State<P>>().as_ptr();
    // SAFETY: no handles or callbacks remain. Move the owning block out first;
    // dropping the provider may release other blocks, but cannot free this state.
    callback(|| unsafe {
        let storage = ManuallyDrop::into_inner(ptr::read(ptr::addr_of!((*state).storage)));
        ptr::drop_in_place(ptr::addr_of_mut!((*state).provider));
        drop(storage);
    });
}

impl Allocator {
    /// The caller must contain the result in its selected row storage and
    /// skip dropping it for bulk scratch, even on an allocation failure.
    pub(crate) unsafe fn for_rows(&self) -> Self {
        #[cfg(feature = "scoped-alloc-spike")]
        if self.bulk() {
            return Self(self.0);
        }
        self.clone()
    }

    pub(crate) const fn system() -> Self {
        Self(None)
    }
    #[cfg(test)]
    pub(crate) fn new<P: Provider>(bootstrap: &Self, provider: P) -> Result<Self, Rejected<P>> {
        unsafe { Self::new_with_destroy(bootstrap, provider, destroy::<P>) }
    }
    /// `destroy` must finalize exactly State<P> and release its storage last.
    unsafe fn new_with_destroy<P: Provider>(
        bootstrap: &Self,
        provider: P,
        destroy: unsafe fn(NonNull<ProviderHeader>),
    ) -> Result<Self, Rejected<P>> {
        // Reject before bootstrap allocation or ownership transfer. Thread-safe
        // state alone does not establish survival across heap abandonment.
        if !crate::actor_heap::allocator_registration_allowed() {
            return Err(Rejected {
                error: CreateError::UnsupportedContext,
                provider,
            });
        }
        let mut storage = match bootstrap.allocate(Layout::new::<State<P>>()) {
            Ok(block) => block,
            Err(error) => {
                return Err(Rejected {
                    error: CreateError::Allocation(error),
                    provider,
                });
            }
        };
        // SAFETY: allocate validated the complete State<P> layout. This state
        // owns storage until its final reference; no safe byte view escapes.
        let state = unsafe { storage.as_mut_ptr().cast::<State<P>>() };
        unsafe {
            state.write(State {
                header: ProviderHeader {
                    refs: AtomicUsize::new(1),
                    policy: Policy::Provider {
                        allocate: allocate::<P>,
                        release: release::<P>,
                    },
                    destroy,
                },
                active_thread: AtomicUsize::new(0),
                provider: Mutex::new(provider),
                storage: ManuallyDrop::new(storage),
            });
            Ok(Self(Some(NonNull::new_unchecked(state.cast()))))
        }
    }
    /// Validate the provider request, including the retained backing header.
    pub(crate) fn backing_layout(layout: Layout) -> Result<(Layout, usize), AllocError> {
        let (whole, offset) = Layout::new::<Backing>()
            .extend(layout)
            .map_err(|_| AllocError::CapacityOverflow)?;
        Ok((whole.pad_to_align(), offset))
    }
    pub(crate) fn allocate(&self, layout: Layout) -> Result<Block, AllocError> {
        self.reserve::<true>(layout)
    }

    /// # Safety
    /// Keep the block private to its writer. Bytes can be uninitialized or
    /// left over from an earlier use. Never call Block::bytes or bytes_mut.
    /// Use raw writes or MaybeUninit, then expose only initialized values.
    pub(crate) unsafe fn for_overwrite(&self, layout: Layout) -> Result<Block, AllocError> {
        self.reserve::<false>(layout)
    }

    fn reserve<const ZERO: bool>(&self, layout: Layout) -> Result<Block, AllocError> {
        let provider = if let Some(header) = self.0 {
            // SAFETY: this live handle retains the header and its policy.
            match unsafe { header.as_ref().policy } {
                Policy::Provider { allocate, .. } => Some((header, allocate)),
                #[cfg(feature = "scoped-alloc-spike")]
                Policy::Scratch { bulk } => {
                    return unsafe { scratch::carve(header, layout, bulk, ZERO) };
                }
            }
        } else {
            None
        };
        let (whole, offset) = Self::backing_layout(layout)?;
        let (base, source) = match provider {
            None => {
                // Explicit system selection, not Rust's ambient global router.
                // SAFETY: even an empty payload has a nonzero backing header.
                let allocate = || unsafe {
                    if ZERO {
                        System.alloc_zeroed(whole)
                    } else {
                        System.alloc(whole)
                    }
                };
                #[cfg(feature = "allocation-checks")]
                let base = crate::accounting::system_alloc(whole, allocate);
                #[cfg(not(feature = "allocation-checks"))]
                let base = allocate();
                let base = NonNull::new(base).ok_or(AllocError::OutOfMemory)?;
                (base, Source::System(whole))
            }
            Some((header, allocate)) => callback(|| {
                // Include validation: an invalid returned block must not escape
                // through actor recovery after the callback unlocks its mutex.
                // SAFETY: our live count keeps the matching vtable/state alive.
                let mut block = unsafe { allocate(header, whole)? };
                if block.len < whole.size() || block.alignment() < whole.align() {
                    crate::fail("allocator provider returned insufficient extent or alignment");
                }
                // A cached block can contain the provider's own bookkeeping.
                // Typed writers initialize what they publish. Drop clears the
                // entire grant before returning it to the provider either way.
                if ZERO {
                    block.bytes_mut().fill(0);
                }
                // SAFETY: exclusive owned block, validated layout, no views.
                let base = unsafe { NonNull::new_unchecked(block.as_mut_ptr()) };
                Ok((
                    base,
                    Source::Provider {
                        allocator: self.clone(),
                        block,
                    },
                ))
            })?,
        };
        let backing = base.cast::<Backing>();
        // SAFETY: whole contains the aligned Backing followed by the requested
        // range. Only allocate promises initialized bytes. Source owns the grant.
        unsafe {
            backing.as_ptr().write(Backing {
                refs: AtomicUsize::new(1),
                source,
            });
            Ok(Block {
                backing: Lease::Retained(backing),
                data: NonNull::new_unchecked(base.as_ptr().add(offset)),
                len: layout.size(),
            })
        }
    }
}

enum Source {
    System(Layout),
    Provider { allocator: Allocator, block: Block },
}
struct Backing {
    refs: AtomicUsize,
    source: Source,
}

// A private scratch range can borrow the scope's backing. Ordinary blocks,
// including every public ByteBlock, own a count even after a split.
#[derive(Clone, Copy)]
enum Lease {
    Retained(NonNull<Backing>),
    #[cfg(feature = "scoped-alloc-spike")]
    Scoped,
}

impl Lease {
    fn owner(self) -> Option<NonNull<Backing>> {
        match self {
            Self::Retained(ptr) => Some(ptr),
            #[cfg(feature = "scoped-alloc-spike")]
            Self::Scoped => None,
        }
    }

    fn split(self) -> Self {
        if let Some(ptr) = self.owner() {
            // SAFETY: the source block holds a count until the split finishes.
            unsafe { retain(&ptr.as_ref().refs) };
        }
        self
    }
}

/// Affine storage. Public blocks contain initialized bytes and split into
/// disjoint ranges with a common owner. A private block from for_overwrite
/// must follow its initialization contract until it is released.
pub(crate) struct Block {
    backing: Lease,
    data: NonNull<u8>,
    len: usize,
}
// SAFETY: ranges are disjoint, shared byte access is read-only, and backing
// ownership is atomic. All retained provider state is serialized and Send.
unsafe impl Send for Block {}
unsafe impl Sync for Block {}
impl Block {
    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: this range is initialized and retained for the borrow.
        unsafe { std::slice::from_raw_parts(self.data.as_ptr(), self.len) }
    }
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: exclusive borrow of an affine, disjoint range.
        unsafe { std::slice::from_raw_parts_mut(self.data.as_ptr(), self.len) }
    }
    pub(crate) fn alignment(&self) -> usize {
        1usize << self.data.as_ptr().addr().trailing_zeros()
    }
    pub(crate) fn split_off(&mut self, at: usize) -> Self {
        assert!(at <= self.len, "Block.split_off: at");
        // SAFETY: both resulting ranges lie inside the retained allocation.
        unsafe {
            let result = Self {
                backing: self.backing.split(),
                data: NonNull::new_unchecked(self.data.as_ptr().add(at)),
                len: self.len - at,
            };
            self.len = at;
            result
        }
    }
    /// Trusted typed consumers must keep all byte views private while values
    /// are initialized here, and destroy those values before dropping the block.
    pub(crate) unsafe fn as_mut_ptr(&mut self) -> *mut u8 {
        self.data.as_ptr()
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        let Some(backing) = self.backing.owner() else {
            return;
        };
        // SAFETY: the final range owns the backing. Move Source out before any
        // clearing/freeing; it may contain the block that physically holds it.
        unsafe {
            // Most blocks have never been split. Only a live range can
            // split again, so a sole owner can skip the locked decrement.
            // Acquire observes any earlier releases by other ranges.
            let refs = &backing.as_ref().refs;
            if refs.load(Ordering::Acquire) != 1 && !final_release(refs) {
                return;
            }
            let source = ptr::read(ptr::addr_of!((*backing.as_ptr()).source));
            match source {
                Source::System(layout) => {
                    #[cfg(feature = "allocation-checks")]
                    crate::accounting::system_dealloc(backing.as_ptr().cast(), layout);
                    #[cfg(not(feature = "allocation-checks"))]
                    System.dealloc(backing.as_ptr().cast(), layout);
                }
                Source::Provider {
                    allocator,
                    mut block,
                } => {
                    // Typed padding can have become uninitialized. Clear the
                    // entire range before any safe provider byte inspection.
                    ptr::write_bytes(block.as_mut_ptr(), 0, block.len);
                    let header = allocator.0.expect("provider source");
                    match header.as_ref().policy {
                        Policy::Provider { release, .. } => release(header, block),
                        #[cfg(feature = "scoped-alloc-spike")]
                        Policy::Scratch { .. } => unreachable!("scratch carves ranges directly"),
                    }
                    // Keep allocator alive until its callback has returned.
                }
            }
        }
    }
}

pub(crate) mod bindings;
pub(crate) mod bytes;
pub(crate) mod compiled;
#[cfg(feature = "scoped-alloc-spike")]
mod scratch;

#[cfg(test)]
mod managed_tests;
#[cfg(test)]
mod tests;

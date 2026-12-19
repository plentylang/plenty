//! Private scratch storage. The registration, cursor and all allocations
//! occupy one private parent block. A grant is a disjoint range, like a split
//! ByteBlock. There is no provider to call when a range is retired.
use super::*;

const ALIGN: usize = 64;

#[repr(C)]
struct Region {
    header: ProviderHeader,
    end: AtomicUsize,
    storage: ManuallyDrop<Block>,
}
const _: () = assert!(size_of::<Region>() <= ALIGN);

impl Allocator {
    /// Only the hidden workspace may survive between batches. All ranges,
    /// including retained splits, must be dead. A bulk batch has the same
    /// obligations as a fresh bulk scratch scope.
    pub(super) unsafe fn restart(&self, bulk: bool) {
        let header = self.0.expect("private scratch space");
        // SAFETY: user code cannot select or borrow the workspace itself.
        // The preceding batch has finished all lexical cleanup.
        unsafe {
            assert!(matches!(header.as_ref().policy, Policy::Scratch { .. }));
            assert_eq!(header.as_ref().refs.load(Ordering::Acquire), 1);
            let region = &mut *header.cast::<Region>().as_ptr();
            // Older batches may have reached beyond the last batch's cursor.
            // Zero only grants that require it, across the entire workspace.
            *region.end.get_mut() = region.storage.len;
            region.header.policy = Policy::Scratch { bulk };
        }
    }

    #[inline]
    fn bulk_region(&self) -> Option<&Region> {
        let header = self.0?;
        // SAFETY: the live handle retains the policy through this batch.
        // Only a scratch header is the prefix of a Region.
        unsafe {
            match header.as_ref().policy {
                Policy::Scratch { bulk: true } => Some(header.cast::<Region>().as_ref()),
                _ => None,
            }
        }
    }

    pub(crate) fn bulk(&self) -> bool {
        self.bulk_region().is_some()
    }

    /// A typed object in a bulk batch has no individual backing to release.
    /// Return its uninitialized range directly, with no transient Block.
    #[inline]
    pub(crate) fn bulk_object(&self, layout: Layout) -> Option<Result<NonNull<u8>, AllocError>> {
        self.bulk_region()
            .map(|region| reserve(region, layout, true))
    }

    /// With bulk cleanup the caller must keep the original handle alive until
    /// all uses of the region end. Only self-contained data with no required
    /// destruction may be placed in its borrowed ranges. The compiler must
    /// also exclude concurrent use of this private cursor for the whole batch.
    pub(super) unsafe fn scratch(parent: &Self, size: i64, bulk: bool) -> Result<Self, AllocError> {
        assert!(!parent.bulk(), "nested scratch requires a retained parent");
        let size = usize::try_from(size).map_err(|_| AllocError::CapacityOverflow)?;
        let total = size
            .checked_add(ALIGN)
            .ok_or(AllocError::CapacityOverflow)?;
        let layout =
            Layout::from_size_align(total, ALIGN).map_err(|_| AllocError::CapacityOverflow)?;
        // SAFETY: the prefix is initialized below. Fresh and reused ranges
        // follow the same rule. Carve clears byte grants and private typed
        // writers initialize their own values before exposing them.
        let mut storage = unsafe { parent.for_overwrite(layout)? };
        // SAFETY: the aligned prefix is reserved even for a zero-byte arena.
        // Its final handle moves storage out before returning the prefix.
        unsafe {
            let ptr = storage.as_mut_ptr().cast::<Region>();
            ptr.write(Region {
                header: ProviderHeader {
                    refs: AtomicUsize::new(1),
                    policy: Policy::Scratch { bulk },
                    destroy,
                },
                end: AtomicUsize::new(total),
                storage: ManuallyDrop::new(storage),
            });
            Ok(Self(Some(NonNull::new_unchecked(ptr.cast()))))
        }
    }
}

#[inline]
fn reserve(region: &Region, layout: Layout, bulk: bool) -> Result<NonNull<u8>, AllocError> {
    if layout.align() > ALIGN {
        return Err(AllocError::OutOfMemory);
    }
    let start = |end: usize| {
        let next = end.checked_sub(layout.size())? & !(layout.align() - 1);
        (next >= ALIGN).then_some(next)
    };
    let offset = if bulk {
        // The compiler certifies a closed synchronous call tree. No thread,
        // task or callback can reserve another range between these operations.
        let next = start(region.end.load(Ordering::Relaxed)).ok_or(AllocError::OutOfMemory)?;
        region.end.store(next, Ordering::Relaxed);
        next
    } else {
        let end = region
            .end
            .try_update(Ordering::Relaxed, Ordering::Relaxed, start)
            .map_err(|_| AllocError::OutOfMemory)?;
        start(end).unwrap()
    };
    // SAFETY: reservations partition the suffix within each batch.
    Ok(unsafe { region.storage.data.add(offset) })
}

pub(super) unsafe fn carve(
    header: NonNull<ProviderHeader>,
    layout: Layout,
    bulk: bool,
    zero: bool,
) -> Result<Block, AllocError> {
    // SAFETY: the Scratch policy identifies Region. Its retained handle
    // keeps the entire backing live during reservation.
    let region = unsafe { header.cast::<Region>().as_ref() };
    let data = reserve(region, layout, bulk)?;
    // SAFETY: the caller owns this disjoint range until release.
    // No access goes through a shared byte slice.
    unsafe {
        let backing = if bulk {
            // The private owner outlives all of these disjoint ranges. They
            // have no individual claim on the backing, even on failure.
            Lease::Scoped
        } else {
            region.storage.backing.split()
        };
        if zero {
            data.as_ptr().write_bytes(0, layout.size());
        }
        Ok(Block {
            backing,
            data,
            len: layout.size(),
        })
    }
}

unsafe fn destroy(header: NonNull<ProviderHeader>) {
    // SAFETY: only the last handle can take storage. Outstanding ranges
    // retain the backing independently of the cursor and handle.
    unsafe {
        let region = header.cast::<Region>().as_ptr();
        drop(ManuallyDrop::take(&mut (*region).storage));
    }
}

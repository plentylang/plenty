//! Private scratch storage. The registration, cursor and all allocations
//! occupy one zeroed parent block. A grant is a disjoint range, like a split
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
    pub(crate) fn bulk(&self) -> bool {
        self.0.is_some_and(|header| {
            // SAFETY: live handles retain the immutable policy.
            matches!(
                unsafe { header.as_ref().policy },
                Policy::Scratch { bulk: true }
            )
        })
    }

    /// With bulk cleanup the caller must keep the original handle alive until
    /// all uses of the region end. Only self-contained data with no required
    /// destruction may be placed in its borrowed ranges.
    pub(super) unsafe fn scratch(parent: &Self, size: i64, bulk: bool) -> Result<Self, AllocError> {
        assert!(!parent.bulk(), "nested scratch requires a retained parent");
        let size = usize::try_from(size).map_err(|_| AllocError::CapacityOverflow)?;
        let total = size
            .checked_add(ALIGN)
            .ok_or(AllocError::CapacityOverflow)?;
        let layout =
            Layout::from_size_align(total, ALIGN).map_err(|_| AllocError::CapacityOverflow)?;
        let mut storage = parent.allocate(layout)?;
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

pub(super) unsafe fn carve(
    header: NonNull<ProviderHeader>,
    layout: Layout,
    bulk: bool,
) -> Result<Block, AllocError> {
    if layout.align() > ALIGN {
        return Err(AllocError::OutOfMemory);
    }
    // SAFETY: the Scratch policy identifies Region. Its retained handle
    // keeps the entire backing live during reservation.
    let region = unsafe { header.cast::<Region>().as_ref() };
    let start = |end: usize| {
        let next = end.checked_sub(layout.size())? & !(layout.align() - 1);
        (next >= ALIGN).then_some(next)
    };
    let end = region
        .end
        .try_update(Ordering::Relaxed, Ordering::Relaxed, start)
        .map_err(|_| AllocError::OutOfMemory)?;
    let offset = start(end).unwrap();
    // SAFETY: a successful reservation partitions the never-reused suffix
    // of the original zeroed block. No access goes through a shared byte slice.
    unsafe {
        let backing = if bulk {
            // The private owner outlives all of these disjoint ranges. They
            // have no individual claim on the backing, even on failure.
            Lease::Scoped
        } else {
            region.storage.backing.split()
        };
        Ok(Block {
            backing,
            data: region.storage.data.add(offset),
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

//! Pure conversions with IoError results. Borrow packed list rows instead
//! of constructing an intermediate system Vec for each operand.
use super::{Collection, CopyDestination, Type, bytes, filesystem, text_views, wrap};
use crate::allocator::Allocator;
use crate::collection_opcodes::*;
use crate::{memory::AllocError, strings, text_io::Error};

fn display(bytes: &[u8], allocator: &Allocator) -> Result<u128, Error> {
    if bytes.len() > isize::MAX as usize / 4 {
        return Err(AllocError::CapacityOverflow.into());
    }
    let escaped = filesystem::display_bytes(bytes);
    let len = escaped.clone().count() as u64;
    // SAFETY: the same deterministic iterator measures and fills the
    // complete result. Each escaped byte is one ASCII scalar.
    let text = unsafe {
        strings::try_fill_utf8(Some(allocator), len, len, |out| {
            for (slot, byte) in out.iter_mut().zip(escaped) {
                slot.write(byte);
            }
            Ok::<_, Error>(())
        })??
    };
    Ok(text as u128)
}

#[inline(always)]
pub(super) unsafe fn call(
    op: i64,
    source: u128,
    arg: u128,
    ty: &'static Type,
    allocator: &Allocator,
) -> Result<u128, Error> {
    let dest = CopyDestination::Selected(allocator);
    // SAFETY: codegen passes the checked operands in their original order
    // and the success payload descriptor. Shared loans outlive the call.
    unsafe {
        if op == ALLOCATOR_ENCODE_UTF8 {
            return bytes::copy_in(&[text_views::bytes(source)], ty, dest);
        }
        let input = (*(source as *const Collection)).entries.byte_rows();
        match op {
            ALLOCATOR_DECODE_UTF8 => {
                let text = std::str::from_utf8(input).map_err(|_| Error::InvalidUtf8)?;
                Ok(strings::try_new_in(text, allocator)? as u128)
            }
            ALLOCATOR_PATH_DISPLAY => display(input, allocator),
            #[cfg(all(
                any(windows, target_os = "linux", target_os = "macos"),
                target_pointer_width = "64"
            ))]
            ALLOCATOR_PATH_LEXICAL => match filesystem::path_part(input, arg != 0)? {
                None => Ok(0),
                Some(part) => Ok(wrap(
                    bytes::copy_in(&[part], ty.variants[1].fields[0], dest)?,
                    1,
                )),
            },
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64"
            ))]
            ALLOCATOR_PATH_JOIN => {
                let child = (*(arg as *const Collection)).entries.byte_rows();
                bytes::copy_in(&filesystem::posix::join_parts(input, child), ty, dest)
            }
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                target_pointer_width = "64"
            ))]
            ALLOCATOR_PATH_COMPONENTS => filesystem::posix::components(input, ty, dest),
            _ => unreachable!("checked conversion"),
        }
    }
}

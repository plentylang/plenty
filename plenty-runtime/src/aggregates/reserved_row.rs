//! The generated decoder is the only producer of the reserved-row protocol.
use super::*;

/// # Safety
/// The compiler holds an exclusive list loan across the sequence. After
/// reserving one slot it begins, writes each successful field once in any
/// order, then publishes or aborts using the exact set of initialized fields.
/// No other list mutation may interleave. A put transfers its owned value.
pub(super) unsafe fn stage(list: &mut Collection, mode: i64, value: u128) {
    unsafe {
        if mode == ROW_BEGIN {
            list.entries.begin_reserved();
            return;
        }
        let ty = (*list.ty).key();
        let slot = list.entries.reserved_address();
        let wrapper = ty.wrapper.is_some();
        let record = (!wrapper).then(|| {
            ty.record(slot.add(1) as u128)
                .expect("reserved class record")
        });
        let fields = record.map_or(1, |r| r.len());
        match mode {
            ROW_PUBLISH => {
                assert_eq!(value, (1u128 << fields) - 1, "incomplete reserved row");
                if record.is_some() {
                    slot.write(slot.add(1) as u128);
                }
                list.entries.publish_reserved();
            }
            ROW_ABORT => {
                if let Some(record) = record {
                    for (i, (field, t)) in record.slots().enumerate() {
                        if value & (1u128 << i) != 0 {
                            release(field.read(), t);
                        }
                    }
                } else if value != 0 && crate::entries::scalar_bytes(ty).is_none() {
                    release(slot.read(), ty);
                }
            }
            i => {
                if let Some(record) = record {
                    let (field, t) = record.slots().nth(i as usize).expect("reserved field");
                    assert!(!field.flat);
                    if field.scalar.is_some() {
                        field.write(value, t);
                    } else {
                        ranges::store(field.at, value, t);
                    }
                } else {
                    assert_eq!(i, 0);
                    if crate::entries::scalar_bytes(ty).is_some() {
                        crate::entries::write_scalar(slot.cast(), value, ty);
                    } else {
                        ranges::store(slot, value, ty);
                    }
                }
            }
        }
    }
}

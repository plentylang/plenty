use super::*;
use crate::aggregates::{Type, Variant, release};
use crate::allocator::{Block, Provider};
use crate::entries::Entries;
use std::alloc::Layout;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

static INTEGER: Type = Type {
    kind: b'4',
    affine: false,
    reflexive: true,
    inline_range: false,
    inline_bytes: 0,
    key: None,
    value: None,
    name: "",
    variants: &[],
    drop: None,
    wrapper: None,
    plan: None,
    redacted: false,
    transparent: false,
    keyed: 0,
    decimal_key: false,
    debug: None,
    display: None,
    selected_debug: None,
    compare: None,
    replaces_equality: false,
    ownerless: false,
    quantity: None,
    finite: None,
    destroy: None,
    array: None,
};

static TEXT: Type = Type {
    kind: b's',
    ..INTEGER
};
static BYTES: Type = Type {
    kind: b'U',
    ..INTEGER
};
static ROW_TYPE: Type = Type {
    kind: b'C',
    inline_bytes: 32,
    affine: true,
    variants: &[
        Variant {
            name: "photo",
            fields: &[&BYTES],
        },
        Variant {
            name: "name",
            fields: &[&TEXT],
        },
    ],
    ..INTEGER
};

#[derive(Default)]
struct Counts {
    refuse: AtomicBool,
    releases: AtomicUsize,
}
struct Pool(Arc<Counts>);
impl Provider for Pool {
    fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
        if self.0.refuse.swap(false, SeqCst) {
            return Err(AllocError::OutOfMemory);
        }
        Allocator::system().allocate(layout)
    }
    fn release(&mut self, block: Block) {
        self.0.releases.fetch_add(1, SeqCst);
        drop(block);
    }
}

// Exercise the native field operations before connecting the derived decoder.
// SQL column order is the reverse of declaration order. The initialized
// field at the point of refusal is field 1, not the first field of the row.
#[test]
fn sqlite_reserved_row_rolls_back_text_on_blob_refusal_then_retries() {
    let counts = Arc::new(Counts::default());
    let pool = Allocator::new(&Allocator::system(), Pool(counts.clone()))
        .unwrap_or_else(|_| panic!("bootstrap"));
    let mut rows = Entries::new_in(&ROW_TYPE, &pool).unwrap();
    drop(pool);
    rows.try_reserve(7).unwrap();
    // SAFETY: private in-memory connection and live statement. The list's
    // exclusive initialization closure owns each field until rollback or
    // publication. No SQLite pointer is retained by a field.
    unsafe {
        let mut db = ptr::null_mut();
        assert_eq!(
            sqlite3_open_v2(
                c":memory:".as_ptr(),
                &mut db,
                6 | OPEN_FULLMUTEX,
                ptr::null()
            ),
            OK
        );
        let (stmt, _) = compile(db, b"WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<7) SELECT 'long text ' || i, CAST(i AS BLOB) FROM n").unwrap().unwrap();
        for n in 1..=7 {
            assert_eq!(step(stmt), i64::from(ROW));
            let read = |rows: &mut Entries, refuse| {
                rows.init_reserved_row(|row, pool| {
                    let payload = row.cast::<u128>().add(1);
                    let record = ROW_TYPE.record(payload as u128).unwrap();
                    let order = [1, 0];
                    let places = order.map(|i| record.slots().nth(i).unwrap());
                    record.try_initialize(places.into_iter(), |field, ty| {
                        let value = if ty.kind == b's' {
                            column_text_in(stmt, TextSource::Value(0), pool).unwrap() as u128
                        } else {
                            counts.refuse.store(refuse, SeqCst);
                            column_blob_in(stmt, 1, pool)?
                        };
                        field.write(value, ty);
                        Ok(())
                    })?;
                    row.cast::<u128>().write(payload as u128);
                    Ok(())
                })
            };
            if n == 6 {
                let before = counts.releases.load(SeqCst);
                assert_eq!(read(&mut rows, true), Err(AllocError::OutOfMemory));
                assert_eq!(rows.len(), 5);
                assert_eq!(counts.releases.load(SeqCst), before + 1);
            }
            read(&mut rows, false).unwrap();
            assert_eq!(rows.len(), n);
        }
        assert_eq!(step(stmt), i64::from(DONE));
        assert_eq!(sqlite3_finalize(stmt), OK);
        assert_eq!(sqlite3_close(db), OK);
        for (i, row) in rows.drain().enumerate() {
            let record = ROW_TYPE.record(row.key).unwrap();
            let mut fields = record.slots();
            let blob = fields.next().unwrap().0.read() as *const Storage;
            let name = fields.next().unwrap().0.read() as *const strings::Text;
            assert_eq!(strings::utf8(&name), format!("long text {}", i + 1));
            assert_eq!((*blob).as_slice(), (i + 1).to_string().as_bytes());
            release(row.key, &ROW_TYPE);
        }
    }
}

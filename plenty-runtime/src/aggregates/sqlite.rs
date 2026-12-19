//! Native back end of `std.db.sqlite`: the vendored SQLite amalgamation,
//! compiled by the build script and bundled into the runtime archive.
//!
//! The private `__sqlite_handle` type uses ordinary reference counting.
//! Connections, statements and transactions have the layout of empty
//! byte storage followed by their native fields. Each operation checks
//! the destructor to distinguish the three. Statements and transactions
//! keep their connection alive and prevent closing it.
//!
//! SQLite is built thread-safe and every connection is opened in serialized
//! mode, so a handle moved to a worker thread stays safe to use. A failing
//! call's message is copied, under the connection's mutex, into a buffer of
//! the calling thread, where `std.db.sqlite` reads it.
//!
//! Values are copied out; no pointer into SQLite's row buffers crosses the
//! ABI, so a later step or reset cannot invalidate anything Plenty holds.
use super::byte_storage::{self, Storage, result};
use super::wrap;
mod row_payload;
use crate::allocator::{Allocator, Block};
use crate::memory::{self, AllocError, Header, plenty_release, plenty_retain};
use crate::strings;
use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[cfg(test)]
mod row_tests;

type Db = c_void;
type Stmt = c_void;

unsafe extern "C" {
    fn sqlite3_open_v2(
        name: *const c_char,
        db: *mut *mut Db,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut Db) -> c_int;
    fn sqlite3_close_v2(db: *mut Db) -> c_int;
    fn sqlite3_errmsg(db: *mut Db) -> *const c_char;
    fn sqlite3_errstr(code: c_int) -> *const c_char;
    fn sqlite3_db_mutex(db: *mut Db) -> *mut c_void;
    fn sqlite3_mutex_enter(mutex: *mut c_void);
    fn sqlite3_mutex_leave(mutex: *mut c_void);
    fn sqlite3_limit(db: *mut Db, id: c_int, value: c_int) -> c_int;
    fn sqlite3_busy_timeout(db: *mut Db, ms: c_int) -> c_int;
    fn sqlite3_db_config(db: *mut Db, option: c_int, ...) -> c_int;
    fn sqlite3_load_extension(
        db: *mut Db,
        path: *const c_char,
        entry: *const c_char,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_free(pointer: *mut c_void);
    fn sqlite3_changes64(db: *mut Db) -> i64;
    fn sqlite3_last_insert_rowid(db: *mut Db) -> i64;
    fn sqlite3_get_autocommit(db: *mut Db) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut Db,
        sql: *const c_char,
        bytes: c_int,
        stmt: *mut *mut Stmt,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: *mut Stmt) -> c_int;
    fn sqlite3_step(stmt: *mut Stmt) -> c_int;
    fn sqlite3_reset(stmt: *mut Stmt) -> c_int;
    fn sqlite3_clear_bindings(stmt: *mut Stmt) -> c_int;
    fn sqlite3_db_handle(stmt: *mut Stmt) -> *mut Db;
    fn sqlite3_bind_parameter_count(stmt: *mut Stmt) -> c_int;
    fn sqlite3_bind_parameter_index(stmt: *mut Stmt, name: *const c_char) -> c_int;
    fn sqlite3_bind_null(stmt: *mut Stmt, index: c_int) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut Stmt, index: c_int, value: i64) -> c_int;
    fn sqlite3_bind_double(stmt: *mut Stmt, index: c_int, value: f64) -> c_int;
    fn sqlite3_bind_text64(
        stmt: *mut Stmt,
        index: c_int,
        text: *const c_char,
        bytes: u64,
        destructor: isize,
        encoding: u8,
    ) -> c_int;
    fn sqlite3_bind_blob64(
        stmt: *mut Stmt,
        index: c_int,
        blob: *const c_void,
        bytes: u64,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_errcode(db: *mut Db) -> c_int;
    fn sqlite3_column_count(stmt: *mut Stmt) -> c_int;
    fn sqlite3_column_type(stmt: *mut Stmt, column: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut Stmt, column: c_int) -> i64;
    fn sqlite3_column_double(stmt: *mut Stmt, column: c_int) -> f64;
    fn sqlite3_column_text(stmt: *mut Stmt, column: c_int) -> *const u8;
    fn sqlite3_column_blob(stmt: *mut Stmt, column: c_int) -> *const c_void;
    fn sqlite3_column_bytes(stmt: *mut Stmt, column: c_int) -> c_int;
    fn sqlite3_column_name(stmt: *mut Stmt, column: c_int) -> *const c_char;
}

const OK: c_int = 0;
const NOMEM: c_int = 7;
const TOOBIG: c_int = 18;
const NULL: c_int = 5;
const ROW: c_int = 100;
const DONE: c_int = 101;
const OPEN_FULLMUTEX: c_int = 0x0001_0000;
const OPEN_EXRESCODE: c_int = 0x0200_0000;
const OPEN_ACCESS: c_int = 0x1 | 0x2 | 0x4;
const LIMIT_LENGTH: c_int = 0;
const DBCONFIG_ENABLE_LOAD_EXTENSION: c_int = 1005;
/// SQLite copies bound values before the bind call returns.
const TRANSIENT: isize = -1;
const UTF8: u8 = 1;

/// The module's own failures, kept apart from SQLite's positive codes.
const TRAILING_SQL: i64 = -1;
const EMPTY_SQL: i64 = -2;
const TRANSACTION_ACTIVE: i64 = -3;
const INVALID_UTF8: i64 = -4;
const IN_USE: i64 = -5;
const CLOSED: i64 = -6;
const TRANSACTION_FINISHED: i64 = -7;
const INVALID_PATH: i64 = -8;
const INVALID_EXTENSION_ENTRY: i64 = -9;

const MESSAGE_CAPACITY: usize = 512;

thread_local! {
    /// The last failure's message on this thread, truncated to a character
    /// boundary. Fixed storage keeps error reporting free of allocation.
    static MESSAGE: RefCell<([u8; MESSAGE_CAPACITY], usize)> =
        const { RefCell::new(([0; MESSAGE_CAPACITY], 0)) };
}

fn remember(text: &[u8]) {
    let mut end = text.len().min(MESSAGE_CAPACITY);
    while end > 0 && std::str::from_utf8(&text[..end]).is_err() {
        end -= 1;
    }
    MESSAGE.with(|message| {
        let mut message = message.borrow_mut();
        message.0[..end].copy_from_slice(&text[..end]);
        message.1 = end;
    });
}

/// Records the connection's message for a failing code; returns the code.
/// The caller holds the connection's mutex, so the message is this call's.
unsafe fn checked(db: *mut Db, code: c_int) -> i64 {
    if !matches!(code, OK | ROW | DONE) {
        // SAFETY: `db` is a live connection, or null for SQLite's generic
        // text; both calls return static or connection-owned C strings.
        let text = unsafe {
            if db.is_null() {
                CStr::from_ptr(sqlite3_errstr(code))
            } else {
                CStr::from_ptr(sqlite3_errmsg(db))
            }
        };
        remember(text.to_bytes());
    }
    code as i64
}

/// Runs `f` holding the connection's mutex, so that no other thread's call
/// replaces the error message before it is copied.
unsafe fn locked<R>(db: *mut Db, f: impl FnOnce() -> R) -> R {
    // SAFETY: `db` is a live connection in serialized mode, whose mutex is
    // recursive and outlives the connection's calls.
    unsafe {
        let mutex = sqlite3_db_mutex(db);
        sqlite3_mutex_enter(mutex);
        let out = f();
        sqlite3_mutex_leave(mutex);
        out
    }
}

#[repr(C)]
struct Connection {
    storage: Storage,
    /// Null once closed.
    db: *mut Db,
    /// Live statements and transactions; closing waits for none.
    users: AtomicUsize,
    /// The generation of the transaction object that owns the open
    /// transaction, or 0.
    transaction: AtomicU64,
    generations: AtomicU64,
}

#[repr(C)]
struct Statement {
    storage: Storage,
    stmt: *mut Stmt,
    /// A retained reference to the owning connection.
    connection: *mut Connection,
}

#[repr(C)]
struct Transaction {
    storage: Storage,
    connection: *mut Connection,
    generation: u64,
}

// The standard handle layout and its finalizer stay on the ordinary path.
// Selected objects own a grant immediately before the same header.
type Finalizer = unsafe extern "C" fn(*mut Header);
const CONNECTION: &[Finalizer] = &[
    destroy_connection::<false>,
    #[cfg(feature = "scoped-alloc-spike")]
    destroy_connection::<true>,
];
const STATEMENT: &[Finalizer] = &[
    destroy_statement::<false>,
    #[cfg(feature = "scoped-alloc-spike")]
    destroy_statement::<true>,
];
const TRANSACTION: &[Finalizer] = &[
    destroy_transaction::<false>,
    #[cfg(feature = "scoped-alloc-spike")]
    destroy_transaction::<true>,
];

struct Slot<T> {
    owner: *mut T,
    grant: Option<Block>,
}

impl<T> Slot<T> {
    // Reserve before locking the database. A compiled provider can run
    // Plenty code both when granting the block and when taking it back.
    fn reserve(pool: Option<&Allocator>) -> Result<Self, i64> {
        #[cfg(feature = "scoped-alloc-spike")]
        if let Some(pool) = pool {
            // Each handle must close or finalize native resources on drop.
            assert!(!pool.bulk());
            let (owner, grant) =
                memory::selected_object::<T, u8, Block>(pool, 0).map_err(selected_allocation)?;
            return Ok(Self { owner, grant });
        }
        debug_assert!(pool.is_none());
        Ok(Self {
            owner: memory::try_allocate::<T, u8>(0).map_err(allocation)?,
            grant: None,
        })
    }

    /// The caller must put this storage first in a repr(C) handle of type
    /// T, with its matching pair of ordinary and selected finalizers.
    unsafe fn init(mut self, finalizers: &[Finalizer], build: impl FnOnce(Storage) -> T) -> *mut T {
        let destroy = finalizers[usize::from(self.grant.is_some())];
        let value = build(Storage::ordinary(destroy, Vec::new()));
        let owner = self.owner;
        // SAFETY: reserve provided the exact layout. From here on the
        // finalizer owns the grant or the ordinary allocation.
        unsafe {
            if let Some(grant) = self.grant.take() {
                owner.cast::<Block>().sub(1).write(grant);
            }
            owner.write(value);
        }
        std::mem::forget(self);
        owner
    }
}

// The Plenty wrapper reads the failed operation's message after this
// call returns. Releasing temporary storage may itself run a SQL query.
#[cold]
fn release_after_error(grant: Block) {
    let saved = MESSAGE.with_borrow(|message| *message);
    drop(grant);
    MESSAGE.with_borrow_mut(|message| *message = saved);
}

impl<T> Drop for Slot<T> {
    fn drop(&mut self) {
        if let Some(grant) = self.grant.take() {
            release_after_error(grant);
        } else {
            // SAFETY: init consumes the guard if the owner was initialized.
            unsafe { memory::free::<T, u8>(self.owner, 0) }
        }
    }
}

unsafe fn free<T, const SELECTED: bool>(owner: *mut T) {
    // SAFETY: only the last owner runs the registered finalizer. Move the
    // block out before returning the storage containing it to the provider.
    unsafe {
        ptr::drop_in_place(owner.cast::<Storage>());
        if SELECTED {
            drop(owner.cast::<Block>().sub(1).read());
        } else {
            memory::free::<T, u8>(owner, 0);
        }
    }
}

unsafe extern "C" fn destroy_connection<const SELECTED: bool>(pointer: *mut Header) {
    // SAFETY: the last owner has gone; no statement or transaction retains
    // the connection, so nothing else uses `db`.
    unsafe {
        let connection = pointer.cast::<Connection>();
        if !(*connection).db.is_null() {
            sqlite3_close_v2((*connection).db);
        }
        free::<_, SELECTED>(connection);
    }
}

unsafe extern "C" fn destroy_statement<const SELECTED: bool>(pointer: *mut Header) {
    // SAFETY: the last owner has gone; the statement is finalized once and
    // its retained connection released after it.
    unsafe {
        let statement = pointer.cast::<Statement>();
        sqlite3_finalize((*statement).stmt);
        let connection = (*statement).connection;
        free::<_, SELECTED>(statement);
        (*connection).users.fetch_sub(1, Ordering::Release);
        plenty_release(connection.cast());
    }
}

unsafe extern "C" fn destroy_transaction<const SELECTED: bool>(pointer: *mut Header) {
    // SAFETY: the last owner has gone. A transaction still marked active
    // rolls back, so dropping one never commits.
    unsafe {
        let transaction = pointer.cast::<Transaction>();
        let connection = (*transaction).connection;
        let generation = (*transaction).generation;
        if (*connection).transaction.load(Ordering::Acquire) == generation {
            finish(connection, generation, c"ROLLBACK");
        }
        free::<_, SELECTED>(transaction);
        (*connection).users.fetch_sub(1, Ordering::Release);
        plenty_release(connection.cast());
    }
}

/// The object behind a handle operand, or a stopped process for any other.
unsafe fn object<T>(value: u128, destroy: &[Finalizer], what: &str) -> *mut T {
    // SAFETY: every byte-storage-typed operand starts with a live `Header`.
    let owner = unsafe { (*(value as *const Header)).destroy };
    if !owner.is_some_and(|f| destroy.iter().any(|d| std::ptr::fn_addr_eq(f, *d))) {
        crate::fail(&format!("operand is not a std.db.sqlite {what}"));
    }
    value as *mut T
}

unsafe fn connection(value: u128) -> *mut Connection {
    unsafe { object(value, CONNECTION, "connection") }
}

unsafe fn statement(value: u128) -> *mut Stmt {
    unsafe { (*object::<Statement>(value, STATEMENT, "statement")).stmt }
}

/// A NUL-terminated copy of a text operand, or `None` if it contains NUL.
unsafe fn c_text(value: u128) -> Result<Option<Vec<u8>>, AllocError> {
    // SAFETY: the text-view signature keeps valid UTF-8 borrowed for the call.
    let bytes = unsafe { super::text_views::bytes(value) };
    if bytes.contains(&0) {
        return Ok(None);
    }
    let mut out = Vec::new();
    memory::try_reserve(&mut out, bytes.len() + 1)?;
    out.extend_from_slice(bytes);
    out.push(0);
    Ok(Some(out))
}

fn opened(value: Result<u128, i64>) -> u128 {
    match value {
        Ok(value) => wrap(value, 0),
        Err(code) => wrap(code as u64 as u128, 1),
    }
}

fn allocation(error: AllocError) -> i64 {
    remember(match error {
        AllocError::OutOfMemory => b"out of memory",
        AllocError::CapacityOverflow => b"allocation size overflow",
    });
    NOMEM as i64
}

/// `std.db.sqlite` has rejected empty and in-memory paths for `connect`;
/// its `memory` constructor passes `:memory:` itself.
unsafe fn open(path: u128, flags: i64, limit: i64) -> Result<u128, i64> {
    let path = match unsafe { c_text(path) } {
        Ok(Some(path)) => path,
        Ok(None) => {
            remember(b"path contains NUL");
            return Err(INVALID_PATH);
        }
        Err(error) => return Err(allocation(error)),
    };
    unsafe { connect(path.as_ptr(), flags, limit, None) }
}

#[cfg(feature = "scoped-alloc-spike")]
unsafe fn selected_open(path: u128, flags: i64, limit: i64, pool: &Allocator) -> Result<u128, i64> {
    // SAFETY: open receives a live text view and SQLite only borrows the
    // terminated path for the duration of the call.
    let bytes = unsafe { super::text_views::bytes(path) };
    if bytes.contains(&0) {
        remember(b"path contains NUL");
        return Err(INVALID_PATH);
    }
    let layout = std::alloc::Layout::array::<u8>(bytes.len() + 1)
        .map_err(|_| selected_allocation(AllocError::CapacityOverflow))?;
    // The zeroed last byte terminates the path.
    let mut buffer = pool.allocate(layout).map_err(selected_allocation)?;
    buffer.bytes_mut()[..bytes.len()].copy_from_slice(bytes);
    let result = unsafe { connect(buffer.bytes().as_ptr(), flags, limit, Some(pool)) };
    if result.is_err() {
        release_after_error(buffer);
    }
    result
}

unsafe fn connect(
    path: *const u8,
    flags: i64,
    limit: i64,
    pool: Option<&Allocator>,
) -> Result<u128, i64> {
    let flags = (flags as c_int & OPEN_ACCESS) | OPEN_FULLMUTEX | OPEN_EXRESCODE;
    let slot = Slot::<Connection>::reserve(pool)?;
    let owner;
    // SAFETY: the terminated path lives through open. A failed open can
    // also return a database. Close it before returning the unused slot.
    unsafe {
        let mut db = ptr::null_mut();
        let code = sqlite3_open_v2(path.cast(), &mut db, flags, ptr::null());
        if code != OK {
            let code = checked(db, code);
            if !db.is_null() {
                sqlite3_close_v2(db);
            }
            return Err(code);
        }
        sqlite3_limit(db, LIMIT_LENGTH, limit.clamp(1, i32::MAX as i64) as c_int);
        owner = slot.init(CONNECTION, |storage| Connection {
            storage,
            db,
            users: AtomicUsize::new(0),
            transaction: AtomicU64::new(0),
            generations: AtomicU64::new(0),
        });
    }
    Ok(owner as u128)
}

/// The live database of a connection operand, or `CLOSED`.
unsafe fn database(value: u128) -> Result<*mut Db, i64> {
    // SAFETY: `connection` validates the operand.
    let db = unsafe { (*connection(value)).db };
    if db.is_null() {
        remember(b"connection is closed");
        return Err(CLOSED);
    }
    Ok(db)
}

unsafe fn load_extension(handle: u128, path: u128, entry: u128) -> i64 {
    // SAFETY: the compiler lends live operands; database validates the owner.
    unsafe {
        let db = match database(handle) {
            Ok(db) => db,
            Err(code) => return code,
        };
        let path = match c_text(path) {
            Ok(Some(path)) if path.len() > 1 => path,
            Ok(_) => return INVALID_PATH,
            Err(error) => return allocation(error),
        };
        let entry = match c_text(entry) {
            Ok(Some(entry)) => entry,
            Ok(None) => return INVALID_EXTENSION_ENTRY,
            Err(error) => return allocation(error),
        };
        let entry_pointer = if entry.len() == 1 {
            ptr::null()
        } else {
            entry.as_ptr().cast()
        };
        locked(db, || {
            // Enable only the C API, never the SQL load_extension function.
            let code = sqlite3_db_config(
                db,
                DBCONFIG_ENABLE_LOAD_EXTENSION,
                1,
                ptr::null_mut::<c_int>(),
            );
            if code != OK {
                return checked(db, code);
            }
            let mut error = ptr::null_mut();
            let code = sqlite3_load_extension(db, path.as_ptr().cast(), entry_pointer, &mut error);
            if code != OK {
                if error.is_null() {
                    checked(ptr::null_mut(), code);
                } else {
                    remember(CStr::from_ptr(error).to_bytes());
                }
            }
            sqlite3_free(error.cast());
            // Revoke loading on both success and failure before releasing the
            // mutex. Preserve the loader's error if revocation also fails.
            let reset = sqlite3_db_config(
                db,
                DBCONFIG_ENABLE_LOAD_EXTENSION,
                0,
                ptr::null_mut::<c_int>(),
            );
            if code != OK {
                code as i64
            } else {
                checked(db, reset)
            }
        })
    }
}

/// Compiles the first statement of `sql`. `Ok(None)` means it held only
/// whitespace and comments.
unsafe fn compile(db: *mut Db, sql: &[u8]) -> Result<Option<(*mut Stmt, usize)>, i64> {
    let Ok(length) = c_int::try_from(sql.len()) else {
        remember(b"SQL text is too long");
        return Err(TOOBIG as i64);
    };
    let mut stmt = ptr::null_mut();
    let mut tail = ptr::null();
    let start = sql.as_ptr().cast::<c_char>();
    // SAFETY: `sql` is live for the call; SQLite reads at most `length` bytes.
    let code = unsafe { sqlite3_prepare_v2(db, start, length, &mut stmt, &mut tail) };
    if code != OK {
        return Err(unsafe { checked(db, code) });
    }
    if stmt.is_null() {
        return Ok(None);
    }
    // SAFETY: SQLite's tail points into `sql`, at or after `start`.
    let used = unsafe { tail.offset_from(start) } as usize;
    Ok(Some((stmt, used)))
}

unsafe fn execute(handle: u128, sql: u128) -> i64 {
    let db = match unsafe { database(handle) } {
        Ok(db) => db,
        Err(code) => return code,
    };
    // SAFETY: the text-view signature keeps valid UTF-8 borrowed for the call.
    let mut sql = unsafe { super::text_views::bytes(sql) };
    unsafe {
        locked(db, || {
            loop {
                let (stmt, used) = match compile(db, sql) {
                    Ok(Some(compiled)) => compiled,
                    Ok(None) => return OK as i64,
                    Err(code) => return code,
                };
                sql = &sql[used..];
                let mut code = sqlite3_step(stmt);
                while code == ROW {
                    code = sqlite3_step(stmt);
                }
                let code = if code == DONE {
                    OK as i64
                } else {
                    checked(db, code)
                };
                sqlite3_finalize(stmt);
                if code != OK as i64 {
                    return code;
                }
            }
        })
    }
}

unsafe fn prepare(handle: u128, sql: u128, pool: Option<&Allocator>) -> Result<u128, i64> {
    let db = unsafe { database(handle) }?;
    let connection = unsafe { connection(handle) };
    // SAFETY: the text-view signature keeps valid UTF-8 borrowed for the call.
    let sql = unsafe { super::text_views::bytes(sql) };
    let slot = Slot::<Statement>::reserve(pool)?;
    let owner;
    // SAFETY: the statement is finalized on every path that does not hand it
    // to its owner object; `owner` is fresh and freed on failure.
    unsafe {
        let stmt = locked(db, || {
            let Some((stmt, used)) = compile(db, sql)? else {
                remember(b"SQL text contains no statement");
                return Err(EMPTY_SQL);
            };
            match compile(db, &sql[used..]) {
                Ok(None) => Ok(stmt),
                Ok(Some((rest, _))) => {
                    sqlite3_finalize(rest);
                    sqlite3_finalize(stmt);
                    remember(b"SQL text holds more than one statement");
                    Err(TRAILING_SQL)
                }
                Err(code) => {
                    sqlite3_finalize(stmt);
                    Err(code)
                }
            }
        })?;
        plenty_retain(connection.cast());
        (*connection).users.fetch_add(1, Ordering::Acquire);
        owner = slot.init(STATEMENT, |storage| Statement {
            storage,
            stmt,
            connection,
        });
    }
    Ok(owner as u128)
}

unsafe fn close(handle: u128) -> i64 {
    // SAFETY: `connection` validates the operand; `std.db.sqlite` holds the
    // connection exclusively for the call.
    unsafe {
        let connection = connection(handle);
        let db = (*connection).db;
        if db.is_null() {
            return OK as i64;
        }
        if (*connection).users.load(Ordering::Acquire) != 0 {
            remember(b"connection has live statements or transactions");
            return IN_USE;
        }
        // A successful close frees the connection mutex too. Do not use
        // locked here: its trailing unlock would touch freed memory (#393).
        let code = match sqlite3_close(db) {
            OK => OK as i64,
            code => checked(db, code),
        };
        if code == OK as i64 {
            (*connection).db = ptr::null_mut();
        }
        code
    }
}

const BEGIN: [&CStr; 3] = [c"BEGIN DEFERRED", c"BEGIN IMMEDIATE", c"BEGIN EXCLUSIVE"];

unsafe fn begin(handle: u128, mode: i64, pool: Option<&Allocator>) -> Result<u128, i64> {
    let db = unsafe { database(handle) }?;
    let connection = unsafe { connection(handle) };
    let sql = BEGIN
        .get(mode as usize)
        .unwrap_or_else(|| crate::fail("unknown std.db.sqlite transaction mode"));
    let slot = Slot::<Transaction>::reserve(pool)?;
    let owner;
    // SAFETY: `owner` is fresh and freed when BEGIN fails.
    unsafe {
        let generation = locked(db, || {
            if (*connection).transaction.load(Ordering::Acquire) != 0
                || sqlite3_get_autocommit(db) == 0
            {
                remember(b"a transaction is already active");
                return Err(TRANSACTION_ACTIVE);
            }
            let code = run(db, sql);
            if code != OK as i64 {
                return Err(code);
            }
            let generation = (*connection).generations.fetch_add(1, Ordering::Relaxed) + 1;
            (*connection)
                .transaction
                .store(generation, Ordering::Release);
            Ok(generation)
        })?;
        plenty_retain(connection.cast());
        (*connection).users.fetch_add(1, Ordering::Acquire);
        owner = slot.init(TRANSACTION, |storage| Transaction {
            storage,
            connection,
            generation,
        });
    }
    Ok(owner as u128)
}

/// One statement without parameters or rows, under the caller's lock.
unsafe fn run(db: *mut Db, sql: &CStr) -> i64 {
    unsafe {
        let mut stmt = ptr::null_mut();
        let code = sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, ptr::null_mut());
        if code != OK {
            return checked(db, code);
        }
        let code = match sqlite3_step(stmt) {
            DONE | ROW => OK as i64,
            code => checked(db, code),
        };
        sqlite3_finalize(stmt);
        code
    }
}

/// Commits or rolls back the transaction `generation` if it is still the
/// connection's open transaction. A busy COMMIT leaves it open to retry;
/// any other outcome ends it.
unsafe fn finish(connection: *mut Connection, generation: u64, sql: &CStr) -> i64 {
    unsafe {
        let db = (*connection).db;
        locked(db, || {
            if (*connection).transaction.load(Ordering::Acquire) != generation {
                remember(b"transaction already finished");
                return TRANSACTION_FINISHED;
            }
            if sqlite3_get_autocommit(db) != 0 {
                (*connection).transaction.store(0, Ordering::Release);
                remember(b"transaction was ended by other SQL");
                return TRANSACTION_FINISHED;
            }
            let code = run(db, sql);
            if sqlite3_get_autocommit(db) != 0 {
                (*connection).transaction.store(0, Ordering::Release);
            }
            code
        })
    }
}

unsafe fn transaction(value: u128) -> *mut Transaction {
    unsafe { object(value, TRANSACTION, "transaction") }
}

fn index(value: u128) -> c_int {
    c_int::try_from(value as i64).unwrap_or(c_int::MAX)
}

/// Binding to an out-of-range index is SQLite's RANGE error (25).
unsafe fn bind(stmt: *mut Stmt, f: impl FnOnce() -> c_int) -> i64 {
    unsafe {
        let db = sqlite3_db_handle(stmt);
        locked(db, || checked(db, f()))
    }
}

unsafe fn step(stmt: *mut Stmt) -> i64 {
    unsafe {
        let db = sqlite3_db_handle(stmt);
        locked(db, || checked(db, sqlite3_step(stmt)))
    }
}

// The caller holds the connection lock. Do not expose SQLite's pointer
// beyond the copy or mistake failed zeroblob expansion for an empty value.
unsafe fn with_blob<R>(
    stmt: *mut Stmt,
    column: c_int,
    copy: impl FnOnce(&[u8]) -> Result<R, AllocError>,
) -> Result<R, AllocError> {
    unsafe {
        let data = sqlite3_column_blob(stmt, column).cast::<u8>();
        if data.is_null() {
            if sqlite3_errcode(sqlite3_db_handle(stmt)) == NOMEM {
                return Err(AllocError::OutOfMemory);
            }
            return copy(&[]);
        }
        let length = sqlite3_column_bytes(stmt, column) as usize;
        copy(std::slice::from_raw_parts(data, length))
    }
}

fn text_result(text: Result<&str, i64>) -> u128 {
    match text.and_then(|text| strings::try_new(text).map_err(allocation)) {
        Ok(text) => wrap(text as u128, 0),
        Err(code) => wrap(code as u64 as u128, 1),
    }
}

#[derive(Clone, Copy)]
enum TextSource {
    Name(c_int),
    Value(c_int),
}

// Column names and values use the same three operands and callback
// contract. Negative selectors encode metadata as the complement of the index.
unsafe fn text_source(stmt: *mut Stmt, selector: u128) -> TextSource {
    unsafe {
        if (selector as i64) < 0 {
            TextSource::Name(column(stmt, !selector))
        } else {
            TextSource::Value(column(stmt, selector))
        }
    }
}

unsafe fn with_column_text<R>(
    stmt: *mut Stmt,
    source: TextSource,
    read: impl FnOnce(&str) -> R,
) -> Result<R, i64> {
    unsafe {
        let db = sqlite3_db_handle(stmt);
        locked(db, || {
            let column = match source {
                TextSource::Value(column) => column,
                TextSource::Name(column) => {
                    let name = sqlite3_column_name(stmt, column);
                    if name.is_null() {
                        return Err(allocation(AllocError::OutOfMemory));
                    }
                    return CStr::from_ptr(name)
                        .to_str()
                        .map(read)
                        .map_err(|_| INVALID_UTF8);
                }
            };
            // Text first, then its length, as SQLite requires for a
            // converted value.
            let data = sqlite3_column_text(stmt, column);
            if data.is_null() {
                if sqlite3_column_type(stmt, column) != NULL {
                    return Err(checked(db, NOMEM));
                }
                return Ok(read(""));
            }
            let length = sqlite3_column_bytes(stmt, column).max(0) as usize;
            let bytes = std::slice::from_raw_parts(data, length);
            std::str::from_utf8(bytes).map(read).map_err(|_| {
                remember(b"stored text is not valid UTF-8");
                INVALID_UTF8
            })
        })
    }
}

unsafe fn column_text(stmt: *mut Stmt, column: TextSource) -> u128 {
    unsafe {
        match with_column_text(stmt, column, |text| text_result(Ok(text))) {
            Ok(value) => value,
            Err(code) => text_result(Err(code)),
        }
    }
}

fn selected_allocation(cause: AllocError) -> i64 {
    match cause {
        AllocError::OutOfMemory => i64::from(NOMEM),
        AllocError::CapacityOverflow => -10,
    }
}

// Measure while locked, allocate outside the lock, then borrow SQLite's
// column again to fill the final owner. The reader holds the same row.
unsafe fn column_text_in(
    stmt: *mut Stmt,
    col: TextSource,
    pool: Option<&Allocator>,
) -> Result<*mut strings::Text, i64> {
    unsafe {
        let shape = with_column_text(stmt, col, |s| (s.len(), s.chars().count()));
        shape.and_then(|(bytes, scalars)| {
            strings::try_fill_utf8(pool, bytes as u64, scalars as u64, |out| {
                with_column_text(stmt, col, |s| {
                    out.write_copy_of_slice(s.as_bytes());
                })
            })
            .map_err(selected_allocation)?
        })
    }
}

unsafe fn selected_column_text(a: u128, b: u128, c: u128) -> u128 {
    unsafe {
        let stmt = statement(b);
        let pool = crate::allocator::bindings::borrow_handle(a);
        match column_text_in(stmt, text_source(stmt, c), Some(&pool)) {
            Ok(text) => wrap(text as u128, 0),
            Err(code) => wrap(code as u64 as u128, 1),
        }
    }
}

/// The caller has validated the BLOB storage class and holds the current row.
unsafe fn column_blob_in(
    stmt: *mut Stmt,
    col: c_int,
    pool: Option<&Allocator>,
) -> Result<u128, AllocError> {
    unsafe {
        let db = sqlite3_db_handle(stmt);
        // Preserve the ordinary one-pass copy. It cannot call a Plenty provider.
        let Some(pool) = pool else {
            return locked(db, || with_blob(stmt, col, byte_storage::from_slice));
        };
        let size = locked(db, || with_blob(stmt, col, |bytes| Ok(bytes.len())))?;
        let owner = byte_storage::create_in(pool, size)?;
        // Provider callbacks run outside the connection mutex; acquire the
        // SQLite pointer again only after allocating the final Bytes owner.
        let copied = locked(db, || {
            with_blob(stmt, col, |bytes| {
                assert_eq!(size, bytes.len(), "SQLite row changed during BLOB read");
                (*owner).extend_reserved(bytes);
                Ok(())
            })
        });
        if let Err(error) = copied {
            plenty_release(owner.cast());
            return Err(error);
        }
        Ok(owner as u128)
    }
}

/// Column indices were checked against the column count by `std.db.sqlite`.
unsafe fn column(stmt: *mut Stmt, value: u128) -> c_int {
    let column = value as i64;
    if column < 0 || column >= unsafe { sqlite3_column_count(stmt) } as i64 {
        crate::fail("std.db.sqlite column out of range");
    }
    column as c_int
}

/// Operands are live values of the statically checked signature.
// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn call(op: i64, operands: [u128; 4]) -> u128 {
    #[cfg(feature = "scoped-alloc-spike")]
    use crate::collection_opcodes::*;
    let [a, b, c, d] = operands;
    // SAFETY: see above; each handle is validated before use.
    unsafe {
        match op {
            crate::collection_opcodes::SQLITE_ROW_TEXT => row_payload::field(a, b, c, false),
            crate::collection_opcodes::SQLITE_ROW_BYTES => row_payload::field(a, b, c, true),
            #[cfg(feature = "scoped-alloc-spike")]
            code if allocator_sqlite_handle(code) => {
                let pool = crate::allocator::bindings::borrow_handle(a);
                opened(match code {
                    ALLOCATOR_SQLITE_OPEN => selected_open(b, c as i64, d as i64, &pool),
                    ALLOCATOR_SQLITE_PREPARE => prepare(b, c, Some(&pool)),
                    ALLOCATOR_SQLITE_BEGIN => begin(b, c as i64, Some(&pool)),
                    _ => unreachable!(),
                })
            }
            #[cfg(feature = "scoped-alloc-spike")]
            ALLOCATOR_SQLITE_MESSAGE => {
                let pool = crate::allocator::bindings::borrow_handle(a);
                // A provider can run another query. Take a copy and release
                // the thread-local borrow before asking it for storage.
                let (bytes, len) = MESSAGE.with_borrow(|message| *message);
                let text = std::str::from_utf8_unchecked(&bytes[..len]);
                result(strings::try_new_in(text, &pool).map(|p| p as u128))
            }
            440 => opened(open(a, b as i64, c as i64)),
            441 => MESSAGE.with(|message| {
                let message = message.borrow();
                let text = std::str::from_utf8_unchecked(&message.0[..message.1]);
                result(strings::try_new(text).map(|text| text as u128))
            }),
            442 => execute(a, b) as u128,
            443 => opened(prepare(a, b, None)),
            444 => match database(a) {
                Ok(db) => sqlite3_changes64(db) as u128,
                Err(_) => 0,
            },
            445 => match database(a) {
                Ok(db) => sqlite3_last_insert_rowid(db) as u128,
                Err(_) => 0,
            },
            446 => match database(a) {
                Ok(db) => {
                    sqlite3_busy_timeout(db, (b as i64).clamp(0, i32::MAX as i64) as c_int) as u128
                }
                Err(code) => code as u128,
            },
            447 => close(a) as u128,
            469 => load_extension(a, b, c) as u128,
            448 => opened(begin(a, b as i64, None)),
            449 | 450 => {
                let transaction = transaction(a);
                let sql = if op == 449 { c"COMMIT" } else { c"ROLLBACK" };
                finish((*transaction).connection, (*transaction).generation, sql) as u128
            }
            451 => step(statement(a)) as u128,
            452 => {
                // Reset repeats the last step's error, which was reported then.
                sqlite3_reset(statement(a));
                OK as u128
            }
            453 => sqlite3_clear_bindings(statement(a)) as u128,
            454 => sqlite3_bind_parameter_count(statement(a)) as u128,
            455 => {
                let stmt = statement(a);
                match c_text(b) {
                    Ok(Some(name)) => {
                        sqlite3_bind_parameter_index(stmt, name.as_ptr().cast()) as u128
                    }
                    Ok(None) => 0,
                    Err(error) => (-allocation(error)) as u128,
                }
            }
            456 => {
                let stmt = statement(a);
                bind(stmt, || sqlite3_bind_null(stmt, index(b))) as u128
            }
            457 => {
                let stmt = statement(a);
                bind(stmt, || sqlite3_bind_int64(stmt, index(b), c as i64)) as u128
            }
            458 => {
                let stmt = statement(a);
                let value = f64::from_bits(c as u64);
                bind(stmt, || sqlite3_bind_double(stmt, index(b), value)) as u128
            }
            459 => {
                let stmt = statement(a);
                let bytes = super::text_views::bytes(c);
                bind(stmt, || {
                    sqlite3_bind_text64(
                        stmt,
                        index(b),
                        bytes.as_ptr().cast(),
                        bytes.len() as u64,
                        TRANSIENT,
                        UTF8,
                    )
                }) as u128
            }
            460 => {
                let stmt = statement(a);
                let bytes = super::byte_storage::view_bytes(c);
                // A zero-length blob still binds a blob, not NULL.
                let data = if bytes.is_empty() {
                    c"".as_ptr().cast()
                } else {
                    bytes.as_ptr().cast()
                };
                bind(stmt, || {
                    sqlite3_bind_blob64(stmt, index(b), data, bytes.len() as u64, TRANSIENT)
                }) as u128
            }
            461 => sqlite3_column_count(statement(a)) as u128,
            462 => {
                let stmt = statement(a);
                sqlite3_column_type(stmt, column(stmt, b)) as u128
            }
            463 => {
                let stmt = statement(a);
                sqlite3_column_int64(stmt, column(stmt, b)) as u128
            }
            464 => {
                let stmt = statement(a);
                sqlite3_column_double(stmt, column(stmt, b)).to_bits() as u128
            }
            466 => {
                let stmt = statement(a);
                column_text(stmt, TextSource::Value(column(stmt, b)))
            }
            467 => {
                let stmt = statement(a);
                result(column_blob_in(stmt, column(stmt, b), None))
            }
            crate::collection_opcodes::ALLOCATOR_SQLITE_TEXT => selected_column_text(a, b, c),
            683 | 684 => {
                let stmt = statement(a);
                let column = column(stmt, b);
                let db = sqlite3_db_handle(stmt);
                locked(db, || {
                    // The caller checked the BLOB storage class. SQLite can
                    // measure a zeroblob without materializing its contents.
                    if op == 683 {
                        return i64::from(sqlite3_column_bytes(stmt, column));
                    }
                    with_blob(stmt, column, |bytes| {
                        let target = (*(c as *mut Storage)).as_mut_slice();
                        target[d as usize..].copy_from_slice(bytes);
                        Ok(0)
                    })
                    .unwrap_or(i64::from(NOMEM))
                }) as u128
            }
            698 => {
                let stmt = statement(a);
                let name = TextSource::Name(column(stmt, b));
                let fields = super::byte_storage::view_bytes(c);
                // The compiler separates UTF-8 field names with a non-UTF-8
                // byte. Only the ordinal escapes the connection lock.
                with_column_text(stmt, name, |key| {
                    fields
                        .split(|&b| b == 0xff)
                        .position(|field| field == key.as_bytes())
                        .map_or(-1, |i| i as i64)
                })
                .unwrap_or_else(|code| if code == INVALID_UTF8 { code } else { -7 })
                    as u128
            }
            468 => {
                let stmt = statement(a);
                column_text(stmt, TextSource::Name(column(stmt, b)))
            }
            _ => crate::fail("unknown std.db.sqlite operation"),
        }
    }
}

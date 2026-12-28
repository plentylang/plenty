//! Source positions for runtime traps.
//!
//! An operation that can trap passes the runtime a pointer to a record in a
//! read-only table of its function's positions. The runtime reads the record
//! only when the trap fires, so the passing path costs one address
//! computation.
//!
//! Each function numbers its own records, so their offsets are known while
//! its IR is built on any thread; the object holds them all in one table
//! ([`Table`]). The table is local to the object and reached only by pointer:
//! two Plenty static libraries linked into one program each keep their own.
//!
//! Layout, matching `Site` in the runtime: one sixteen-byte record per distinct
//! position (`line`, `column`, `file`, `caller`, each a `u32`), then the file
//! names, each a `u32` length followed by UTF-8 bytes. `file` is the distance
//! in bytes from its record to its name, so the table needs no relocations.
//! `caller` is 0 for user code and 1 for std code whose trap notes the caller
//! context's site. Otherwise it is the signed distance in bytes from the
//! record to its user caller's record in the same table: std code inlined into
//! a user function names that call site in its own records instead of setting
//! the caller context around the inlined body (issue #842).

use super::*;
use cranelift_codegen::ir::Value;

const RECORD: usize = 16;

pub(super) type Key = (Option<Arc<str>>, u32, u32, bool);

/// A position and, for std code inlined into user code, the distance in bytes
/// from its record to the record of its user caller.
pub(super) type Record = (Key, Option<i64>);

/// The positions one function refers to, in first-use order.
#[derive(Default)]
pub(super) struct Sites {
    offsets: HashMap<(Key, Option<Key>), i64>,
    records: Vec<Record>,
}

#[cfg(test)]
mod tests;

impl Sites {
    /// Offset of `key`'s record in the table, naming `caller`'s record as
    /// its caller when given.
    pub(super) fn record(&mut self, key: Key, caller: Option<Key>) -> i64 {
        let lookup = (key, caller);
        if let Some(offset) = self.offsets.get(&lookup) {
            return *offset;
        }
        let (key, caller) = lookup;
        let caller_offset = caller.clone().map(|caller| self.record(caller, None));
        let offset = (self.records.len() * RECORD) as i64;
        self.offsets.insert((key.clone(), caller), offset);
        self.records
            .push((key, caller_offset.map(|caller| caller - offset)));
        offset
    }

    pub(super) fn into_records(self) -> Vec<Record> {
        self.records
    }
}

/// The object's one table of every function's records.
///
/// A body computes record addresses as offsets from its own table, which it
/// knows while its IR is built on any thread. The placing thread appends the
/// function's records to this table in placement order and carries the
/// function's base offset in its relocation's addend, so the object holds one
/// data symbol and section for all trap sites rather than one per function,
/// and names each source file once after the records. The object is still
/// the same for every worker count: placement order is job order.
#[derive(Default)]
pub(super) struct Table {
    records: Vec<Record>,
    /// Declared with the first function that has a record, so a program
    /// without one adds no symbol.
    data: Option<DataId>,
    aliases: Vec<(DataId, u64)>,
}

impl Table {
    /// Appends a function's records, returning the table's symbol and the
    /// byte offset of the function's first record in it.
    pub(super) fn append(
        &mut self,
        module: &mut ObjectModule,
        records: &[Record],
    ) -> Result<(DataId, i64)> {
        let data = match self.data {
            Some(data) => data,
            None => *self
                .data
                .insert(module.declare_anonymous_data(false, false)?),
        };
        let base = (self.records.len() * RECORD) as i64;
        self.records.extend_from_slice(records);
        Ok((data, base))
    }

    /// AArch64 GOT relocations address a symbol's GOT slot, not a pointer
    /// plus an arbitrary addend. Give each placed function's base its own
    /// symbol so the backend's GOT load receives the exact record address.
    pub(super) fn address(
        &mut self,
        module: &mut ObjectModule,
        table: DataId,
        base: i64,
    ) -> Result<(DataId, i64)> {
        if base == 0
            || module.isa().triple().architecture
                != target_lexicon::Architecture::Aarch64(
                    target_lexicon::Aarch64Architecture::Aarch64,
                )
        {
            return Ok((table, base));
        }
        // ObjectModule has no alias API. An import can remain undefined while
        // the module is assembled; Placed::resolve defines it as a local alias
        // after finish exposes the underlying object, before anything is emitted.
        let alias = module.declare_data(
            &format!(".Lplenty_site_{base}"),
            Linkage::Import,
            false,
            false,
        )?;
        self.aliases.push((alias, u64::try_from(base)?));
        Ok((alias, 0))
    }

    /// The offset the next appended function's records start at.
    pub(super) fn next_offset(&self) -> i64 {
        (self.records.len() * RECORD) as i64
    }

    /// The table's symbol, once a function has a record.
    pub(super) fn data(&self) -> Option<DataId> {
        self.data
    }

    /// Defines the table in `module`, once every function is placed.
    pub(super) fn define(self, module: &mut ObjectModule) -> Result<Placed> {
        let Some(data) = self.data else {
            return Ok(Placed {
                table: None,
                aliases: Vec::new(),
            });
        };
        let names_start = self.records.len() * RECORD;
        let mut names = Vec::new();
        let mut name_offsets: HashMap<&str, usize> = HashMap::default();
        let mut bytes = Vec::with_capacity(names_start);
        for (i, ((file, line, column, standard_library), caller)) in self.records.iter().enumerate()
        {
            let file = match file {
                None => 0,
                Some(name) => {
                    let at = *name_offsets.entry(name).or_insert_with(|| {
                        let at = names.len();
                        names.extend((name.len() as u32).to_ne_bytes());
                        names.extend(name.as_bytes());
                        at
                    });
                    u32::try_from(names_start + at - i * RECORD)?
                }
            };
            let caller = match caller {
                // Records are sixteen-byte aligned and distinct, so a
                // distance never reads as 0 or 1.
                Some(distance) => i32::try_from(*distance)? as u32,
                None => u32::from(*standard_library),
            };
            for field in [*line, *column, file, caller] {
                bytes.extend(field.to_ne_bytes());
            }
        }
        bytes.extend(names);
        let mut description = DataDescription::new();
        description.define(bytes.into_boxed_slice());
        description.set_align(4);
        module.define_data(data, &description)?;
        Ok(Placed {
            table: Some(data),
            aliases: self.aliases,
        })
    }
}

pub(super) struct Placed {
    table: Option<DataId>,
    aliases: Vec<(DataId, u64)>,
}

impl Placed {
    /// Define offset aliases in the same read-only section as the source table.
    pub(super) fn resolve(self, product: &mut cranelift_object::ObjectProduct) -> Result<()> {
        use cranelift_object::object::{
            BinaryFormat, SymbolFlags, SymbolScope, macho, write::SymbolSection,
        };
        let Some(table) = self.table else {
            return Ok(());
        };
        let table = product.object.symbol(product.data_symbol(table));
        let SymbolSection::Section(section) = table.section else {
            return Err("the source-site table has no section".into());
        };
        let base = table.value;
        let macho = product.object.format() == BinaryFormat::MachO;
        for (alias, offset) in self.aliases {
            let symbol = product.data_symbol(alias);
            let symbol = product.object.symbol_mut(symbol);
            symbol.section = SymbolSection::Section(section);
            symbol.value = base + offset;
            symbol.scope = SymbolScope::Compilation;
            if macho {
                // These are interior addresses, not independent linker atoms.
                // Splitting the table at an alias lets dead stripping or atom
                // reordering invalidate its record and file-name offsets.
                symbol.flags = SymbolFlags::MachO {
                    n_type: macho::N_SECT.into(),
                    n_desc: macho::N_ALT_ENTRY,
                };
            }
        }
        Ok(())
    }
}

/// Where the operation being lowered is in the source.
#[derive(Default, Clone)]
pub(super) struct Position {
    /// File of the function's body: for a generic instance or an imported
    /// function, the file that defines it.
    file: Option<Arc<str>>,
    standard_library: bool,
    /// Line and column of the last `Op::Site` marker.
    at: Option<(u32, u32)>,
    call_at: Option<(u32, u32)>,
    /// In a cleanup block shared by several exits, the variables holding the
    /// trap and caller records of the exit taken, until a marker in the block
    /// fixes the position (see [`super::exits`]).
    shared_at: Option<Variable>,
    shared_call: Option<Variable>,
    /// The user call site of an inlined std body that names it in its own
    /// records rather than in the caller context; see
    /// [`Lowerer::inline_caller`].
    inline_caller: Option<Key>,
}

impl Position {
    pub(super) fn in_file(file: Option<Arc<str>>, standard_library: bool) -> Self {
        Self {
            file,
            standard_library,
            ..Default::default()
        }
    }

    /// The position of a std body inlined at user call site `caller`
    /// ([`Lowerer::inline_caller`]), whose trap records name that site.
    pub(super) fn inlined(file: Option<Arc<str>>, caller: Key) -> Self {
        Self {
            file,
            standard_library: true,
            inline_caller: Some(caller),
            ..Default::default()
        }
    }

    pub(super) fn set(&mut self, site: &crate::ownership::Site) {
        self.at = Some((site.line, site.column));
        self.call_at = None;
        self.shared_at = None;
        self.shared_call = None;
    }

    pub(super) fn set_call(&mut self, site: &crate::ownership::Site) {
        self.call_at = Some((site.line, site.column));
        self.shared_call = None;
    }

    /// Read the position from `trap` and `call` until the next marker.
    pub(super) fn share(&mut self, trap: Variable, call: Variable) {
        self.shared_at = Some(trap);
        self.shared_call = Some(call);
    }
}

impl Lowerer<'_, '_> {
    pub(super) fn in_standard_library(&self) -> bool {
        self.position.standard_library
    }
    /// Pointer to the current position's record for a runtime helper that may
    /// trap. Null before the first marker: the token front end and compiler
    /// adapters have no position, and the runtime then prints the message alone.
    pub(super) fn trap_site(&mut self) -> Result<Value> {
        if let Some(trap) = self.position.shared_at {
            return Ok(self.bcx.use_var(trap));
        }
        self.site_record(self.position.at)
    }

    /// Offset in the function's site table of the record [`Self::trap_site`]
    /// would point at (`None` before the first marker), or `Err(())` while
    /// the site is read from a shared exit's variable and so is not fixed at
    /// lowering time. Emits nothing.
    pub(super) fn trap_site_offset(&mut self) -> std::result::Result<Option<i64>, ()> {
        if self.position.shared_at.is_some() {
            return Err(());
        }
        Ok(self.position.at.map(|(line, column)| {
            let key = self.site_key(line, column);
            let caller = self.position.inline_caller.clone();
            self.module.site(key, caller, self.bcx.func).1
        }))
    }

    // A profile build uses CLIF source locations as byte offsets into this
    // function's site table until the worker brackets its native calls.
    pub(super) fn mark_profile_site(&mut self) -> Result<()> {
        let location = if let Some((line, column)) = self.position.call_at.or(self.position.at) {
            let key = self.site_key(line, column);
            let (_, offset) = self.module.site(key, None, self.bcx.func);
            cranelift_codegen::ir::SourceLoc::new(u32::try_from(offset)?)
        } else {
            cranelift_codegen::ir::SourceLoc::default()
        };
        self.bcx.set_srcloc(location);
        Ok(())
    }

    /// The record a user-code call names as its caller.
    pub(super) fn call_site(&mut self) -> Result<Value> {
        if let Some(call) = self.position.shared_call {
            return Ok(self.bcx.use_var(call));
        }
        self.site_record(self.position.call_at.or(self.position.at))
    }

    fn site_key(&self, line: u32, column: u32) -> Key {
        (
            self.position.file.clone(),
            line,
            column,
            self.position.standard_library,
        )
    }

    pub(super) fn site_record(&mut self, at: Option<(u32, u32)>) -> Result<Value> {
        let Some((line, column)) = at else {
            return Ok(self.bcx.ins().iconst(PTR_TY, 0));
        };
        let key = self.site_key(line, column);
        let caller = self.position.inline_caller.clone();
        let (table, offset) = self.module.site(key, caller, self.bcx.func);
        let base = self.bcx.ins().symbol_value(PTR_TY, table);
        Ok(if offset == 0 {
            base
        } else {
            self.bcx.ins().iadd_imm_s(base, offset)
        })
    }

    /// Saves the caller context and, in user code, names this call site as
    /// the caller. A normal call restores the context on return; a user tail
    /// call transfers it without growing a stack. In std the site is null, so
    /// the save matters only when [`Self::leave_call`] follows a callee that
    /// may change the context; see [`mark_context_preserving`].
    pub(super) fn enter_call(&mut self) -> Result<Option<Value>> {
        if !self.runtime.standard_calls {
            return Ok(None);
        }
        let site = if self.position.standard_library {
            self.bcx.ins().iconst(PTR_TY, 0)
        } else {
            self.call_site()?
        };
        let enter = self
            .module
            .declare_func_in_func(self.runtime.caller_enter, self.bcx.func);
        let call = self.bcx.ins().call(enter, &[site]);
        Ok(Some(self.bcx.inst_results(call)[0]))
    }

    /// The record key of this user call site, when a callee lowered into
    /// this body can name it in its trap records instead of entering a
    /// caller scope: the callee is std code whose only reads of the caller
    /// context are trap sites (`eligible`, [`safe_caller_body`]) and
    /// the site is fixed at lowering time.
    pub(super) fn inline_caller(&self, eligible: bool) -> Option<Key> {
        if !eligible
            || self.position.standard_library
            || self.position.shared_call.is_some()
            || !self.runtime.standard_calls
        {
            return None;
        }
        let (line, column) = self.position.call_at.or(self.position.at)?;
        Some(self.site_key(line, column))
    }

    pub(super) fn leave_call(&mut self, saved: Option<Value>) {
        if let Some(saved) = saved {
            let leave = self
                .module
                .declare_func_in_func(self.runtime.caller_leave, self.bcx.func);
            self.bcx.ins().call(leave, &[saved]);
        }
    }
}

/// Marks each function that returns with the caller context it was entered
/// with, so a standard-library call to it needs no save and restore.
///
/// Only a call that sets a site and then gives up its frame leaves the context
/// changed: a user tail call into std or an adapter, or any indirect tail call
/// (from std its callee is unknown). Every other operation preserves it:
/// - an ordinary call from user code into std or an adapter, and an indirect
///   call, save and restore around the callee;
/// - runtime helpers restore it after each callback into compiled code
///   (`CallerScope` in the runtime);
/// - a direct tail call, a user-to-user call, or a std call to a preserving
///   callee preserves it exactly when that callee does.
///
/// The result is the greatest fixed point, so recursion through preserving
/// functions stays preserving. Generator constructors and functions without
/// a source file are left unmarked.
pub(super) fn mark_context_preserving(
    bodies: &[(String, Arc<[Op]>)],
    fns: &mut HashMap<String, UserFn>,
    providers: ProviderEffects,
) {
    let index: HashMap<&str, usize> = bodies
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (name.as_str(), i))
        .collect();
    // Prove no reads transitively before considering call-site elision.
    // Start with every candidate: a recursive component qualifies only when
    // every operation and every edge leaving it is safe.
    let mut reads_nothing = vec![true; bodies.len()];
    let mut readers = vec![Vec::new(); bodies.len()];
    for (i, (name, body)) in bodies.iter().enumerate() {
        let function = &fns[name];
        let eligible = function.generator.is_none()
            && function.source.is_some()
            && safe_caller_body(
                body,
                &function.sig,
                &function.locals,
                false,
                providers,
                &mut |callee| {
                    if let Some(&g) = index.get(callee) {
                        readers[g].push(i);
                        true
                    } else {
                        false
                    }
                },
            );
        reads_nothing[i] = eligible;
    }
    let mut pending: Vec<_> = (0..bodies.len()).filter(|&i| !reads_nothing[i]).collect();
    while let Some(g) = pending.pop() {
        for &f in &readers[g] {
            if reads_nothing[f] {
                reads_nothing[f] = false;
                pending.push(f);
            }
        }
    }
    for ((name, _), reads_nothing) in bodies.iter().zip(reads_nothing) {
        fns.get_mut(name).unwrap().reads_no_caller = reads_nothing;
    }
    let mut preserving = vec![true; bodies.len()];
    // `callers[g]`: functions that preserve the context only if `g` does.
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
    for (i, (name, body)) in bodies.iter().enumerate() {
        let caller = &fns[name];
        let mut depends = Vec::new();
        let mut changes = caller.generator.is_some() || caller.source.is_none();
        walk_body(body, &mut |op| match op {
            Op::TailCallIndirect(_) => changes = true,
            Op::TailCall(callee) | Op::Call(callee) => {
                let Some(&g) = index.get(callee.as_str()) else {
                    changes = true;
                    return;
                };
                let decl = &fns[callee];
                let sets_site = !caller.standard_library
                    && (decl.standard_library || decl.source.is_none())
                    && !decl.reads_no_caller;
                match op {
                    Op::TailCall(_) if sets_site => changes = true,
                    // Restored by its caller: std restores unless the callee
                    // preserves, user code whenever it sets a site.
                    Op::Call(_) if caller.standard_library || sets_site => {}
                    _ => depends.push(g),
                }
            }
            _ => {}
        });
        if changes {
            preserving[i] = false;
        }
        for g in depends {
            callers[g].push(i);
        }
    }
    let mut pending: Vec<usize> = (0..bodies.len()).filter(|&i| !preserving[i]).collect();
    while let Some(g) = pending.pop() {
        for &f in &callers[g] {
            if preserving[f] {
                preserving[f] = false;
                pending.push(f);
            }
        }
    }
    for ((name, _), preserves) in bodies.iter().zip(preserving) {
        fns.get_mut(name).unwrap().preserves_caller = preserves;
    }
    let names_sites: Vec<_> = bodies
        .iter()
        .map(|(name, body)| {
            let function = &fns[name];
            function.standard_library
                && function.generator.is_none()
                && !function.reads_no_caller
                && safe_caller_body(
                    body,
                    &function.sig,
                    &function.locals,
                    true,
                    providers,
                    &mut |callee| fns.get(callee).is_some_and(|callee| callee.reads_no_caller),
                )
        })
        .collect();
    for ((name, _), names_sites) in bodies.iter().zip(names_sites) {
        fns.get_mut(name).unwrap().names_caller_in_sites = names_sites;
    }
}

/// Whether a body reads the caller context only through its own trap
/// sites: its direct callees read no context, and it releases nothing that
/// runs compiled code. An inlined copy can then name its user call site in
/// those records
/// rather than setting the context around the body (issue #842). Runtime
/// helpers read the context only for a trap at a std site
/// (`fail_kind_at` in the runtime) and for `__caller_location`, which is not
/// among these operations.
fn safe_caller_body(
    body: &[Op],
    sig: &FnSig,
    locals: &[Ty],
    allow_traps: bool,
    providers: ProviderEffects,
    callees: &mut impl FnMut(&str) -> bool,
) -> bool {
    use crate::collection::CollectionOp as C;
    let runs_code = sig
        .inputs
        .iter()
        .map(|(_, ty)| ty)
        .chain(locals)
        .chain(&sig.outputs)
        .any(|ty| ty.release_runs_code(providers));
    if runs_code {
        return false;
    }
    let mut eligible = true;
    // Inspect the whole loop, including its condition and every nested
    // cleanup. The back edge itself neither traps nor reads the caller.
    walk_slices(body, &mut |ops| {
        for (index, op) in ops.iter().enumerate() {
            eligible &= match op {
                // A discarded byte primitive result, such as `Bytes.set`'s
                // unit, `FixedList.append`'s push, `StaticList.append`'s
                // store write, or `FixedSet.add`'s
                // `bool`; the stack value's type is otherwise unknown here.
                Op::Drop => match ops[..index]
                    .iter()
                    .rev()
                    .find(|op| !matches!(op, Op::Site(_) | Op::UseLoan(_) | Op::EndLoan(_)))
                {
                    Some(Op::Collection(C::Bytes(primitive))) => {
                        !primitive.signature().1.release_runs_code(providers)
                    }
                    Some(Op::Collection(
                        C::ListPushWithin(_)
                        | C::HashInsertWithin(_)
                        | C::SlotsGrow(_)
                        | C::SlotsTruncate(_),
                    )) => true,
                    // `StaticList.clear` discards each element it removes.
                    Some(Op::Collection(C::SlotsShrink(ty))) => !ty.release_runs_code(providers),
                    _ => false,
                },
                Op::Call(callee) | Op::TailCall(callee) => callees(callee),
                Op::Collection(C::Bytes(primitive))
                    if providers.bytes && primitive.may_call_provider() =>
                {
                    false
                }
                // View iteration advances an in-bounds counter without
                // trapping. Other integer operations may require a site.
                Op::Integer(crate::op::IntegerOp::WrappingAdd) => true,
                _ if allow_traps => primitive_reads_no_caller(op, providers),
                Op::Collection(C::Trap)
                | Op::Enum(
                    crate::sum::EnumOp::Unwrap(_) | crate::sum::EnumOp::ArithmeticValue(_),
                )
                | Op::Add
                | Op::Sub
                | Op::Mul
                | Op::FloorDiv(_)
                | Op::Modulo(_)
                | Op::Integer(_) => false,
                Op::Collection(C::Bytes(_) | C::QueryRef(_)) => {
                    !matches!(op, Op::Collection(operation) if operation.traps())
                }
                _ => primitive_reads_no_caller(op, providers),
            };
        }
    });
    eligible
}

/// Whether `op`, outside a nested body, can read the caller context only
/// through a trap site; see [`safe_caller_body`].
fn primitive_reads_no_caller(op: &Op, providers: ProviderEffects) -> bool {
    use crate::collection::CollectionOp as C;
    match op {
        Op::ReadRef(ty) => !ty.release_runs_code(providers),
        // Byte growth with possible providers was excluded above. A trap
        // passes its site record.
        Op::Collection(C::Bytes(_) | C::QueryRef(_) | C::Trap) => true,
        Op::Enum(op) => op.signature().is_some_and(|(inputs, output)| {
            inputs
                .iter()
                .chain(std::iter::once(&output))
                .all(|ty| !ty.release_runs_code(providers))
        }),
        Op::Class(op) => op.signature().is_some_and(|(inputs, output)| {
            inputs
                .iter()
                .chain(std::iter::once(&output))
                .all(|ty| !ty.release_runs_code(providers))
        }),
        // Never grows, so no allocator code runs; a full list or store traps
        // at its own site. Reading a list's length runs nothing.
        Op::Collection(
            C::ViewNew(..)
            | C::ViewLen(_)
            | C::ViewItem(..)
            | C::ListPushWithin(_)
            | C::SlotsGrow(_)
            | C::SlotsShrink(_)
            | C::SlotsTruncate(_)
            | C::ListLenRef(_)
            | C::HashLenRef(_),
        ) => true,
        // Keys hash structurally, without Plenty code. A membership test only
        // reads; an insert within capacity traps at its own site when full.
        // A plain insert reports allocation failure as its result; growth
        // may call a Plenty allocator, but only user code can be one, and its
        // traps name their own sites or the sites of its std calls. Replacing
        // a present key releases the old value and the new key, which must
        // not run code.
        Op::Collection(
            C::HashInsertWithin(ty @ (Ty::Dict(..) | Ty::Set(_)))
            | C::TryInsert(ty @ (Ty::Dict(..) | Ty::Set(_)))
            | C::SetTryInsert(ty)
            | C::Contains(ty @ (Ty::Dict(..) | Ty::Set(_))),
        ) => !ty.release_runs_code(providers),
        Op::Site(_)
        | Op::CallerSite(_)
        | Op::Loan(_)
        | Op::UseLoan(_)
        | Op::EndLoan(_)
        | Op::Access(..)
        | Op::Returning(..)
        | Op::LoadLocal(_)
        | Op::MoveLocal(_)
        | Op::StoreLocal(_)
        | Op::DropLocal(_)
        | Op::ForwardsReferences
        | Op::Try { .. }
        | Op::BorrowLocal(..)
        | Op::Reborrow(_)
        | Op::PushInt(_)
        | Op::PushBool(_)
        | Op::PushStr(_)
        | Op::PushUnit
        | Op::Proved(..)
        | Op::Add
        | Op::Sub
        | Op::Mul
        | Op::FloorDiv(_)
        | Op::Modulo(_)
        | Op::Integer(_)
        | Op::Eq
        | Op::Ne
        | Op::Lt
        | Op::Le
        | Op::Gt
        | Op::Ge
        | Op::Not
        | Op::Loop { .. }
        | Op::Match(_)
        | Op::If { .. }
        | Op::Unreachable
        | Op::Return => true,
        _ => false,
    }
}

/// Visits every operation of one function, not of the functions it defines.
fn walk_body<'a>(ops: &'a [Op], visit: &mut impl FnMut(&'a Op)) {
    walk_slices(ops, &mut |ops| ops.iter().for_each(&mut *visit));
}

/// Visits `ops` and each nested body as a whole slice, every slice before
/// the bodies nested in it.
fn walk_slices<'a>(ops: &'a [Op], visit: &mut impl FnMut(&'a [Op])) {
    let mut pending = vec![ops];
    while let Some(ops) = pending.pop() {
        visit(ops);
        for op in ops {
            match op {
                Op::Match(arms) => pending.extend(arms.iter().map(|arm| arm.body.as_ref())),
                Op::Loop { condition, body } => pending.extend([condition.as_ref(), body.as_ref()]),
                Op::If {
                    then,
                    elifs,
                    otherwise,
                } => {
                    pending.extend([then.as_ref(), otherwise.as_ref()]);
                    for arm in elifs.iter() {
                        pending.extend([arm.condition.as_ref(), arm.body.as_ref()]);
                    }
                }
                Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => pending.push(cleanup),
                Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                    pending.push(body)
                }
                _ => {}
            }
        }
    }
}

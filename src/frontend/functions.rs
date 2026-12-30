//! The whole-program function table of lowering.
//!
//! Each function name is hashed once, into a [`Symbol`]; its signature,
//! declaration and returned fields are found by that index. Separate
//! name-keyed tables cost a string hash, a key comparison and a cache miss
//! per probe once a program outgrows the caches (issues #57 and #426).
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use super::generics::Declared;
use super::*;

/// A function name's index in [`Functions`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(super) struct Symbol(u32);

#[derive(Clone, Default)]
struct Entry {
    sig: Option<Arc<FnSig>>,
    declared: Option<Declared>,
}

/// Operand probes share the enclosing function table until a specialization
/// or another write requires an isolated copy.
#[derive(Clone, Default)]
pub(super) struct Functions(Rc<FunctionTable>);

impl Deref for Functions {
    type Target = FunctionTable;

    fn deref(&self) -> &FunctionTable {
        &self.0
    }
}

impl DerefMut for Functions {
    fn deref_mut(&mut self) -> &mut FunctionTable {
        Rc::make_mut(&mut self.0)
    }
}

#[derive(Clone, Default)]
pub(super) struct FunctionTable {
    symbols: HashMap<String, Symbol>,
    entries: Vec<Entry>,
    /// Few functions return borrowed fields, so these stay out of `entries`.
    returned_fields: HashMap<Symbol, Vec<usize>>,
    /// Extra indices among the argument loans, in the concrete signature's order,
    /// beyond the declared first origin. Named-argument wrappers have their own
    /// checked bodies and indices.
    pub(super) extra_return_origins: HashMap<Symbol, Vec<usize>>,
    /// Named/default adapters that keep the arithmetic method's Result ABI.
    pub(super) arithmetic_wrappers: HashSet<Symbol>,
    /// Declared functions, counted for generated names.
    declared: usize,
}

impl Functions {
    pub(super) fn with_capacity(functions: usize) -> Self {
        Self(Rc::new(FunctionTable {
            symbols: HashMap::with_capacity_and_hasher(functions, Default::default()),
            entries: Vec::with_capacity(functions),
            ..FunctionTable::default()
        }))
    }

    pub(super) fn symbol(&self, name: &str) -> Option<Symbol> {
        self.symbols.get(name).copied()
    }

    /// The symbol of `name`, which is added if it is new.
    pub(super) fn intern(&mut self, name: &str) -> Symbol {
        if let Some(symbol) = self.symbol(name) {
            return symbol;
        }
        self.add(name.to_owned())
    }

    fn add(&mut self, name: String) -> Symbol {
        let symbol = Symbol(u32::try_from(self.entries.len()).expect("fewer than 2^32 functions"));
        self.entries.push(Entry::default());
        self.symbols.insert(name, symbol);
        symbol
    }

    pub(super) fn get(&self, name: &str) -> Option<&Arc<FnSig>> {
        self.symbol(name).and_then(|symbol| self.sig(symbol))
    }

    pub(super) fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub(super) fn insert(&mut self, name: String, sig: Arc<FnSig>) {
        let symbol = match self.symbol(&name) {
            Some(symbol) => symbol,
            None => self.add(name),
        };
        self.entries[symbol.0 as usize].sig = Some(sig);
    }

    pub(super) fn sig(&self, symbol: Symbol) -> Option<&Arc<FnSig>> {
        self.entries[symbol.0 as usize].sig.as_ref()
    }

    /// Records `sig` for a function without one; returns whether it had none.
    pub(super) fn register(&mut self, symbol: Symbol, sig: &Arc<FnSig>) -> bool {
        if self.sig(symbol).is_some() {
            return false;
        }
        self.entries[symbol.0 as usize].sig = Some(Arc::clone(sig));
        true
    }

    pub(super) fn declared(&self, name: &str) -> Option<&Declared> {
        self.symbol(name)
            .and_then(|symbol| self.declared_at(symbol))
    }

    pub(super) fn declared_at(&self, symbol: Symbol) -> Option<&Declared> {
        self.entries[symbol.0 as usize].declared.as_ref()
    }

    pub(super) fn declared_mut(&mut self, symbol: Symbol) -> Option<&mut Declared> {
        self.entries[symbol.0 as usize].declared.as_mut()
    }

    pub(super) fn declare(&mut self, symbol: Symbol, declared: Declared) {
        let table = self.deref_mut();
        let entry = &mut table.entries[symbol.0 as usize].declared;
        table.declared += usize::from(entry.is_none());
        *entry = Some(declared);
    }

    pub(super) fn lowered(&self, symbol: Symbol) -> bool {
        self.declared_at(symbol)
            .expect("a lowered function is declared")
            .lowered
    }

    pub(super) fn sig_mut(&mut self, symbol: Symbol) -> &mut Arc<FnSig> {
        self.entries[symbol.0 as usize]
            .sig
            .as_mut()
            .expect("a lowered function has a registered signature")
    }

    /// Marks a function lowered and releases its syntax tree. A function with
    /// a generator parameter keeps its tree: each frame specialization copies
    /// its declaration. Returns whether the tree was released.
    pub(super) fn complete(&mut self, symbol: Symbol, sig: &FnSig) -> bool {
        let declared = self
            .declared_mut(symbol)
            .expect("a lowered function is declared");
        declared.lowered = true;
        let release = !sig.inputs.iter().any(|(_, t)| t.unresolved_generator());
        if release {
            declared.function = None;
        }
        release
    }

    /// How many functions are declared.
    pub(super) fn declared_len(&self) -> usize {
        self.declared
    }

    pub(super) fn returned_fields(&self, name: &str) -> Option<&Vec<usize>> {
        self.returned_fields.get(&self.symbol(name)?)
    }

    pub(super) fn set_returned_fields(&mut self, symbol: Symbol, fields: Vec<usize>) {
        self.returned_fields.insert(symbol, fields);
    }

    #[cfg(test)]
    pub(super) fn deferred_symbols(&self) -> Vec<Symbol> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry
                    .declared
                    .as_ref()
                    .is_some_and(|declared| declared.deferred)
                    .then_some(Symbol(index as u32))
            })
            .collect()
    }
}

impl<Q: AsRef<str> + ?Sized> std::ops::Index<&Q> for Functions {
    type Output = Arc<FnSig>;

    fn index(&self, name: &Q) -> &Arc<FnSig> {
        self.get(name.as_ref())
            .expect("a function with a registered signature")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_operand_probes_share_the_table_and_writes_are_isolated() {
        let mut functions = Functions::default();
        let symbol = functions.intern("existing");
        let mut probe = functions.clone();
        assert_eq!(probe.intern("existing"), symbol);
        assert!(Rc::ptr_eq(&functions.0, &probe.0));

        probe.set_returned_fields(symbol, vec![1]);
        assert_eq!(probe.returned_fields("existing").unwrap(), &[1]);
        assert!(functions.returned_fields("existing").is_none());
        probe.intern("specialization");
        assert!(functions.symbol("specialization").is_none());
    }
}

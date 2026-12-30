//! Scratch state for checking contextual arguments before choosing a hook.
use super::*;

use std::{cell::RefCell, rc::Rc};

// Looking ahead can visit a short-circuit operand before its guard has
// narrowed the integer locals used by ordinary argument checking.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct OperandSite {
    node: usize,
    narrowed: Vec<(u8, crate::interval::Interval)>,
}

type Selection = (OperandSite, String, String, Type);

/// A generic item first encountered in a probe also needs its application
/// in the caller's type table for contextual constructor and result inference.
struct ItemContext {
    ty: Ty,
    applications: Vec<TypeRef>,
}

impl ItemContext {
    fn new(ty: Ty, aliases: &TypeAliases, at: &Token) -> Self {
        fn collect(mut reference: TypeRef, aliases: &TypeAliases, applications: &mut Vec<TypeRef>) {
            let nominal = reference
                .concrete
                .as_deref()
                .and_then(|ty| aliases.data.arguments(ty));
            if let Some((name, args)) = nominal {
                reference.name = Some(name);
                reference.args = args
                    .iter()
                    .map(|arg| arg.reference(&reference.at))
                    .collect();
                for arg in &reference.args {
                    collect(arg.clone(), aliases, applications);
                }
                applications.push(reference);
            } else {
                for arg in reference.args {
                    collect(arg, aliases, applications);
                }
            }
        }
        let mut applications = Vec::new();
        collect(generics::type_ref(&ty, at), aliases, &mut applications);
        Self { ty, applications }
    }

    fn resolve(&self, aliases: &TypeAliases) -> Result<Ty> {
        // Children precede their parents. Instances are interned by the
        // live table, including numeric newtypes with phantom arguments.
        let mut ty = self.ty.clone();
        for application in &self.applications {
            let instance = aliases.instantiate(application)?;
            if self.ty == instance {
                ty = instance;
            }
        }
        Ok(ty)
    }
}

/// A probe may check the same inner operator under several outer parameter
/// types. Its hook selection is independent of the outer result context.
/// Admit only nodes of the live operand reached through expressions
/// in this lexical scope. A comprehension gets a child memo per expected
/// type, since that type can change the types of its loop bindings.
/// Generated or cloned syntax has different addresses and never hits.
#[derive(Default)]
pub(super) struct Memo {
    nodes: HashSet<usize>,
    comprehensions: RefCell<HashMap<(usize, Type), Rc<Memo>>>,
    standalone: RefCell<HashMap<OperandSite, Type>>,
    expected: RefCell<HashMap<(OperandSite, Ty), bool>>,
    iteration_items: RefCell<HashMap<OperandSite, Rc<ItemContext>>>,
    selected: RefCell<HashMap<Selection, Option<String>>>,
}

impl Memo {
    pub(super) fn for_operand(root: &Expr) -> Rc<Self> {
        Self::for_nodes(vec![root])
    }

    fn for_nodes(mut todo: Vec<&Expr>) -> Rc<Self> {
        let mut memo = Self::default();
        while let Some(expr) = todo.pop() {
            memo.nodes.insert(expr as *const Expr as usize);
            match &expr.kind {
                Expression::Group(e)
                | Expression::Try(e)
                | Expression::ClassReady(_, e)
                | Expression::Member(e, ..)
                | Expression::NamedArgument(_, e)
                | Expression::Unary(_, e) => todo.push(e),
                Expression::Tuple(args)
                | Expression::Constructor(_, args)
                | Expression::Call(_, args)
                | Expression::GenericCall(_, _, args) => todo.extend(args),
                Expression::Conditional { condition, yes, no } => {
                    todo.extend([condition.as_ref(), yes, no])
                }
                Expression::Invoke(base, args)
                | Expression::Method(base, _, args, _)
                | Expression::GenericMethod(base, _, _, args, _) => {
                    todo.push(base);
                    todo.extend(args);
                }
                Expression::Index(a, b) | Expression::Binary(_, a, b) => {
                    todo.extend([a.as_ref(), b])
                }
                Expression::Slice(base, bounds) => {
                    todo.push(base);
                    todo.extend(bounds.iter());
                }
                Expression::Collection {
                    entries, clauses, ..
                } => {
                    // Comprehension bindings can depend on the candidate type.
                    if clauses.is_empty() {
                        for (key, value) in entries {
                            todo.push(key);
                            todo.extend(value);
                        }
                    }
                }
                Expression::Format(format) => todo.extend(format.operands()),
                Expression::Match(subject, _) => todo.push(subject),
                // Separate bodies, unresolved syntax, and leaves.
                Expression::Anonymous(_)
                | Expression::Checked(..)
                | Expression::Block(_)
                | Expression::Ambiguous { .. }
                | Expression::GenericValue(..)
                | Expression::ClassNew(_)
                | Expression::Type(_)
                | Expression::Number(_)
                | Expression::Decimal(_)
                | Expression::Text(_)
                | Expression::Bytes(_)
                | Expression::Bool(_)
                | Expression::Unit
                | Expression::Name(_) => {}
            }
        }
        Rc::new(memo)
    }

    pub(super) fn comprehension(&self, expr: &Expr, expected: &Type) -> Option<Rc<Self>> {
        let Expression::Collection {
            entries, clauses, ..
        } = &expr.kind
        else {
            return None;
        };
        if clauses.is_empty() || !self.contains(expr) {
            return None;
        }
        let key = (expr as *const Expr as usize, expected.clone());
        Some(
            self.comprehensions
                .borrow_mut()
                .entry(key)
                .or_insert_with(|| {
                    let mut nodes = Vec::new();
                    for clause in clauses {
                        match clause {
                            Clause::For(_, e) | Clause::If(e) => nodes.push(e),
                            Clause::Unpack(_, targets, e) => {
                                nodes.push(e);
                                nodes.extend(targets);
                            }
                        }
                    }
                    for (key, value) in entries {
                        nodes.push(key);
                        nodes.extend(value);
                    }
                    Self::for_nodes(nodes)
                })
                .clone(),
        )
    }

    pub(super) fn contains(&self, operand: &Expr) -> bool {
        self.nodes.contains(&(operand as *const Expr as usize))
    }

    pub(super) fn selection(
        &self,
        site: OperandSite,
        owner: &str,
        hook: &str,
        actual: Option<&Ty>,
        resolve: impl FnOnce() -> Result<Option<String>>,
    ) -> Result<Option<String>> {
        let key = (site, owner.to_owned(), hook.to_owned(), actual.cloned());
        if let Some(selected) = self.selected.borrow().get(&key) {
            return Ok(selected.clone());
        }
        let selected = resolve()?;
        self.selected.borrow_mut().insert(key, selected.clone());
        Ok(selected)
    }
}

impl Lower<'_> {
    pub(super) fn with_operand_memo<R>(
        &mut self,
        memo: Rc<Memo>,
        check: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self.operand_memo.replace(memo);
        let result = check(self);
        self.operand_memo = previous;
        result
    }

    pub(super) fn memo_for_operand(&self, operand: &Expr) -> Rc<Memo> {
        self.operand_memo
            .as_ref()
            .filter(|memo| memo.contains(operand))
            .cloned()
            .unwrap_or_else(|| Memo::for_operand(operand))
    }

    pub(super) fn operand_site(&self, operand: &Expr) -> OperandSite {
        let mut narrowed: Vec<_> = self
            .narrowed
            .iter()
            .map(|(&slot, &interval)| (slot, interval))
            .collect();
        narrowed.sort_unstable_by_key(|&(slot, _)| slot);
        OperandSite {
            node: operand as *const Expr as usize,
            narrowed,
        }
    }

    pub(super) fn standalone_operand_type(&self, operand: &Expr) -> Type {
        let memo = self.memo_for_operand(operand);
        let key = self.operand_site(operand);
        if let Some(ty) = memo.standalone.borrow().get(&key) {
            return ty.clone();
        }
        let ty = self.with_operand_probe(&memo, |probe| probe.value(operand, &mut Vec::new()).ok());
        memo.standalone.borrow_mut().insert(key, ty.clone());
        ty
    }

    /// Whether this operand produces exactly the expected type in that context.
    /// A nested explicit sum can appear in both a source probe and real lowering.
    pub(super) fn produces_expected(&self, operand: &Expr, expected: &Ty) -> bool {
        let memo = self.memo_for_operand(operand);
        let key = (self.operand_site(operand), expected.clone());
        if let Some(result) = memo.expected.borrow().get(&key) {
            return *result;
        }
        let fits = self.with_operand_probe(&memo, |probe| {
            probe
                .expr_expected(operand, Some(expected.clone()), &mut Vec::new())
                .ok()
                .flatten()
                .as_ref()
                == Some(expected)
        });
        memo.expected.borrow_mut().insert(key, fits);
        fits
    }

    /// Discover a source's item without emitting its effects before a named
    /// start. Share the result across nested probes and real lowering.
    pub(super) fn inferred_iteration_item(
        &self,
        source: &Expr,
        item: impl FnOnce(&mut Lower) -> Result<Ty>,
    ) -> Result<Ty> {
        let memo = self.memo_for_operand(source);
        let key = self.operand_site(source);
        if let Some(context) = memo.iteration_items.borrow().get(&key) {
            return context.resolve(self.aliases);
        }
        let context = self.with_operand_probe(&memo, |probe| {
            let ty = item(probe)?;
            Ok::<_, Box<dyn Error>>(Rc::new(ItemContext::new(ty, probe.aliases, &source.at)))
        })?;
        let ty = context.resolve(self.aliases)?;
        memo.iteration_items.borrow_mut().insert(key, context);
        Ok(ty)
    }

    /// Contextual operands must pass the same lowering as the real argument.
    /// Isolate the discarded operations, loans, specializations and IDE events.
    pub(super) fn with_operand_probe<R>(
        &self,
        memo: &Rc<Memo>,
        check: impl FnOnce(&mut Lower) -> R,
    ) -> R {
        #[cfg(test)]
        tests::PROBES.update(|n| n + 1);
        let aliases = self.aliases.for_operand_probe();
        let mut probe = Lower {
            operand_memo: Some(Rc::clone(memo)),
            pipeline: self.pipeline.clone(),
            joins: self.joins.clone(),
            function_name: self.function_name.clone(),
            symbol: self.symbol,
            bare_self_receiver: self.bare_self_receiver,
            init_fields: self.init_fields.clone(),
            source_tail: self.source_tail.clone(),
            tail_candidates: self.tail_candidates.clone(),
            closure_loans: self.closure_loans.clone(),
            captures: self.captures.clone(),
            postfix_tries: self.postfix_tries.clone(),
            heap: &mut self.heap.clone(),
            sigs: &mut self.sigs.clone(),
            generics: &mut self.generics.clone(),
            aliases: &aliases,
            access: self.access,
            names: self.names.clone(),
            function_places: self.function_places.clone(),
            function_initializers: self.function_initializers.clone(),
            locals: self.locals.clone(),
            parameters: self.parameters,
            return_type: self.return_type.clone(),
            loop_steps: self.loop_steps.clone(),
            loop_scopes: self.loop_scopes.clone(),
            checked: self.checked.clone(),
            checked_value_tail: self.checked_value_tail,
            branch_value_tail: self.branch_value_tail,
            method_depth: self.method_depth,
            expected_method: self.expected_method.clone(),
            propagated: self.propagated.clone(),
            open_operand: self.open_operand,
            indexed_lists: self.indexed_lists.clone(),
            range_stop: self.range_stop.clone(),
            yield_type: self.yield_type.clone(),
            loans: self.loans.clone(),
            reference_locals: self.reference_locals.clone(),
            view_holders: self.view_holders.clone(),
            absent_referents: self.absent_referents.clone(),
            literal_holders: self.literal_holders.clone(),
            parameter_referents: self.parameter_referents.clone(),
            referent_parameters: self.referent_parameters.clone(),
            generator_items: self.generator_items.clone(),
            item_referents: self.item_referents.clone(),
            held_origins: self.held_origins.clone(),
            holders: self.holders.clone(),
            branch_joins: self.branch_joins.clone(),
            branch_adapter: self.branch_adapter,
            shared_dictionary_values: self.shared_dictionary_values.clone(),
            expression_temps: self.expression_temps.clone(),
            observations: self.observations.clone(),
            spare_operands: self.spare_operands.clone(),
            interval: self.interval.clone(),
            slot_intervals: self.slot_intervals.clone(),
            narrowed: self.narrowed.clone(),
            comparisons: self.comparisons.clone(),
            connectives: self.connectives.clone(),
            accessors: self.accessors.clone(),
            contexts: self.contexts.clone(),
            scratch_calls: Vec::new(),
            return_origin: self.return_origin,
            returned_sources: self.returned_sources.clone(),
            slot_names: self.slot_names.clone(),
            value_origins: self.value_origins.clone(),
            collection_ends: self.collection_ends.clone(),
            site: self.site.clone(),
            forwarded: self.forwarded.clone(),
        };
        ide::without_recording(|| check(&mut probe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! { pub(super) static PROBES: Cell<usize> = const { Cell::new(0) }; }

    #[test]
    fn lower_ranked_overloads_do_not_add_operand_probes() {
        let probes = |extra: &str| {
            let source = format!(
                r#"
class V:
    def __add__(self, x: &V) -> bool:
        True
    def __add__(self, x: bool) -> bool:
        False
{extra}
def main() -> ():
    v = V()
    print(v + v).unwrap()
"#
            );
            PROBES.set(0);
            compile(&source, &mut Heap::default()).unwrap();
            PROBES.get()
        };
        assert_eq!(
            probes("    def __add__(self, x: str) -> bool:\n        False"),
            probes("")
        );
    }

    #[test]
    fn a_lower_ranked_candidate_between_two_exact_matches_preserves_the_tie() {
        let source = r#"
class V:
    def __add__(self, x: i64) -> bool:
        True
    def __add__(self, x: bool) -> bool:
        False
    def __add__(self, x: &i64) -> bool:
        True
def main() -> ():
    n = 1
    print(V() + n).unwrap()
"#;
        let error = compile(source, &mut Heap::default())
            .err()
            .expect("ambiguous call");
        assert!(error.to_string().contains("ambiguous overload"), "{error}");
    }

    #[test]
    fn nested_sums_reuse_source_probes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.plenty");
        for call in [
            "math.sum[u8](one({x}))",
            "math.sum(start=0, items=one({x}))",
        ] {
            let count = |depth| {
                let mut expression = "1u8".to_owned();
                for _ in 0..depth {
                    expression = call.replace("{x}", &expression) + ".unwrap()";
                }
                std::fs::write(&path, format!(
                    "import std.math as math\ndef one[T](x: T) -> list[T]:\n    [x].unwrap()\ndef main() -> ():\n    print({expression}).unwrap()\n"
                )).unwrap();
                PROBES.set(0);
                crate::check_file(&path, None).unwrap();
                PROBES.get()
            };
            let baseline = count(0);
            let short = count(4) - baseline;
            let long = count(8) - baseline;
            assert!(
                short > 0 && long <= 3 * short,
                "{call}: {short} and {long} probes"
            );
        }
    }

    #[test]
    fn nested_operators_reuse_probes_across_expression_forms() {
        for form in [
            "w + ident(~({e}))",
            "w + ident(ok({e})?)",
            "w + ident([{e}].unwrap()[0])",
            "ident({e}) + ident(W())",
            "w + ident(True and ({e}))",
            "w + ident([{e} for i in range(1)].unwrap()[0])",
        ] {
            let count = |depth| {
                let mut expression = if form.contains("True and") {
                    "True"
                } else {
                    "1"
                }
                .to_owned();
                for _ in 0..depth {
                    expression = form.replace("{e}", &expression);
                }
                let source = format!(
                    r#"
def ident[T](x: T) -> T:
    x
def ok(x: i64) -> Result[i64, AllocError]:
    Ok(x)
class W:
    def __add__(self, x: i64) -> i64:
        x
    def __add__(self, x: bool) -> bool:
        x
    def __radd__(self, x: i64) -> i64:
        x
    def __radd__(self, x: bool) -> i64:
        0
def main() -> Result[(), IoError | AllocError]:
    w = W()
    print({expression})?
    Ok(())
"#
                );
                PROBES.set(0);
                compile(&source, &mut Heap::default()).unwrap();
                PROBES.get()
            };
            let short = count(4);
            let long = count(8);
            assert!(
                short > 0 && long <= short * 3,
                "{form}: {short} probes at depth 4, {long} at depth 8"
            );
        }
    }
}

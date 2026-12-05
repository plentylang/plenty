//! Scratch state for checking contextual arguments before choosing a hook.
use super::*;

use std::{cell::RefCell, rc::Rc};

type Selection = (usize, String, String, Type);

/// A probe may check the same inner operator under several outer parameter
/// types. Its hook selection is independent of the outer result context.
/// Admit only nodes of the live operand reached through expressions
/// in this lexical scope. In particular a comprehension introduces
/// bindings and gets a separate memo. Each conditional arm has its own
/// syntax nodes and inherits the enclosing lexical scope.
/// Generated or cloned syntax has different addresses and never hits.
#[derive(Default)]
pub(super) struct Memo {
    nodes: HashSet<usize>,
    selected: RefCell<HashMap<Selection, Option<String>>>,
}

impl Memo {
    pub(super) fn for_operand(root: &Expr) -> Rc<Self> {
        let mut memo = Self::default();
        let mut todo = vec![root];
        while let Some(expr) = todo.pop() {
            memo.nodes.insert(expr as *const Expr as usize);
            match &expr.kind {
                Expression::Group(e) | Expression::NamedArgument(_, e) => todo.push(e),
                Expression::Tuple(args)
                | Expression::Call(_, args)
                | Expression::GenericCall(_, _, args) => todo.extend(args),
                Expression::Conditional { condition, yes, no } => {
                    todo.extend([condition.as_ref(), yes, no])
                }
                Expression::Method(base, _, args, _) => {
                    todo.push(base);
                    todo.extend(args);
                }
                Expression::Binary(op, a, b) if !matches!(op.as_str(), "and" | "or") => {
                    todo.push(a);
                    todo.push(b);
                }
                _ => {}
            }
        }
        Rc::new(memo)
    }

    pub(super) fn contains(&self, operand: &Expr) -> bool {
        self.nodes.contains(&(operand as *const Expr as usize))
    }

    pub(super) fn selection(
        &self,
        operand: &Expr,
        owner: &str,
        hook: &str,
        actual: Option<&Ty>,
        resolve: impl FnOnce() -> Result<Option<String>>,
    ) -> Result<Option<String>> {
        let key = (
            operand as *const Expr as usize,
            owner.to_owned(),
            hook.to_owned(),
            actual.cloned(),
        );
        if let Some(selected) = self.selected.borrow().get(&key) {
            return Ok(selected.clone());
        }
        let selected = resolve()?;
        self.selected.borrow_mut().insert(key, selected.clone());
        Ok(selected)
    }
}

impl Lower<'_> {
    /// Contextual operands must pass the same lowering as the real argument.
    /// Isolate the discarded operations, loans, specializations and IDE events.
    pub(super) fn with_operand_probe<R>(
        &self,
        memo: &Rc<Memo>,
        check: impl FnOnce(&mut Lower) -> R,
    ) -> R {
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
            absent_referents: self.absent_referents.clone(),
            parameter_referents: self.parameter_referents.clone(),
            generator_items: self.generator_items.clone(),
            item_referents: self.item_referents.clone(),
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
            return_origin: self.return_origin,
            slot_names: self.slot_names.clone(),
            value_origins: self.value_origins.clone(),
            collection_ends: self.collection_ends.clone(),
            site: self.site.clone(),
            forwarded: self.forwarded.clone(),
        };
        ide::without_recording(|| check(&mut probe))
    }
}

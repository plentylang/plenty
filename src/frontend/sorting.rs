//! Sorting helpers are ordinary Plenty functions, specialized through the same
//! callable and loan checks as user code. Only total key comparison is intrinsic.
use super::*;

const KEY_OF: &str = include_str!("sorting.plenty");

impl Lower<'_> {
    /// Register `source`'s one function as template `name`; callers specialize it
    /// with ordinary generic calls.
    pub(super) fn plenty_helper(&mut self, name: &str, source: &str) -> Result<()> {
        if !self.generics.templates.contains_key(name) {
            let mut function = modules::generated_interface(source)?.functions.remove(0);
            function.name = name.into();
            self.generics.validate_template(&function, self.aliases)?;
            self.generics.retention.keep(&function.body);
            self.generics
                .templates
                .insert(name.into(), Arc::new(function));
        }
        Ok(())
    }

    fn reverse_argument(args: &[Expr], at: &Token) -> Expr {
        args.first().cloned().unwrap_or_else(|| Expr {
            at: at.clone(),
            kind: Expression::Bool(false),
        })
    }

    pub(super) fn list_sort(
        &mut self,
        base: &Expr,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if args.len() > 1 {
            return Err(base
                .at
                .error("sort takes no arguments or one descending bool"));
        }
        let descending = Self::reverse_argument(args, &base.at);
        let actual = self.value(&descending, ops)?;
        self.same(Some(actual), Some(Ty::Bool), &descending.at)?;
        let slot = self.slot(Ty::Bool, &descending.at)?;
        ops.push(Op::StoreLocal(slot));
        let ty = classes::unbox(self.place_type(base).expect("list place"));
        let Ty::List(element) = &ty else {
            unreachable!()
        };
        if !element.is_orderable() {
            return Err(base.at.error(format!(
                "sort does not order {element} elements; it orders integers, floats, str, types with `__cmp__`, and tuples of those"
            )));
        }
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::MoveLocal(slot));
        ops.push(Op::Collection(CollectionOp::ListSort(ty)));
        ops.push(Op::Drop);
        ops.push(Op::UseLoan(loan));
        Ok(None)
    }

    /// `base.sort_by_key(key, descending)` or its stable form, for a list
    /// place or an exclusive slice view (issue #886).
    pub(super) fn key_sort_call(
        &mut self,
        base: &Expr,
        args: &[Expr],
        at: &Token,
        method: &str,
        workspace: Option<&Expr>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let stable = method != "sort_by_key";
        if !(1..=2).contains(&args.len()) {
            return Err(at.error(format!(
                "{method} takes a key callback and an optional descending bool"
            )));
        }
        let view = self.list_view_type(base);
        let element = match &view {
            Some(Ty::View(element, _)) => element.clone(),
            _ => match classes::unbox(self.place_type(base).expect("list place")) {
                Ty::List(element) => element,
                _ => unreachable!(),
            },
        };
        if element.shared_list_element() {
            return Err(at.error(format!(
                "{method} is not supported on a list of borrowed views; use `sort()` or `sorted()`, or copy the values to sort by key"
            )));
        }
        // A closure literal is lowered into a hidden local first, so it
        // passes the same way as a stored closure.
        let mut args = args.to_vec();
        if let Expression::Anonymous(function) = &ungroup(&args[0]).kind {
            let ty = self.closure_value(function, &args[0].at, ops)?;
            let slot = self.slot(ty.clone(), &args[0].at)?;
            ops.push(Op::StoreLocal(slot));
            let name = format!("<sort key {slot}>");
            self.bind(
                name.clone(),
                Local {
                    slot,
                    ty,
                    mutable: false,
                },
            );
            args[0] = Expr {
                at: args[0].at.clone(),
                kind: Expression::Name(name),
            };
        }
        let args = &args[..];
        let mut callback = self
            .expression_type_hint(&args[0])
            .or_else(|| self.place_type(&args[0]))
            .ok_or_else(|| {
                args[0].at.error(format!(
                    "{method} requires a key callback: a function or closure"
                ))
            })?;
        while let Ty::Ref(inner, _) = callback {
            callback = (*inner).clone();
        }
        if let Ty::Closure(closure) = &callback
            && closure.mutable
        {
            return Err(args[0].at.error(format!(
                "{method} requires a shared-call key; this closure is mutable because it changes a `mut` capture"
            )));
        }
        if let Ty::BoxedCallable(_, mode) = &callback
            && *mode != crate::op::BoxedMode::Shared
        {
            return Err(args[0].at.error(format!(
                "{method} requires a shared-call key; use a BoxedCallable, not a {}",
                mode.name()
            )));
        }
        let sig = callables::signature(&callback).ok_or_else(|| {
            args[0]
                .at
                .error(format!("{method} requires a key callback"))
        })?;
        if sig.inputs != [Ty::Ref(element.clone(), false)] {
            return Err(args[0]
                .at
                .error(format!("{method} callback must take &{element}")));
        }
        let output = sig.output.clone().ok_or_else(|| {
            args[0].at.error(format!(
                "{method} callback must return an ordered key or Result[key, E]"
            ))
        })?;
        let (key, error) = match &output {
            Ty::Enum(result) if result.is_result() => (
                result.get().variants[0].fields[0].clone(),
                Some(result.get().variants[1].fields[0].clone()),
            ),
            _ => (output.clone(), None),
        };
        if !key.is_orderable() {
            return Err(args[0].at.error(format!("{method} callback must return an integer, float, str, type with `__cmp__`, or tuple of those, optionally in Result[key, E]")));
        }
        let descending = Self::reverse_argument(&args[1..], at);
        // A view is already the exclusive reference the sort takes.
        let receiver = if view.is_some() {
            base.clone()
        } else {
            Expr {
                at: base.at.clone(),
                kind: Expression::Unary("&mut".into(), Box::new(base.clone())),
            }
        };
        let mut operands = vec![receiver, args[0].clone(), descending];
        if stable
            && workspace.is_none()
            && let Some(policy) = self.scoped_policy(at)
        {
            // Both list and view calls now have an exclusive receiver and
            // a typed key. The B13 method supplies only the temporary space.
            return self.method(&policy, method, &operands, ops);
        }
        operands.extend(workspace.cloned());
        if method == "sort_by_cached_key" {
            // Decorate once and use ordinary total tuple sorting. The key call
            // and storage choice specialize independently, before type checking.
            let name = format!(
                "__plenty_cached_sort_{}_{}",
                error.is_some(),
                workspace.is_some()
            );
            let mut types = vec![
                Argument::Type((*element).clone()),
                Argument::Type(key),
                Argument::Type(match &error {
                    Some(e) => crate::sum::anonymous(vec![crate::sum::alloc_error(), e.clone()]),
                    None => crate::sum::alloc_error(),
                }),
                Argument::Type(output),
                Argument::Type(callback),
            ];
            let (provider, workspace, empty) = if let Some(owner) = workspace {
                let mut ty = self.place_type(owner).expect("allocator receiver");
                if let Ty::Ref(inner, _) = ty {
                    ty = (*inner).clone();
                }
                types.push(Argument::Type(ty));
                (
                    ", W",
                    ", workspace: &W",
                    "workspace.list_with_capacity[(K, i64)](0)",
                )
            } else {
                ("", "", "[]")
            };
            let source = format!(
                include_str!("cached_sort.plenty"),
                provider = provider,
                workspace = workspace,
                empty = empty,
                propagate = if error.is_some() { "?" } else { "" }
            );
            self.plenty_helper(&name, &source)?;
            let sort_name = self.specialize(&name, types, at)?;
            return self.call_named(&sort_name, &operands, at, ops);
        }
        self.plenty_helper("__plenty_key_of", KEY_OF)?;
        let key_of = self.specialize(
            "__plenty_key_of",
            vec![
                Argument::Type((*element).clone()),
                Argument::Type(output),
                Argument::Type(callback),
            ],
            at,
        )?;
        // The runtime sorts the rows and calls back into the generated
        // adapter, so elements move without per-access calls or refcounting.
        let receiver = if view.is_some() { "_view" } else { "" };
        let sort_name = if workspace.is_some() {
            format!("{key_of}{receiver}_selected_stable_sort")
        } else if stable {
            format!("{key_of}{receiver}_stable_sort")
        } else {
            format!("{key_of}{receiver}_sort")
        };
        if !self.sigs.contains_key(&sort_name) {
            let callback = self.sigs[&key_of].inputs[0].1.clone();
            let list = if view.is_some() {
                Ty::View(element.clone(), true)
            } else {
                Ty::List(element.clone())
            };
            let items = if view.is_some() {
                list.clone()
            } else {
                Ty::Ref(Ty::arc(list.clone()), true)
            };
            let sig = Arc::new(crate::op::FnSig {
                inputs: [
                    ("items".into(), items),
                    ("key".into(), callback.clone()),
                    ("descending".into(), Ty::Bool),
                ]
                .into_iter()
                .chain(
                    workspace.map(|_| ("workspace".into(), crate::collection::allocator_handle())),
                )
                .collect(),
                outputs: crate::collection::key_sort_output(stable, error.as_ref())
                    .into_iter()
                    .collect(),
            });
            let sort = crate::collection::KeySort {
                adapter: format!("{key_of}_order"),
                key_of,
                list,
                callback,
                key,
                error: error.clone(),
                stable,
                selected_workspace: workspace.is_some(),
            };
            self.sigs.insert(sort_name.clone(), sig.clone());
            let mut body = vec![Op::LoadLocal(0), Op::LoadLocal(1), Op::LoadLocal(2)];
            if workspace.is_some() {
                body.push(Op::LoadLocal(3));
            }
            body.push(Op::Collection(CollectionOp::ListSortBy(Arc::new(sort))));
            if !stable && error.is_none() {
                body.push(Op::Drop);
            }
            body.push(Op::Return);
            self.generics.compiled.push(Op::DefineFn(
                sort_name.clone(),
                Box::new(CompiledFn {
                    location: None,
                    origins: Arc::default(),
                    generator: None,
                    sig,
                    doc: "".into(),
                    locals: Arc::default(),
                    body: body.into(),
                }),
            ));
        }
        self.call_named(&sort_name, &operands, at, ops)
    }

    /// `sorted` copies a list; a view has no owned copy to return, so the
    /// diagnostic names the copy or the in-place sort.
    fn sorted_view_message(exclusive: bool) -> String {
        let in_place = if exclusive {
            "; or sort the view in place with `v.sort()`"
        } else {
            ""
        };
        format!(
            "sorted takes a list, not a slice view: copy the view with `list(v)?` and sort the copy{in_place}"
        )
    }

    pub(super) fn sorted(&mut self, args: &[Expr], at: &Token, ops: &mut Vec<Op>) -> Result<Type> {
        if !(1..=2).contains(&args.len()) {
            return Err(at.error("sorted takes a list and an optional descending bool; use sort_by_key on the copied list for key ordering"));
        }
        if let Some(Ty::View(_, exclusive)) = self.list_view_type(&args[0]) {
            return Err(at.error(Self::sorted_view_message(exclusive)));
        }
        // Reject non-orderable elements here; otherwise the helper's body
        // reports them as a rejected instantiation of an internal name.
        let mut list = match &ungroup(&args[0]).kind {
            Expression::Unary(op, place) if op == "&" || op == "&mut" => self
                .place_type(place)
                .or_else(|| self.expression_type_hint(place))
                .or_else(|| self.standalone_operand_type(place)),
            _ => self
                .expression_type_hint(&args[0])
                .or_else(|| self.standalone_operand_type(&args[0])),
        };
        while let Some(Ty::Ref(inner, _)) = list {
            list = Some((*inner).clone());
        }
        let list = list.map(classes::unbox);
        if let Some(Ty::List(element)) = &list
            && !element.is_orderable()
        {
            return Err(at.error(format!(
                    "sorted does not order {element} elements; it orders integers, floats, str, types with `__cmp__`, and tuples of those"
                )));
        }
        let descending = Self::reverse_argument(&args[1..], at);
        if list.as_ref().is_some_and(Ty::is_view_list) {
            let arg = ungroup(&args[0]);
            let place = match &arg.kind {
                Expression::Unary(op, inner) if op == "&" || op == "&mut" => inner.as_ref(),
                _ => arg,
            };
            let (ty, loans) = self.observe(arg, ops)?;
            let desc = self.value(&descending, ops)?;
            self.same(Some(desc), Some(Ty::Bool), &descending.at)?;
            let desc_slot = self.slot(Ty::Bool, &descending.at)?;
            ops.push(Op::StoreLocal(desc_slot));
            let result = crate::sum::result(ty.clone(), crate::sum::alloc_error());
            self.emit_factory(CollectionOp::TryCopy(ty.clone()), &result, at, ops)?;
            Self::end_reads(loans.clone(), ops);
            let copied_slot = self.slot(result.clone(), at)?;
            ops.push(Op::StoreLocal(copied_slot));
            let Ty::Enum(result_enum) = result.clone() else {
                unreachable!()
            };
            let ok_slot = self.slot(ty.clone(), at)?;
            let ok_body = vec![
                Op::MoveLocal(copied_slot),
                Op::Enum(crate::sum::EnumOp::Take(result_enum.clone(), 0, 0)),
                Op::StoreLocal(ok_slot),
                Op::LoadLocal(ok_slot),
                Op::MoveLocal(desc_slot),
                Op::Collection(CollectionOp::ListSort(ty.clone())),
                Op::Drop,
                Op::MoveLocal(ok_slot),
                Op::Enum(crate::sum::EnumOp::New(result_enum.clone(), 0)),
            ];
            let err_body = vec![Op::MoveLocal(copied_slot)];
            ops.push(Op::BorrowLocal(copied_slot, false));
            ops.push(Op::Enum(crate::sum::EnumOp::TagRef(result_enum, false)));
            ops.push(Op::PushInt(Value::I64(0)));
            ops.push(Op::Eq);
            ops.push(branch(ok_body, err_body));
            self.view_list_origin(place, &loans, at, ops)?;
            return Ok(Some(result));
        }
        let call =
            |this: &mut Self, helper: &str, source: &str, operands: &[Expr], ops: &mut Vec<Op>| {
                this.plenty_helper(helper, source)?;
                this.generic_call(helper, None, operands, at, ops)
                    .map_err(|error| {
                        at.error(format!(
                            "sorted requires a list and an optional descending bool: {}",
                            error.to_string().replace(helper, "sorted")
                        ))
                    })
            };
        if let Some(policy) = self.scoped_policy(at) {
            return call(
                self,
                "__plenty_sorted_in",
                "def sorteditems[A, T](out: &A, items: &list[T], descending: bool) -> Result[list[T], AllocError]:\n    mut result = out.copy(items)?\n    result.sort(descending)\n    Ok(result)\n",
                &[policy, args[0].clone(), descending],
                ops,
            );
        }
        call(
            self,
            "__plenty_sorted",
            "def sorteditems[T](items: &list[T], descending: bool) -> Result[list[T], AllocError]:\n    mut result = copy(items)?\n    result.sort(descending)\n    Ok(result)\n",
            &[args[0].clone(), descending],
            ops,
        )
    }
}

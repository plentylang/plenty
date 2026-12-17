use super::*;

// Only decimal literals allow an exact update. A dynamic pop keeps the
// union. An update through a computed place could itself mutate the owner.
fn index(e: &Expr) -> Option<i64> {
    match &ungroup(e).kind {
        E::Number(n) => n.parse().ok(),
        E::Unary(op, inner) if op == "-" => index(inner)?.checked_neg(),
        _ => None,
    }
}

impl Frame<'_, '_> {
    fn fresh(&mut self, policy: &Dependencies, at: &Token) -> Value {
        if !policy.is_empty() {
            self.checker.require_policy();
        }
        Value::fresh(policy, at)
    }

    /// Only known affine values lose the source obligation. In particular,
    /// an owned use of a string can leave two shares needing cleanup.
    pub(super) fn consume(
        &mut self,
        e: &Expr,
        state: &mut State,
        policy: &Dependencies,
    ) -> Result<Value> {
        let value = self.expr(e, state, policy)?;
        if value.moves() {
            match &ungroup(e).kind {
                E::Name(name) => state.local(name, &e.at)?.value = Value::default(),
                E::Member(base, field, _) if let E::Name(name) = &ungroup(base).kind => {
                    if let Shape::Fields(fields) = &mut state.local(name, &e.at)?.value.shape {
                        fields.remove(field);
                    }
                }
                _ => {}
            }
        }
        Ok(value)
    }

    pub(super) fn expr(
        &mut self,
        e: &Expr,
        state: &mut State,
        policy: &Dependencies,
    ) -> Result<Value> {
        let at = &e.at;
        let empty = Value::default();
        match &e.kind {
            E::Number(_) => Ok(Value::number()),
            E::Text(_) | E::Bytes(_) | E::Bool(_) | E::Unit | E::Type(_) => Ok(empty),
            E::Name(name) => {
                let Some(slot) = state.get(name) else {
                    if self.checker.functions.contains_key(name) {
                        return Err(unsupported(at, "a function value or callback"));
                    }
                    return Ok(empty);
                };
                if self
                    .function
                    .inputs
                    .iter()
                    .any(|(n, t)| n == name && t.name.as_deref() == Some("&mut"))
                {
                    return Err(unsupported(at, "aliasing a mutable argument"));
                }
                if slot.arena.is_some() {
                    return Err(at.error(format!("cannot transfer allocator `{name}` here: move it to a local binding or use `with use(&{name})`; aggregates and retained handle conversions are unsupported")));
                }
                Ok(slot.value.clone())
            }
            E::Group(inner) => self.expr(inner, state, policy),
            E::Unary(op, inner) if op == "&" && matches!(ungroup(inner).kind, E::Slice(..)) => {
                let E::Slice(base, bounds) = &ungroup(inner).kind else {
                    unreachable!()
                };
                let source = self.expr(base, state, policy)?;
                for bound in bounds.iter() {
                    self.expr(bound, state, policy)?;
                }
                Ok(Value::opaque(source.all()))
            }
            E::Unary(op, inner) if op != "&mut" => {
                let v = self.expr(inner, state, policy)?;
                if op == "-" {
                    self.failure(state, empty, at)?;
                }
                Ok(v)
            }
            E::Try(inner) => self.attempt(inner, state, policy, true),
            E::Call(f, args) | E::GenericCall(f, _, args) => {
                self.call(f, args, state, policy, at, None)
            }
            E::Method(..) | E::GenericMethod(..) => self.method(e, state, policy, None),
            E::Member(base, field, _) => Ok(self.expr(base, state, policy)?.field(field)),
            E::Index(base, index) => {
                let value = self.expr(base, state, policy)?;
                self.expr(index, state, policy)?;
                Ok(Value::opaque(if value.list() {
                    value.contents()
                } else {
                    value.all()
                }))
            }
            E::Slice(base, bounds) => {
                let source = self.expr(base, state, policy)?;
                for bound in bounds.iter() {
                    self.expr(bound, state, policy)?;
                }
                let mut out = self.fresh(policy, at);
                if source.list() {
                    let mut items = source.contents();
                    union(&mut items, policy.clone());
                    out.shape = Shape::Many(items);
                } else {
                    // Without a concrete element type, a slice can contain
                    // shared strings. Do not infer independence from syntax.
                    union(&mut out.own, source.all());
                    out.uncertain();
                }
                Ok(out.fallible())
            }
            E::Tuple(items) => {
                let mut fields = std::collections::BTreeMap::new();
                for (i, item) in items.iter().enumerate() {
                    fields.insert(i.to_string(), self.consume(item, state, policy)?);
                }
                Ok(Value {
                    shape: Shape::Fields(fields),
                    ..empty
                })
            }
            E::Collection { kind, .. } if *kind != "generator" => {
                self.display(e, state, policy, None)
            }
            E::Format(format) => {
                for operand in format.operands() {
                    self.expr(operand, state, policy)?;
                }
                Ok(self.fresh(policy, at).fallible())
            }
            E::Binary(op, a, b) => {
                let left = self.expr(a, state, policy)?;
                let before = state.clone();
                let right = self.expr(b, state, policy)?;
                match op.as_str() {
                    "and" | "or" => state.join(&before, at)?,
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "in" | "not in" => {}
                    _ => {
                        self.failure(state, Value::default(), at)?;
                        // The pass precedes type checking. Treat an unresolved
                        // '+' as a possible fallible text allocation.
                        if op == "+"
                            && !matches!(left.shape, Shape::Number)
                            && !matches!(right.shape, Shape::Number)
                        {
                            let mut result = self.fresh(policy, at);
                            result.uncertain();
                            return Ok(result.fallible());
                        }
                        return Ok(Value::number());
                    }
                }
                Ok(empty)
            }
            E::Conditional { condition, yes, no } => {
                self.expr(condition, state, policy)?;
                let mut other = state.clone();
                let mut a = self.expr(yes, state, policy)?;
                a.join(&self.expr(no, &mut other, policy)?);
                state.join(&other, at)?;
                Ok(a)
            }
            E::Block(body) => self.scoped(body, state, policy, true, at),
            E::Match(value, cases) => self.cases(value, cases, state, policy, true, at),
            E::Anonymous(_) | E::Invoke(..) => Err(unsupported(at, "a capture or indirect call")),
            E::Collection { .. } => Err(unsupported(at, "a lazy generator")),
            _ => Err(unsupported(at, "this expression")),
        }
    }

    fn display(
        &mut self,
        e: &Expr,
        state: &mut State,
        policy: &Dependencies,
        failure: Option<&mut Option<State>>,
    ) -> Result<Value> {
        let E::Collection {
            kind,
            entries,
            clauses,
            ..
        } = &e.kind
        else {
            unreachable!()
        };
        let at = &e.at;
        let start = state.len();
        let before = state.clone();
        // Reservation precedes the first operand. A failure there leaves
        // all sources intact. A failed insert skips every later operand.
        let mut failed = before.clone();
        for clause in clauses {
            match clause {
                Clause::For(names, it)
                    if names.len() == 1 && matches!(&it.kind, E::Call(f, _) if f == "range") =>
                {
                    self.expr(it, state, policy)?;
                    if state.get(&names[0]).is_some() {
                        return Err(unsupported(at, "comprehension shadowing"));
                    }
                    state.bind(&names[0], Value::number());
                }
                Clause::If(test) => {
                    self.expr(test, state, policy)?;
                }
                _ => return Err(unsupported(at, "an owning comprehension iterator")),
            }
        }
        let mut out = self.fresh(policy, at);
        if *kind == "list" {
            out.shape = if clauses.is_empty() {
                Shape::List(Vec::new())
            } else {
                Shape::Many(Dependencies::new())
            };
        } else {
            out.shape = Shape::Table(Dependencies::new());
        }
        for (item, value) in entries {
            out.append(self.consume(item, state, policy)?);
            if let Some(value) = value {
                out.append(self.consume(value, state, policy)?);
            }
            if clauses.is_empty() {
                failed.join(state, at)?;
            }
        }
        state.cleanup(start, &out, "comprehension exit", at)?;
        if !clauses.is_empty() && *state != before {
            return Err(unsupported(at, "a comprehension mutating outer bindings"));
        }
        if let Some(edge) = failure {
            *edge = Some(failed);
        } else {
            state.join(&failed, at)?;
        }
        Ok(out.fallible())
    }

    fn attempt(
        &mut self,
        inner: &Expr,
        state: &mut State,
        policy: &Dependencies,
        propagate: bool,
    ) -> Result<Value> {
        let mut failure = None;
        let result = match &ungroup(inner).kind {
            E::Collection { kind, .. } if *kind != "generator" => {
                self.display(ungroup(inner), state, policy, Some(&mut failure))?
            }
            E::Method(..) | E::GenericMethod(..) => {
                self.method(ungroup(inner), state, policy, Some(&mut failure))?
            }
            E::Call(f, args) | E::GenericCall(f, _, args) => {
                self.call(f, args, state, policy, &inner.at, Some(&mut failure))?
            }
            _ => self.expr(inner, state, policy)?,
        };
        let (ok, error) = result.parts();
        if propagate && !matches!(error.shape, Shape::Absent) {
            self.failure(failure.as_ref().unwrap_or(state), error, &inner.at)?;
        }
        Ok(ok)
    }

    fn call(
        &mut self,
        f: &str,
        args: &[Expr],
        state: &mut State,
        policy: &Dependencies,
        at: &Token,
        failure: Option<&mut Option<State>>,
    ) -> Result<Value> {
        if let Some(&function) = self.checker.functions.get(f) {
            let mut values = Vec::new();
            for (arg, (_, ty)) in args.iter().zip(&function.inputs) {
                let value = if ty.name.as_deref() == Some("&mut") {
                    let local = borrowed(arg, "&mut")?;
                    let slot = state.local(local, at)?;
                    if slot.arena.is_some() {
                        return Err(unsupported(at, "a mutable allocator argument"));
                    }
                    slot.value.clone()
                } else if ty.name.as_deref() == Some("&")
                    && ty
                        .args
                        .first()
                        .is_some_and(|t| t.name.as_deref() == Some("std.alloc.Allocator"))
                {
                    self.provider_argument(arg, state, policy)?
                } else if ty.name.as_deref() == Some("&") {
                    self.expr(arg, state, policy)?
                } else {
                    self.consume(arg, state, policy)?
                };
                values.push(value);
            }
            if args.len() != function.inputs.len() {
                return Err(unsupported(at, "non-positional arguments"));
            }
            let mut summary = self.checker.run(function, values, policy, at)?;
            let [normal, failed] = summary.writes;
            let apply = |state: &mut State, writes: Vec<(usize, Value)>| -> Result<()> {
                for (i, mut value) in writes {
                    let local = borrowed(&args[i], "&mut")?;
                    value.via(&format!("`{f}` wrote to `{local}`"), at);
                    state.local(local, at)?.value = value;
                }
                Ok(())
            };
            let mut on_error = state.clone();
            if let Some(writes) = normal {
                apply(state, writes)?;
            }
            if let Some(writes) = failed {
                apply(&mut on_error, writes)?;
                if let Some(edge) = failure {
                    *edge = Some(on_error);
                } else {
                    state.join(&on_error, at)?;
                }
            }
            summary
                .output
                .via(&format!("`{f}` returned this backing"), at);
            return Ok(summary.output);
        }
        if f == "$builtin.replace"
            && let [target, next] = args
        {
            return self.replace(target, next, state, policy);
        }
        if f == "std.json.write_pending" && args.len() == 2 {
            // A cursor receives bytes, never a loan or the encoder's buffer.
            // The pre-existing policies of both arguments remain live.
            for arg in args {
                state.local(borrowed(arg, "&mut")?, at)?;
            }
            return Ok(Value::default());
        }
        let explicit = matches!(
            f,
            "std.url.parse_in"
                | "std.json.encoder_in"
                | "std.json.encode_in"
                | "std.json.encode_text_in"
                | "std.alloc.budget"
                | "std.alloc.pool"
        );
        let mut values = Vec::new();
        let takes = self.checker.fields.contains_key(f)
            || matches!(f, "drop" | "Ok" | "Err" | "Some" | "Box" | "std.io.cursor");
        for (i, arg) in args.iter().enumerate() {
            values.push(if i == 0 && explicit {
                self.provider_argument(arg, state, policy)?
            } else if takes {
                self.consume(arg, state, policy)?
            } else {
                self.expr(arg, state, policy)?
            });
        }
        if let Some(fields) = self.checker.fields.get(f) {
            if fields.len() != args.len() {
                return Err(unsupported(at, "a non-positional constructor"));
            }
            return Ok(Value {
                shape: Shape::Fields(fields.iter().cloned().zip(values).collect()),
                ..Value::default()
            });
        }
        let first = || values.first().cloned().unwrap_or_default();
        let empty = Value::default();
        if special(f, "current") && args.is_empty() {
            return Ok(Value {
                shape: Shape::Selector,
                ..self.fresh(policy, at)
            });
        }
        if special(f, "detached_copy") || selected_function(f).is_some() {
            let mut out = self.fresh(policy, at);
            if f == "std.json.encoder" {
                out.shape = Shape::Library(Library::Encoder);
            }
            return Ok(out.fallible());
        }
        match f {
            "Ok" => Ok(Value::result(first(), Value::absent())),
            "Err" => Ok(Value::result(Value::absent(), first())),
            "Some" => Ok(Value::opaque(first().all())),
            "std.bytes.with_capacity" => Ok(Value {
                shape: Shape::Owner,
                ..self.fresh(policy, at)
            }
            .fallible()),
            "std.io.cursor" => Ok(Value {
                shape: Shape::Fields([("data".into(), first())].into()),
                ..empty
            }),
            "copy" => {
                let mut copy = self.fresh(policy, at);
                let source = first();
                if source.list() || matches!(source.shape, Shape::Table(_)) {
                    let mut items = source.contents();
                    union(&mut items, policy.clone());
                    copy.shape = if source.list() {
                        Shape::Many(items)
                    } else {
                        Shape::Table(items)
                    };
                } else {
                    union(&mut copy.own, source.all());
                }
                copy.uncertain();
                copy.via("copy may retain shared backing", at);
                Ok(copy.fallible())
            }
            "Box" => {
                let mut result = self.fresh(policy, at);
                union(&mut result.own, first().all());
                Ok(Value::result(result, first()))
            }
            "std.collections.Counter" if !policy.is_empty() => Err(unsupported(
                at,
                "Counter construction under a selected allocator",
            )),
            "std.json.parse_text" if policy.is_empty() => {
                Ok(Value::opaque(first().all()).fallible())
            }
            "len" | "i64" | "u8" => Ok(Value::number()),
            "std.db.kv.memory" => Ok(Value::library(Library::Store).fallible()),
            "std.db.sqlite.rows.reader" => Ok(Value::library(Library::Rows)),
            "std.collections.Counter" => Ok(Value::library(Library::Counter).fallible()),
            "range"
            | "print"
            | "drop"
            | "std.json.limits"
            | "std.alloc.layout"
            | "std.db.sqlite.memory" => Ok(empty),
            "std.alloc.system" => Ok(Value {
                shape: Shape::Selector,
                ..empty
            }),
            "std.alloc.budget" | "std.alloc.pool" => Ok(Value {
                shape: Shape::Selector,
                own: first().all(),
            }
            .fallible()),
            "std.json.encoder_in" => Ok(Value {
                own: first().all(),
                ..Value::library(Library::Encoder)
            }
            .fallible()),
            "std.url.parse_in" | "std.json.encode_in" | "std.json.encode_text_in" => {
                Ok(Value::opaque(first().all()).fallible())
            }
            _ => Err(unsupported(at, &format!("call to `{f}`"))),
        }
    }

    pub(super) fn replace(
        &mut self,
        target: &Expr,
        next: &Expr,
        state: &mut State,
        policy: &Dependencies,
    ) -> Result<Value> {
        let at = &target.at;
        // Evaluate the RHS before publishing. Any '?' in it leaves the
        // previous field or element responsible for cleanup.
        let value = self.consume(next, state, policy)?;
        match &ungroup(target).kind {
            E::Member(owner, name, _) => {
                let slot = state.local(named(owner)?, at)?;
                let Shape::Fields(fields) = &mut slot.value.shape else {
                    return Err(unsupported(at, "replacing a field of an opaque value"));
                };
                Ok(fields.insert(name.clone(), value).unwrap_or_default())
            }
            E::Index(owner, i) if let Some(i) = index(i) => state
                .local(named(owner)?, at)?
                .value
                .replace_index(i, value, at),
            _ => Err(unsupported(at, "replacement through a computed place")),
        }
    }

    fn provider_argument(
        &mut self,
        e: &Expr,
        state: &mut State,
        policy: &Dependencies,
    ) -> Result<Value> {
        if let Ok(name) = borrowed(e, "&") {
            return Ok(Value {
                shape: Shape::Selector,
                own: state.select(name, &e.at)?,
            });
        }
        let provider = self.expr(e, state, policy)?;
        if !matches!(provider.shape, Shape::Selector) {
            return Err(unsupported(&e.at, "an unknown explicit provider"));
        }
        Ok(provider)
    }

    fn method(
        &mut self,
        call: &Expr,
        state: &mut State,
        policy: &Dependencies,
        failure: Option<&mut Option<State>>,
    ) -> Result<Value> {
        let (base, method, args, pos) = match &call.kind {
            E::Method(base, name, args, pos) => (base, name.as_str(), args.as_slice(), pos),
            E::GenericMethod(base, name, _, args, pos) => {
                if selected_method(name, args.len()).is_some() {
                    return Err(unsupported(
                        &call.at,
                        "an ambiguous generic library operation",
                    ));
                }
                (base, name.as_ref(), args.as_slice(), pos)
            }
            _ => unreachable!(),
        };
        let at = &base.at;
        if matches!(method, "reset" | "try_reset" | "try_destroy") {
            return Err(at.error(
                "cannot reset a controlled allocator; drop dependants and construct a fresh arena",
            ));
        }
        if method == "unwrap" {
            return self.attempt(base, state, policy, false);
        }
        let receiver = if let E::Name(n) = &ungroup(base).kind
            && state.get(n).is_some_and(|s| s.arena.is_some())
            && matches!(
                method,
                "block"
                    | "list_with_capacity"
                    | "empty_list"
                    | "bytes_with_capacity"
                    | "slice_text"
            ) {
            Value {
                shape: Shape::Selector,
                own: state.select(n, at)?,
            }
        } else if let E::Name(n) = &ungroup(base).kind
            && self
                .function
                .inputs
                .iter()
                .any(|(name, t)| name == n && t.name.as_deref() == Some("&mut"))
        {
            state.local(n, at)?.value.clone()
        } else {
            self.expr(base, state, policy)?
        };
        let empty = Value::default();
        let role = method.strip_suffix("_in").unwrap_or(method);
        let required = match role {
            "get" if method == "get_in" => Some(Library::Store),
            "scan" | "scan_all" | "put" => Some(Library::Store),
            "next" => Some(Library::Scan),
            "collect" | "collect_into" | "skip_pending" => Some(Library::Rows),
            "most_common" | "least_common" => Some(Library::Counter),
            "integer" | "take" | "start_array" | "end_array" | "pending" | "written" => {
                Some(Library::Encoder)
            }
            _ => None,
        };
        if let Some(kind) = required
            && !matches!(receiver.shape, Shape::Library(actual) if actual == kind)
        {
            return Err(unsupported(
                at,
                &format!("an unknown receiver of `{method}`"),
            ));
        }
        let lookup = method == "get" && args.len() == 2;
        if lookup {
            let store = match receiver.shape {
                Shape::Library(Library::Store) => true,
                Shape::Table(_) => false,
                _ => return Err(unsupported(at, "an ambiguous two-argument lookup")),
            };
            let site = (call.at.file, pos.line, pos.column);
            if self
                .checker
                .plan
                .store_reads
                .insert(site, store)
                .is_some_and(|prior| store != prior)
            {
                return Err(unsupported(
                    at,
                    "different lookup contracts at a generic call site",
                ));
            }
        }
        if method == "insert" && !matches!(receiver.shape, Shape::Table(_)) {
            return Err(unsupported(at, "insertion into a non-table receiver"));
        }
        if method == "collect_into"
            && let [dest] = args
        {
            let slot = state.local(borrowed(dest, "&mut")?, at)?;
            if slot.arena.is_some() {
                return Err(unsupported(at, "an allocator as a row destination"));
            }
            // The decoder publishes only whole rows. On error there can
            // already be a prefix. Both fields use the destination policy.
            let mut contents = slot.value.contents();
            union(&mut contents, slot.value.own.clone());
            slot.value.shape = Shape::Many(contents);
            return Ok(empty);
        }
        let explicit = match method {
            "get_in" => Some(2),
            "next_in" | "collect_in" | "most_common_in" | "least_common_in" => Some(0),
            _ => None,
        };
        let mut values = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            values.push(if explicit == Some(i) {
                self.provider_argument(arg, state, policy)?
            } else if matches!(method, "append" | "extend" | "add" | "insert") {
                self.consume(arg, state, policy)?
            } else {
                self.expr(arg, state, policy)?
            });
        }
        let first = || values.first().cloned().unwrap_or_default();
        if lookup && matches!(receiver.shape, Shape::Table(_)) {
            let mut possible = receiver.contents();
            union(&mut possible, values[1].all());
            let mut found = Value::opaque(possible);
            found.uncertain();
            found.via("lookup may retain the stored value or fallback", at);
            return Ok(found);
        }
        if selected_method(method, args.len()).is_some() || explicit.is_some() {
            let mut out = if let Some(i) = explicit {
                let supplied = values
                    .get(i)
                    .ok_or_else(|| at.error("missing explicit provider"))?;
                Value::fresh(&supplied.own, at)
            } else {
                self.fresh(policy, at)
            };
            if matches!(role, "most_common" | "least_common") {
                let mut keys = receiver.all();
                union(&mut keys, out.own.clone());
                out.shape = Shape::Many(keys);
            } else if role == "collect" {
                out.shape = Shape::Many(out.own.clone());
            } else if role == "next" {
                // Both independent buffers survive projection from a KV entry.
                let bytes = Value {
                    shape: Shape::Owner,
                    ..out
                };
                out = Value {
                    shape: Shape::Fields(
                        [("key".into(), bytes.clone()), ("value".into(), bytes)].into(),
                    ),
                    ..Value::default()
                };
            }
            return Ok(out.fallible());
        }
        match method {
            "append" | "extend" | "add" | "insert" => {
                let commits = failure.is_some();
                if let Some(edge) = failure {
                    *edge = Some(state.clone());
                }
                let slot = state.local(named(base)?, at)?;
                let before = slot.value.clone();
                let mut element = first();
                element.via(&format!("inserted by `{method}`"), at);
                if method == "extend" {
                    let mut contents = if before.list() {
                        before.contents()
                    } else {
                        before.all()
                    };
                    union(
                        &mut contents,
                        if element.list() {
                            element.contents()
                        } else {
                            element.all()
                        },
                    );
                    slot.value.shape = Shape::Many(contents);
                } else if method == "insert" {
                    for mut item in values.iter().cloned() {
                        item.via("inserted into a table", at);
                        slot.value.append(item);
                    }
                } else {
                    slot.value.append(element);
                }
                if !commits {
                    slot.value.join(&before);
                }
                Ok(if method == "add" {
                    Value::result(empty, first())
                } else {
                    empty
                })
            }
            "pop" if args.len() <= 1 => {
                let slot = state.local(named(base)?, at)?;
                let i = args.first().map_or(Some(-1), index);
                Ok(Value::opaque(slot.value.pop(i).all()))
            }
            "clear" => {
                state.local(named(base)?, at)?.value.clear();
                Ok(empty)
            }
            "share" => Ok(Value {
                shape: Shape::Selector,
                own: receiver.all(),
            }),
            "split_off" => Ok(Value::opaque(receiver.all())),
            "take" | "slice_text" | "block" | "bytes_with_capacity" => {
                Ok(Value::opaque(receiver.all()).fallible())
            }
            "list_with_capacity" | "empty_list" => Ok(Value {
                shape: Shape::List(Vec::new()),
                own: receiver.all(),
            }
            .fallible()),
            "get" | "get_ref" | "as_bytes" => Ok(Value::opaque(receiver.all())),
            "scan" | "scan_all" => Ok(Value::library(Library::Scan).fallible()),
            "is_ok" | "is_err" | "is_some" | "is_none" | "len" | "byte_len" | "capacity"
            | "is_empty" | "reserve" | "put" | "prepare" | "integer" | "start_array"
            | "end_array" | "skip_pending" | "pending" | "written" => Ok(empty),
            _ => Err(unsupported(at, &format!("method `{method}`"))),
        }
    }
}

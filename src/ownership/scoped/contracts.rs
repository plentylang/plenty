//! Storage contracts at the small, audited boundary of the experiment.
//! Dispatch on resolved symbols and compiler-provided library provenance.
//! A similarly spelled user method can never acquire a library contract.
use super::*;

// These helpers create controlled owners. Infer their actual effects,
// including retained fields and which parent registers the provider.
// The worker setup delegates its registration to a separate helper.
pub(super) fn constructor(name: &str) -> Option<&'static str> {
    Some(match name {
        "spike_bump" => "bump",
        "spike_trace" => "trace",
        "spike_spare" | "spike_register" => "spare",
        "spike_pool" => "pool",
        "spike_budget" => "budget",
        _ => return None,
    })
}

// Display names of generic instances keep their receiver and method type
// parameters. Erase only the brackets, not the declaring module or class.
pub(super) fn family(name: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in name.trim_start_matches("__plenty_class_").chars() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn byte_factory(name: &str) -> bool {
    matches!(
        name,
        "std.bytes.empty"
            | "std.bytes.with_capacity"
            | "std.bytes.from_list"
            | "std.bytes.from_bytes"
            | "std.bytes.from_text"
            | "std.bytes.to_text"
            | "std.bytes.text_in"
            | "std.bytes.lossy_in"
            | "std.bytes.Bytes.copy"
            | "std.bytes.Bytes.slice"
            | "std.bytes.Bytes.to_list"
            | "std.bytes.Bytes.to_text"
            | "std.bytes.Bytes.to_text_range"
            | "std.bytes.Bytes.to_text_lossy"
            | "std.bytes.Bytes.to_text_lossy_range"
    )
}

// These library helpers can choose storage or forward calls into user
// code. Follow the instantiated bodies just like ordinary source. In
// particular, one provider argument can use distinct fields for a byte
// buffer and for the string decoded from it.
fn inferred(name: &str) -> bool {
    if name.starts_with("std.json.Decoder.")
        || name.starts_with("std.json.Builder.")
        || name.starts_with("$const.std.json.")
    {
        return true;
    }
    matches!(
        name,
        "std.fmt.Spec.new"
            | "std.bytes.within"
            | "std.fmt.Spec.__init__"
            | "$const.std.fmt.depth_ceiling"
            | "NonNegative.get"
            | "std.fmt.spec"
            | "std.fmt.spec_count"
            | "std.fmt.spec_align"
            | "std.fmt.spec_fill"
            | "std.fmt.repr_result"
            | "std.fmt.allocation_only"
            | "std.fmt.allocation_or_format"
            | "std.fmt.string_formatter"
            | "std.fmt.string_formatter_in"
            | "std.fmt.finish"
            | "std.fmt.finish_in"
            | "std.fmt.stored"
            | "std.fmt.Formatter.new"
            | "std.fmt.Formatter"
            | "std.fmt.Formatter.__init__"
            | "std.io.Cursor.new"
            | "std.io.Cursor.__init__"
            | "std.io.cursor"
            | "std.fmt._debug_string_in"
            | "std.fmt.ascii_string_in"
            | "std.fmt.ascii_string"
            | "std.fmt.debug_string"
            | "std.fmt.Formatter.enter"
            | "std.fmt.Formatter.leave"
            | "std.error.map_error"
            | "std.collections.Counter.new"
            | "std.collections.Counter.__init__"
            | "std.collections.Counter.add"
            | "std.collections.Counter.update"
            | "std.collections.Counter.total"
            | "std.collections.Counter.len"
            | "std.collections.Counter.count"
            | "std.collections.Counter.is_empty"
            | "std.collections.Counter.remove"
            | "std.collections.Counter.most_common"
            | "std.collections.Counter.least_common"
            | "std.collections.Counter.most_common_in"
            | "std.collections.Counter.least_common_in"
            | "std.collections.OrdinaryRanking.new"
            | "std.collections.OrdinaryRanking.__init__"
            | "std.collections.OrdinaryRanking.list_with_capacity"
            | "std.collections.OrdinaryRanking.copy"
            | "std.collections.OrdinaryRanking.sort_stable_by_key"
            | "std.collections.Counter.ranked"
            | "std.collections.Counter.cutoff"
            | "std.collections.RankHeap.new"
            | "std.collections.RankHeap.__init__"
            | "std.collections.RankHeap.precedes"
            | "std.collections.heapify"
            | "std.collections.sift_down"
            | "std.collections.first_child"
            | "std.collections.replace_root"
            | "std.alloc.Allocator.sort_stable_by_key"
            | "std.alloc.Allocator.sort_by_cached_key"
            | "std.db.sqlite.rows.reader"
            | "std.db.sqlite.rows.Reader.new"
            | "std.db.sqlite.rows.Reader.__init__"
            | "std.db.sqlite.rows.Reader.collect"
            | "std.db.sqlite.rows.Reader.collect_in"
            | "std.db.sqlite.rows.Reader.finish"
            | "std.db.sqlite.rows.Reader.collect_into"
            | "std.db.sqlite.rows.Reader.ready"
            | "std.db.sqlite.rows.Projection.new"
            | "std.db.sqlite.rows.Projection.__init__"
            | "std.db.sqlite.rows.Projection.start_object"
            | "std.db.sqlite.rows.Projection.advance_key"
            | "std.db.sqlite.rows.Projection.reject"
            | "std.db.sqlite.rows.Projection.unknown_key"
            | "std.db.sqlite.rows.Projection.allocation"
            | "std.db.sqlite.rows.Projection.null"
            | "std.db.sqlite.rows.Projection.integer"
            | "std.db.sqlite.rows.Projection.unsigned"
            | "std.db.sqlite.rows.Projection.decimal"
            | "std.db.sqlite.rows.Projection.boolean"
            | "std.db.sqlite.rows.column"
            | "std.db.sqlite.rows.append_or_move"
            | "std.db.sqlite.rows.fill_reserved"
            | "std.db.sqlite.rows.next_name"
            | "std.db.sqlite.rows.current_name"
            | "std.db.sqlite.rows.stmtref"
            | "std.db.sqlite.rows.colindex"
            | "std.db.sqlite.rows.payload_error"
            | "std.db.sqlite.rows.bytes_error"
            | "std.db.sqlite.rows.payload_text"
            | "std.db.sqlite.rows.optional_row_text"
            | "std.db.sqlite.rows.payload_bytes"
            | "std.db.sqlite.rows.optional_row_bytes"
            | "std.db.sqlite.field_index"
            | "std.db.sqlite.row_text"
            | "std.db.sqlite.row_bytes"
            | "std.serial.wrap"
            | "std.serial.decode_stack_error_mut"
            | "std.serial.decode_stack_error_ref"
            | "std.serial.error"
            | "std.serial.at"
            | "std.serial.SerialError"
            | "std.serial.SerialError.new"
            | "std.serial.SerialError.__init__"
            | "std.serial.SerialError.at"
            | "std.db.kv.checked"
            | "std.db.kv.table_name"
            | "std.db.kv.Store.lookup"
            | "std.db.kv.Store.get"
            | "std.db.kv.Store.get_in"
            | "std.db.kv.Store.scan_all"
            | "std.db.kv.Scan.new"
            | "std.db.kv.Scan.__init__"
            | "std.db.kv.Scan.ready"
            | "std.db.kv.Scan.next"
            | "std.db.kv.Scan.next_in"
            | "std.db.kv.Entry.new"
            | "std.db.kv.Entry.__init__"
            | "std.db.sqlite.Statement.blob_in"
            | "std.db.sqlite.Statement.blob_append"
            | "std.db.sqlite.Statement.copy_blob"
            | "std.db.sqlite.Statement.optional_text"
            | "std.db.sqlite.Statement.optional_text_in"
            | "std.db.sqlite.Statement.optional_blob"
            | "std.db.sqlite.Statement.optional_blob_in"
            | "std.url.parse"
            | "std.url.parse_in"
            | "std.url.encode_bytes"
            | "std.url.encode_bytes_in"
            | "std.url.decode_bytes"
            | "std.url.decode_bytes_in"
            | "std.url.encode"
            | "std.url.encode_in"
            | "std.url.decode"
            | "std.url.decode_in"
            | "std.url.query_pairs"
            | "std.url.query_pairs_in"
            | "std.url.query_text"
            | "std.url.query_text_in"
            | "std.url.Url.to_string"
            | "std.url.Url.to_string_in"
            | "std.url.Ordinary.bytes_with_capacity"
            | "std.url.Ordinary.empty_list"
            | "std.url.Pair.new"
            | "std.url.Pair.__init__"
            | "std.url.allocated"
            | "std.url.emit"
            | "std.url.put"
            | "std.url.append_encoded"
            | "std.url.decoded_part"
            | "std.url.escaped_size"
            | "std.url.encoded_size"
            | "std.url.kind_of"
            | "std.url.percent_from"
            | "std.url.literal"
            | "std.url.unreserved"
            | "std.url.sub_delim"
            | "std.url.alpha"
            | "std.url.digit"
            | "std.url.hex_digit"
            | "std.url.hex_value"
            | "$const.std.url.max_port"
            | "std.url.check"
            | "std.url.check_host"
            | "std.url.check_scheme"
            | "std.url.port_number"
            | "std.url.until"
            | "std.url.earliest"
            | "std.url.byte_find_range"
            | "std.url.ipv4"
            | "std.url.ipv6"
            | "std.url.future"
            | "std.url.Ordinary.new"
            | "std.url.Ordinary.__init__"
            | "std.url.Ordinary.decode_text"
            | "std.url.Url.new"
            | "std.url.Url.__init__"
            | "std.url.text_of"
            | "std.url.optional"
            | "std.url.lifted"
            | "std.json.limits"
            | "std.json.decoder"
            | "std.json.parse"
            | "std.json.parse_text"
            | "std.json.builder"
            | "std.json.is_end"
            | "std.json.rooted"
            | "std.json.number_value"
            | "std.json.Member.new"
            | "std.json.Member.__init__"
            | "std.json.find"
            | "std.json.JsonError.source_offset"
            | "std.json.advanced_position"
            | "std.json.push_byte"
            | "std.json.push_scalar"
            | "std.json.number_step"
            | "std.json.number_complete"
            | "std.json.literal_byte"
            | "std.json.hex_value"
            | "std.json.run_end"
            | "std.json.Limits.new"
            | "std.json.Limits.__init__"
            | "std.json.encoder"
            | "std.json.encoder_in"
            | "std.json.make_encoder"
            | "std.json.Encoder.new"
            | "std.json.Encoder.__init__"
            | "std.json.JsonError.new"
            | "std.json.JsonError.__init__"
            | "std.json.Encoder.take"
            | "std.json.Encoder.pending"
            | "std.json.Encoder.written"
            | "std.json.Encoder.is_complete"
            | "std.json.complete"
            | "std.json.Encoder.start_array"
            | "std.json.Encoder.end_array"
            | "std.json.Encoder.integer"
            | "std.json.Encoder.value"
            | "std.json.Encoder.settle"
            | "std.json.encode"
            | "std.json.encode_in"
            | "std.json.encode_text"
            | "std.json.encode_text_in"
            | "std.json.encoded_text"
            | "std.json.encoded_value"
            | "std.json.reserved"
            | "std.json.unplaced"
            | "std.json.faulted"
            | "std.json.bytes_fault"
            | "std.json.write_pending"
            | "std.json.write_value"
            | "std.json.write_value_in"
            | "std.json.write_encoded"
            | "std.io.write_all"
            | "std.io.interrupted"
            | "std.io.Partial.new"
            | "std.io.Partial.__init__"
            | "std.io.Cursor.write"
            | "std.io.displaced"
    )
}

fn allocator_parameter(f: &CompiledFn, i: usize) -> bool {
    matches!(f.sig.inputs.get(i), Some((_, Ty::Ref(t, false)))
        if matches!(t.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.alloc.Allocator"))
}

fn cursor_writer(f: &CompiledFn, i: usize) -> bool {
    matches!(f.sig.inputs.get(i), Some((_, Ty::Ref(t, true)))
        if matches!(t.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.fmt.Formatter[std.io.Cursor]"))
}

fn success(ty: &Ty) -> Ty {
    if let Ty::Enum(t) = ty
        && t.is_result()
    {
        return t.get().variants[0].fields[0].clone();
    }
    ty.clone()
}

impl Frame<'_, '_> {
    pub(super) fn selected(&self, s: &State) -> bool {
        s.active.last().map_or_else(
            || {
                self.f
                    .sig
                    .inputs
                    .iter()
                    .any(|(n, _)| n.starts_with("$scoped."))
                    || matches!(
                        self.f.origins.scoped_source.as_deref(),
                        Some(Source::Format {
                            scratch: Some(_),
                            ..
                        })
                    )
            },
            |a| {
                a.binding
                    .is_some_and(|i| !memory::local_name(self.f, i).ends_with(".system"))
            },
        )
    }

    pub(super) fn contract_name(
        &self,
        s: &State,
        symbol: &str,
        f: &CompiledFn,
    ) -> Result<Option<String>> {
        if !f.origins.standard_library
            && !matches!(
                symbol,
                "__plenty_class_SpikeSelection.new"
                    | "__plenty_class_SpikeSelection.__enter__"
                    | "__plenty_class_SpikeSelection.__exit__"
            )
        {
            return Ok(None);
        }
        let name = family(symbol);
        let plain_constructor = name == "std.collections.Counter.new"
            && f.sig
                .inputs
                .first()
                .is_none_or(|(n, _)| !n.starts_with("$scoped."));
        if self.selected(s)
            && (plain_constructor
                || byte_factory(&name)
                || matches!(
                    name.as_str(),
                    "std.json.parse_text"
                        | "std.json.parse"
                        | "std.json.builder"
                        | "std.json.Builder.accept"
                        | "std.json.decoder"
                        | "std.json.Decoder.next"
                        | "std.fmt.string_formatter"
                        | "std.fmt.finish"
                        | "std.fmt.represent"
                        | "std.fmt.represent_view"
                        | "std.fmt.repr_string"
                        | "std.fmt.repr_view_string"
                        | "std.fmt.ascii_string"
                        | "std.fmt.debug_string"
                        | "std.url.parse"
                        | "std.url.encode_bytes"
                        | "std.url.decode_bytes"
                        | "std.url.encode"
                        | "std.url.decode"
                        | "std.url.query_pairs"
                        | "std.url.query_text"
                        | "std.url.Url.to_string"
                        | "std.json.encode_text"
                        | "std.json.encode"
                        | "std.json.encoder"
                        | "std.json.write_value"
                        | "std.collections.Counter.most_common"
                        | "std.collections.Counter.least_common"
                        | "std.db.kv.Store.get"
                        | "std.db.kv.Scan.next"
                        | "std.db.sqlite.Statement.column_name"
                        | "std.db.sqlite.Statement.text"
                        | "std.db.sqlite.Statement.blob"
                        | "std.db.sqlite.Statement.optional_text"
                        | "std.db.sqlite.Statement.optional_blob"
                        | "std.db.sqlite.rows.Reader.collect"
                ))
        {
            return Err(self.unknown(&format!(
                "an unrouted factory `{name}` under a selected allocator"
            )));
        }
        // A mapper closure is specialized with its enclosing helper.
        // Infer the actual callable, including its capture effects.
        let body = name
            .trim_end_matches("$selected")
            .trim_end_matches("$dispatch");
        // Direct SQLite rows use the codec for scalars and missing
        // optional fields. A fallback decoder can invoke arbitrary
        // constructors that do not receive the selected policy.
        if matches!(body, "std.serial.decode" | "std.serial.absent")
            && matches!(f.sig.inputs.first(), Some((_, Ty::Ref(t, _)))
                if matches!(t.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.db.sqlite.rows.Projection"))
        {
            let ty = success(&f.sig.outputs[0]);
            if crate::sqlite::RowField::classify(&ty).is_some_and(|field| {
                if body == "std.serial.absent" {
                    field.optional
                } else {
                    field.kind == crate::sqlite::FieldKind::Scalar
                }
            }) {
                return Ok(None);
            }
            return Err(self.unknown("a fallback SQLite row decoder"));
        }
        if inferred(body)
            || body != name && byte_factory(body)
            || symbol.starts_with("__plenty_call_wrapper_")
            || symbol.starts_with("__plenty_closure_")
            || symbol.starts_with("__plenty_anonymous_")
            || symbol.starts_with("__plenty_key_of")
            || symbol.starts_with("__plenty_cached_sort_")
            || symbol.starts_with("__plenty_sorted")
        {
            return Ok(None);
        }
        Ok(Some(name))
    }

    pub(super) fn contract(
        &mut self,
        mut s: State,
        symbol: &str,
        name: &str,
        args: Vec<Operand>,
        f: &CompiledFn,
    ) -> Result<Paths> {
        let ty = f.sig.outputs.first().unwrap_or(&Ty::Unit);
        let provider = |i: usize| args[i].value.provider(&self.at);
        let fresh = |i: usize| Fact::fresh(provider(i), &self.at);
        let empty = Fact::unknown;
        let result = match name {
            "SpikeSelection.new" => empty(),
            "SpikeSelection.__enter__" => {
                s.active.push(memory::Selection {
                    manager: args[0].target()?.slot,
                    binding: None,
                    deps: Deps::new(),
                });
                empty()
            }
            "SpikeSelection.__exit__" => {
                let active = s
                    .active
                    .pop()
                    .ok_or("selection cleanup with no active scope")?;
                if active.manager != args[0].target()?.slot {
                    return Err(self.error("inconsistent selection cleanup"));
                }
                // This borrowed local has no DropLocal. End its lifetime
                // here so a loop can't carry a dead identity around again.
                if let Some(slot) = active.binding {
                    s.locals[slot as usize] = Operand::default();
                }
                empty()
            }
            "std.alloc.allocator" if self.constructor.is_some() => {
                // Registration keeps invoking these callbacks after setup.
                // Only the three providers in the support module have a
                // known contract for those later writes and releases.
                if !matches!(&f.sig.inputs[1].1, Ty::Class(c) if matches!(
                    c.name.as_ref(), "SpikeBump" | "SpikeTrace" | "SpikeSpare"
                )) {
                    return Err(self.unknown("registration of an unknown provider"));
                }
                let state = args[1].value.clone();
                if state.controls() {
                    return Err(self.unknown("registration of state that owns an allocator"));
                }
                // Successful registration retains both the bootstrap
                // allocations and everything stored in the provider.
                // Both failure variants return the state to the caller.
                let mut arena = fresh(0);
                include(&mut arena.own, state.all());
                arena.shape = Shape::Arena(self.fresh_id());
                let fields = Fact::fields([
                    ("original".into(), state.clone()),
                    ("cause".into(), empty()),
                ]);
                let mut rejected = Fact::variant(0, "Allocation", fields);
                rejected.join(&Fact::variant(1, "UnsupportedContext", state))?;
                let mut refused = s.clone();
                refused.push(rejected.err());
                s.push(arena.ok());
                return Ok(vec![s, refused]);
            }
            "std.alloc._field_repr"
            | "std.alloc._view_field_repr"
            | "std.alloc.Allocator.decode_text"
            | "std.alloc.Allocator.decode_text_lossy" => fresh(0).fallible(),
            "std.fmt.repr_string" | "std.fmt.repr_view_string" => empty().fallible(),
            "std.fmt.represent" | "std.fmt.represent_view" if cursor_writer(f, 1) => {
                empty().fallible()
            }
            "std.fmt.Formatter.text"
            | "std.fmt.Formatter.integer"
            | "std.fmt.Formatter.boolean"
            | "std.fmt.Formatter.unsigned"
            | "std.fmt.Formatter.debug_text"
            | "std.fmt.Formatter.ascii_text"
            | "std.fmt.Formatter.debug_text_spec"
            | "std.fmt.Formatter.float_spec"
            | "std.fmt.Formatter.float32_spec"
            | "std.fmt.Formatter.signed_spec"
            | "std.fmt.Formatter.unsigned_spec"
            | "std.fmt.Formatter.text_spec"
            | "std.fmt.Formatter.char_spec"
                if cursor_writer(f, 0) =>
            {
                empty().fallible()
            }
            "std.fmt.reserve_spelling" => empty().fallible(),
            // The ordinary native implementations own fresh system storage.
            // The selected variants above are checked through their bodies.
            _ if byte_factory(name) => empty().fallible(),
            "std.alloc.system" => empty(),
            "std.alloc.pool" | "std.alloc.budget" => {
                let mut arena = fresh(0);
                if self.constructor.is_some() {
                    arena.shape = Shape::Arena(self.fresh_id());
                }
                arena.fallible()
            }
            // Sharing retains the provider without duplicating its
            // destruction right. current() uses this same operation.
            "std.alloc.Allocator.share" | "std.alloc.ByteBlock.split_off" => fresh(0),
            "std.alloc.Allocator.slice_text" => args[1]
                .value
                .text_slice(copies::Bounds::selected(&args[2..]), fresh(0))
                .fallible(),
            "std.alloc.Allocator.block"
            | "std.alloc.Allocator.bytes_with_capacity"
            | "std.alloc.Allocator.slice_bytes"
            | "std.alloc.Allocator.concat_text" => fresh(0).fallible(),
            "std.alloc.Allocator.list_with_capacity"
            | "std.alloc.Allocator.empty_list"
            | "std.alloc.Allocator.dict_with_capacity"
            | "std.alloc.Allocator.set_with_capacity" => {
                Fact::collection(&success(ty), fresh(0).own).fallible()
            }
            "std.alloc.Allocator.copy" => {
                args[1].value.copied(&success(ty), provider(0), &self.at)?
            }
            "std.alloc.Allocator.slice" => args[1].value.sliced(
                &success(ty),
                fresh(0).own,
                copies::Bounds::selected(&args[2..]),
            )?,
            "std.alloc.Allocator.box" => {
                let value = args[1].value.clone();
                let mut boxed = Fact::fields([("value".into(), value.clone())]);
                boxed.own = fresh(0).own;
                // BoxError.Allocation returns the input in field zero.
                // Only a successful move acquires the outer storage.
                let fields = Fact::fields([("original".into(), value), ("cause".into(), empty())]);
                let mut refused = s.clone();
                refused.push(Fact::variant(0, "Allocation", fields).err());
                s.push(boxed.ok());
                return Ok(vec![s, refused]);
            }
            "std.bytes.Bytes.new" => Fact::fields([("_owner".into(), args[0].value.clone())]),
            // Growth writes bytes into the receiver. It never keeps
            // the source view or switches to the active allocator.
            "std.bytes.Bytes.push"
            | "std.bytes.Bytes.extend"
            | "std.bytes.Bytes.reserve"
            | "std.bytes.Bytes.resize" => empty().fallible(),
            "std.bytes.Bytes.empty_like" => fresh(0).fallible(),
            // Emission grows the two buffers in place and retains no
            // input. Either exit can change the state and byte count.
            // In particular a later error can expose the new offset.
            "std.json.Encoder.emit_value"
            | "std.json.Encoder.emit_open"
            | "std.json.Encoder.emit_close"
            | "std.json.Encoder.emit_integer" => {
                let mut encoder = args[0].value.clone();
                if let Shape::Fields(fields) = &mut encoder.shape {
                    for (_, field) in fields {
                        if matches!(field.shape, Shape::Int(_) | Shape::Bool(_)) {
                            field.shape = Shape::Opaque;
                        }
                    }
                    s.replace(args[0].target()?, encoder)?;
                }
                empty().fallible()
            }
            // SQLite copies bindings. Only a selected text result can
            // retain the caller's provider at this boundary. A blob
            // asks the actual storage callback for its destination.
            "std.db.sqlite.Statement.column_name_in" | "std.db.sqlite.Statement.text_in"
                if allocator_parameter(f, 2) =>
            {
                // Short values may be stored inline. The length comes
                // from the active statement and is unknown to the proof.
                let mut text = fresh(2);
                text.uncertain();
                text.fallible()
            }
            "std.db.sqlite.Statement.column_name"
            | "std.db.sqlite.Statement.text"
            | "std.db.sqlite.Statement.blob"
            | "std.db.sqlite.Statement.integer"
            | "std.db.sqlite.Statement.real"
            | "std.db.sqlite.Statement.kind"
            | "std.db.sqlite.Statement.is_null"
            | "std.db.sqlite.Statement.step"
            | "std.db.sqlite.Statement.bind_integer"
            | "std.db.sqlite.Statement.bind_text"
            | "std.db.sqlite.Statement.bind_blob"
            | "std.db.sqlite.Connection.prepare" => empty().fallible(),
            // Explicit range steps arrive through NonZero[i64]'s field.
            "NonNegative.new" | "NonZero.new" | "Positive.new" => {
                Fact::fields([("value".into(), args[0].value.clone())])
            }
            "std.alloc.layout"
            | "std.alloc.ByteBlock.len"
            | "std.bytes.Bytes.len"
            | "std.bytes.Bytes.clear"
            | "std.bytes.Bytes.pop"
            | "std.bytes.Bytes.find_not_in"
            | "std.bytes.Bytes.is_empty"
            | "std.bytes.Bytes.set"
            | "std.bytes.Bytes.get"
            | "std.bytes.Bytes.truncate"
            | "std.bytes.Bytes.overwrite"
            | "std.db.kv.memory"
            | "std.db.kv.Store.put"
            | "std.db.sqlite.memory"
            | "std.db.sqlite.Statement.column_count"
            | "std.db.sqlite.failure" => empty(),
            _ => return Err(self.unknown(&format!("library call `{symbol}`"))),
        };
        if !f.sig.outputs.is_empty() {
            s.push(result);
        }
        Ok(vec![s])
    }
}

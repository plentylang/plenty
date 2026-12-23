//! GNU C backend. CLIF values are unsigned bit patterns. Only operations with
//! signed semantics reinterpret them. Addresses stay integers until use.
use super::*;

pub(super) const HEADER: &str = r#"#include <stdint.h>
typedef unsigned __int128 u128;
typedef __int128 i128;
typedef struct { uint64_t lo, hi; } pair;
typedef uint8_t u8x16 __attribute__((vector_size(16)));
typedef uint16_t u16x8 __attribute__((vector_size(16)));
typedef uint32_t u32x4 __attribute__((vector_size(16)));
typedef uint64_t u64x2 __attribute__((vector_size(16)));
typedef int8_t i8x16 __attribute__((vector_size(16)));
typedef int16_t i16x8 __attribute__((vector_size(16)));
typedef int32_t i32x4 __attribute__((vector_size(16)));
typedef int64_t i64x2 __attribute__((vector_size(16)));
typedef float f32x4 __attribute__((vector_size(16)));
typedef double f64x2 __attribute__((vector_size(16)));
#define BITS(T,x) ({ __auto_type src=(x); T dst; _Static_assert(sizeof(src)==sizeof(dst),"bitcast"); __builtin_memcpy(&dst,&src,sizeof(dst)); dst; })
"#;

fn ctype(t: ir::Type) -> Result<&'static str> {
    use ir::types::*;
    Ok(match t {
        I8 => "uint8_t",
        I16 => "uint16_t",
        I32 => "uint32_t",
        I64 => "uint64_t",
        I128 => "u128",
        F32 => "float",
        F64 => "double",
        I8X16 => "u8x16",
        I16X8 => "u16x8",
        I32X4 => "u32x4",
        I64X2 => "u64x2",
        F32X4 => "f32x4",
        F64X2 => "f64x2",
        _ => return Err(format!("unsupported C type {t}").into()),
    })
}
fn signed(t: ir::Type) -> Result<&'static str> {
    use ir::types::*;
    Ok(match t {
        I8 => "int8_t",
        I16 => "int16_t",
        I32 => "int32_t",
        I64 => "int64_t",
        I128 => "i128",
        I8X16 => "i8x16",
        I16X8 => "i16x8",
        I32X4 => "i32x4",
        I64X2 => "i64x2",
        _ => return Err(format!("unsupported signed type {t}").into()),
    })
}
fn result(sig: &ir::Signature) -> Result<&'static str> {
    match sig.returns.as_slice() {
        [] => Ok("void"),
        [r] => ctype(r.value_type),
        [a, b] if a.value_type == ir::types::I64 && b.value_type == ir::types::I64 => Ok("pair"),
        _ => Err("unsupported C return ABI".into()),
    }
}
fn params(sig: &ir::Signature) -> Result<String> {
    if sig.params.is_empty() {
        return Ok("void".into());
    }
    Ok(sig
        .params
        .iter()
        .map(|p| ctype(p.value_type))
        .collect::<Result<Vec<_>>>()?
        .join(", "))
}

impl Lower<'_> {
    fn prototype(&mut self, ident: &str, name: &str, sig: &ir::Signature) -> Result<()> {
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.$".contains(&b))
        {
            return Err(format!("unsupported assembly symbol {name:?}").into());
        }
        self.declarations.insert(format!(
            "extern {} {ident}({}) __asm__(\"{name}\");",
            result(sig)?,
            params(sig)?
        ));
        Ok(())
    }
    fn c_callee(&mut self, reference: ir::FuncRef) -> Result<String> {
        let (name, _, signature) = self.resolve_function(reference)?;
        let ident = match &self.f.dfg.ext_funcs[reference].name {
            ir::ExternalName::LibCall(_) => format!("lib_{name}"),
            external => format!("fn{}", self.symbol(external)?.1),
        };
        self.prototype(&ident, &name, &self.f.dfg.signatures[signature])?;
        Ok(ident)
    }
    pub(super) fn c_function(&mut self, s: &mut String, id: FuncId, name: &str) -> Result<()> {
        let f = self.f;
        let entry = f.layout.entry_block().ok_or("missing entry")?;
        let ident = format!("fn{}", id.as_u32());
        self.prototype(&ident, name, &f.signature)?;
        let decl =
            |v: Value| -> Result<String> { Ok(format!("{} {v}", ctype(f.dfg.value_type(v))?)) };
        let args = f
            .dfg
            .block_params(entry)
            .iter()
            .map(|&v| decl(v))
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        if self.measure_stack {
            writeln!(s, "__attribute__((noipa))")?;
        }
        writeln!(
            s,
            "{} {ident}({}) {{",
            result(&f.signature)?,
            if args.is_empty() { "void" } else { &args }
        )?;
        for (slot, d) in f.sized_stack_slots.iter() {
            writeln!(
                s,
                "  _Alignas({}) unsigned char {slot}[{}];",
                1u64 << d.align_shift,
                d.size.max(1)
            )?;
        }
        let cfg = cranelift_codegen::flowgraph::ControlFlowGraph::with_function(f);
        let dom = cranelift_codegen::dominator_tree::DominatorTree::with_function(f, &cfg);
        let blocks = f
            .layout
            .blocks()
            .filter(|&b| dom.is_reachable(b))
            .collect::<Vec<_>>();
        // A use can precede its definition in layout order.
        for &b in &blocks {
            if b != entry {
                for &v in f.dfg.block_params(b) {
                    writeln!(s, "  {};", decl(v)?)?;
                }
            }
            for inst in f.layout.block_insts(b) {
                for &v in f.dfg.inst_results(inst) {
                    writeln!(s, "  {};", decl(v)?)?;
                }
            }
        }
        for b in blocks {
            writeln!(s, "{b}: ;")?;
            for inst in f.layout.block_insts(b) {
                self.c_inst(s, inst)?;
            }
        }
        writeln!(s, "}}")?;
        Ok(())
    }

    fn c_edge(&self, s: &mut String, edge: &ir::BlockCall) -> Result<()> {
        let dfg = &self.f.dfg;
        let dest = edge.block(&dfg.value_lists);
        let params = dfg.block_params(dest);
        writeln!(s, "{{")?;
        // Snapshot all incoming arguments before overwriting loop parameters.
        for (&v, arg) in params.iter().zip(edge.args(&dfg.value_lists)) {
            let a = dfg.resolve_aliases(arg.as_value().ok_or("exception edge")?);
            writeln!(s, "    __auto_type next_{v} = {a};")?;
        }
        for v in params {
            writeln!(s, "    {v} = next_{v};")?;
        }
        writeln!(s, "    goto {dest};\n  }}")?;
        Ok(())
    }

    fn c_inst(&mut self, s: &mut String, inst: ir::Inst) -> Result<()> {
        use O::*;
        let f = self.f;
        let d = &f.dfg.insts[inst];
        let op = d.opcode();
        let args = f
            .dfg
            .inst_args(inst)
            .iter()
            .map(|&v| f.dfg.resolve_aliases(v))
            .collect::<Vec<_>>();
        let results = f.dfg.inst_results(inst);
        let r = results.first().map(ToString::to_string).unwrap_or_default();
        let t = results
            .first()
            .map(|&v| f.dfg.value_type(v))
            .unwrap_or(ir::types::INVALID);
        let rt = if results.is_empty() {
            "void"
        } else {
            ctype(t)?
        };
        let input = |i: usize| f.dfg.value_type(args[i]);
        let unsupported = || format!("unsupported instruction {}", f.dfg.display_inst(inst));
        let [a, b, c] = [0, 1, 2].map(|i| args.get(i).map(ToString::to_string).unwrap_or_default());
        let expr = match op {
            Iconst => {
                let D::UnaryImm { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                format!("({rt})(int64_t){}ULL", imm.bits() as u64)
            }
            F32const | F64const => {
                let bits = crate::codegen::known::known_float_bits(&f.dfg, results[0])
                    .ok_or_else(unsupported)?;
                format!("BITS({rt}, (uint{}_t){bits}ULL)", t.bits())
            }
            Iadd | Fadd => format!("{a} + {b}"),
            Isub | Fsub => format!("{a} - {b}"),
            Imul if t.bits() < 32 => format!("(unsigned){a} * {b}"),
            Imul | Fmul => format!("{a} * {b}"),
            Fdiv => format!("{a} / {b}"),
            Ineg | Fneg => format!("-{a}"),
            Band | Bor | Bxor | Bnot | Bitselect => {
                let raw = match t.bits() {
                    8 => "uint8_t",
                    16 => "uint16_t",
                    32 => "uint32_t",
                    64 => "uint64_t",
                    128 => "u128",
                    _ => return Err(unsupported().into()),
                };
                let x = format!("BITS({raw},{a})");
                let y = format!("BITS({raw},{b})");
                let v = match op {
                    Band => format!("{x} & {y}"),
                    Bor => format!("{x} | {y}"),
                    Bxor => format!("{x} ^ {y}"),
                    Bnot => format!("~{x}"),
                    _ => format!("({x} & {y}) | (~{x} & BITS({raw},{c}))"),
                };
                format!("BITS({rt}, ({raw})({v}))")
            }
            Bitcast => format!("BITS({rt},{a})"),
            Sextend => format!("({}){a}", signed(input(0))?),
            Uextend | Ireduce => format!("({rt}){a}"),
            Isplit => {
                writeln!(s, "  {} = {a} >> {};", results[1], t.bits())?;
                a
            }
            Iconcat => format!("{a} | (({rt}){b} << {})", input(0).bits()),
            Umulhi if t == ir::types::I64 => format!("((u128){a} * {b}) >> 64"),
            Rotl | Rotr => {
                // Both counts must stay below the width, even for a zero rotation.
                let mask = t.bits() - 1;
                let lhs = if t.bits() < 32 {
                    format!("(unsigned){a}")
                } else {
                    a
                };
                let (first, second) = if op == Rotl {
                    ("<<", ">>")
                } else {
                    (">>", "<<")
                };
                format!("({lhs} {first} ({b} & {mask})) | ({lhs} {second} ((0u - {b}) & {mask}))")
            }
            Ishl | Sshr | Ushr => {
                let lhs = match op {
                    Sshr => format!("({}){a}", signed(t)?),
                    Ishl if t.bits() < 32 => format!("(unsigned){a}"),
                    _ => a,
                };
                format!(
                    "{lhs} {} ({b} & {})",
                    if op == Ishl { "<<" } else { ">>" },
                    t.lane_bits() - 1
                )
            }
            Udiv | Sdiv | Urem | Srem => {
                writeln!(s, "  if (!{b}) __builtin_trap();")?;
                match op {
                    Udiv => format!("{a} / {b}"),
                    Urem => format!("{a} % {b}"),
                    _ => {
                        let st = signed(t)?;
                        if op == Sdiv {
                            writeln!(
                                s,
                                "  if ({a} == (({rt})1 << {}) && ({st}){b} == -1) __builtin_trap();",
                                t.bits() - 1
                            )?;
                            format!("({st}){a} / ({st}){b}")
                        } else {
                            format!("({st}){b} == -1 ? 0 : ({st}){a} % ({st}){b}")
                        }
                    }
                }
            }
            SaddOverflow | UaddOverflow | SsubOverflow | UsubOverflow | SmulOverflow
            | UmulOverflow => {
                let ty = if matches!(op, SaddOverflow | SsubOverflow | SmulOverflow) {
                    signed(t)?
                } else {
                    rt
                };
                let kind = match op {
                    SaddOverflow | UaddOverflow => "add",
                    SsubOverflow | UsubOverflow => "sub",
                    _ => "mul",
                };
                writeln!(
                    s,
                    "  {{ {ty} tmp; {} = __builtin_{kind}_overflow(({ty}){a}, ({ty}){b}, &tmp); {r} = tmp; }}",
                    results[1]
                )?;
                return Ok(());
            }
            Smin | Smax | Umin | Umax => {
                let ty = if matches!(op, Smin | Smax) {
                    signed(t)?
                } else {
                    rt
                };
                let cmp = if matches!(op, Smin | Umin) { "<" } else { ">" };
                format!("({ty}){a} {cmp} ({ty}){b} ? {a} : {b}")
            }
            Icmp => {
                use ir::condcodes::IntCC::*;
                let D::IntCompare { cond, .. } = d else {
                    return Err(unsupported().into());
                };
                let cmp = match cond {
                    Equal => "==",
                    NotEqual => "!=",
                    SignedLessThan | UnsignedLessThan => "<",
                    SignedGreaterThan | UnsignedGreaterThan => ">",
                    SignedLessThanOrEqual | UnsignedLessThanOrEqual => "<=",
                    SignedGreaterThanOrEqual | UnsignedGreaterThanOrEqual => ">=",
                };
                let ty = if matches!(
                    cond,
                    SignedLessThan
                        | SignedLessThanOrEqual
                        | SignedGreaterThan
                        | SignedGreaterThanOrEqual
                ) {
                    signed(input(0))?
                } else {
                    ctype(input(0))?
                };
                format!("({rt})(({ty}){a} {cmp} ({ty}){b})")
            }
            Select => format!("{a} ? {b} : {c}"),
            Jump | Brif | BrTable => {
                let edges = d.branch_destination(&f.dfg.jump_tables, &f.dfg.exception_tables);
                match op {
                    Jump => self.c_edge(s, &edges[0])?,
                    Brif => {
                        write!(s, "  if ({a}) ")?;
                        self.c_edge(s, &edges[0])?;
                        write!(s, "  else ")?;
                        self.c_edge(s, &edges[1])?;
                    }
                    _ => {
                        writeln!(s, "  switch ({a}) {{")?;
                        for (i, edge) in edges[1..].iter().enumerate() {
                            write!(s, "  case {i}: ")?;
                            self.c_edge(s, edge)?;
                        }
                        write!(s, "  default: ")?;
                        self.c_edge(s, &edges[0])?;
                        writeln!(s, "  }}")?;
                    }
                }
                return Ok(());
            }
            Return => {
                match args.len() {
                    0 => writeln!(s, "  return;")?,
                    1 => writeln!(s, "  return {a};")?,
                    2 => writeln!(s, "  return (pair){{{a},{b}}};")?,
                    _ => return Err(unsupported().into()),
                }
                return Ok(());
            }
            FuncAddr => {
                let D::FuncAddr { func_ref, .. } = d else {
                    return Err(unsupported().into());
                };
                format!("(uintptr_t)&{}", self.c_callee(*func_ref)?)
            }
            Call | ReturnCall | CallIndirect | ReturnCallIndirect => {
                let (callee, values) = match d {
                    D::Call { func_ref, .. } => (self.c_callee(*func_ref)?, args.as_slice()),
                    D::CallIndirect { sig_ref, .. } => {
                        let sig = &f.dfg.signatures[*sig_ref];
                        (
                            format!("(({} (*)({})){a})", result(sig)?, params(sig)?),
                            &args[1..],
                        )
                    }
                    _ => return Err(unsupported().into()),
                };
                let values = values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let call = format!("{callee}({values})");
                if matches!(op, ReturnCall | ReturnCallIndirect) {
                    writeln!(s, "  return {call};")?;
                } else {
                    match results {
                        [] => writeln!(s, "  {call};")?,
                        [v] => writeln!(s, "  {v} = {call};")?,
                        [x, y] => {
                            writeln!(s, "  {{ pair tmp = {call}; {x} = tmp.lo; {y} = tmp.hi; }}")?
                        }
                        _ => return Err(unsupported().into()),
                    }
                }
                return Ok(());
            }
            StackAddr => {
                let D::StackAddr {
                    stack_slot, offset, ..
                } = d
                else {
                    return Err(unsupported().into());
                };
                format!("(uintptr_t){stack_slot} + ({})", i32::from(*offset))
            }
            SymbolValue => {
                let D::UnaryGlobalValue { global_value, .. } = d else {
                    return Err(unsupported().into());
                };
                let ir::GlobalValueData::Symbol {
                    name,
                    offset,
                    tls: false,
                    ..
                } = &f.global_values[*global_value]
                else {
                    return Err(unsupported().into());
                };
                let (1, index, addend) = self.symbol(name)? else {
                    return Err(unsupported().into());
                };
                self.data.insert(DataId::from_u32(index));
                format!(
                    "(uintptr_t)__plenty_external_data_{index} + ({})",
                    offset.bits() + addend
                )
            }
            Load | Store | Uload8 | Uload16 | Uload32 | Sload8 | Sload16 | Sload32 | Istore8
            | Istore16 | Istore32 => {
                let (addr, offset, store) = match d {
                    D::Load { offset, .. } => (a.as_str(), offset, false),
                    D::Store { offset, .. } => (b.as_str(), offset, true),
                    _ => return Err(unsupported().into()),
                };
                let ptr = format!("(void *)({addr} + ({}))", i32::from(*offset));
                let ty = match op {
                    Uload8 | Istore8 => "uint8_t",
                    Uload16 | Istore16 => "uint16_t",
                    Uload32 | Istore32 => "uint32_t",
                    Sload8 => "int8_t",
                    Sload16 => "int16_t",
                    Sload32 => "int32_t",
                    Store => ctype(input(0))?,
                    _ => rt,
                };
                // Loads and stores can be unaligned, including vector accesses.
                if store {
                    writeln!(
                        s,
                        "  {{ {ty} tmp = {a}; __builtin_memcpy({ptr}, &tmp, sizeof(tmp)); }}"
                    )?;
                } else {
                    writeln!(
                        s,
                        "  {{ {ty} tmp; __builtin_memcpy(&tmp, {ptr}, sizeof(tmp)); {r} = tmp; }}"
                    )?;
                }
                return Ok(());
            }
            Trap => {
                writeln!(s, "  __builtin_trap();")?;
                return Ok(());
            }
            Fence => {
                writeln!(s, "  __atomic_thread_fence(__ATOMIC_SEQ_CST);")?;
                return Ok(());
            }
            AtomicLoad => format!("__atomic_load_n(({rt} *){a}, __ATOMIC_SEQ_CST)"),
            AtomicStore => {
                writeln!(
                    s,
                    "  __atomic_store_n(({} *){b}, {a}, __ATOMIC_SEQ_CST);",
                    ctype(input(0))?
                )?;
                return Ok(());
            }
            AtomicCas => {
                writeln!(
                    s,
                    "  {r} = {b}; __atomic_compare_exchange_n(({rt} *){a}, &{r}, {c}, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);"
                )?;
                return Ok(());
            }
            AtomicRmw => {
                use ir::AtomicRmwOp as A;
                let D::AtomicRmw { op, .. } = d else {
                    return Err(unsupported().into());
                };
                let kind = match op {
                    A::Add => "fetch_add",
                    A::Sub => "fetch_sub",
                    A::And => "fetch_and",
                    A::Or => "fetch_or",
                    A::Xor => "fetch_xor",
                    A::Nand => "fetch_nand",
                    A::Xchg => "exchange_n",
                    A::Smin | A::Smax | A::Umin | A::Umax => {
                        let ty = if matches!(op, A::Smin | A::Smax) {
                            signed(t)?
                        } else {
                            rt
                        };
                        let cmp = if matches!(op, A::Smin | A::Umin) {
                            "<"
                        } else {
                            ">"
                        };
                        // Failed compare-exchange updates r to the newly observed
                        // value. Even an unchanged minimum must perform an RMW.
                        let next = format!("({ty}){r} {cmp} ({ty}){b} ? {r} : {b}");
                        writeln!(s, "  {r} = __atomic_load_n(({rt} *){a}, __ATOMIC_SEQ_CST);")?;
                        writeln!(
                            s,
                            "  while (!__atomic_compare_exchange_n(({rt} *){a}, &{r}, {next}, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)) {{}}"
                        )?;
                        return Ok(());
                    }
                };
                format!("__atomic_{kind}(({rt} *){a}, {b}, __ATOMIC_SEQ_CST)")
            }
            _ => self.c_numeric(inst, &args, t)?,
        };
        writeln!(s, "  {r} = {expr};")?;
        Ok(())
    }
    fn c_numeric(&self, inst: ir::Inst, args: &[Value], t: ir::Type) -> Result<String> {
        let f = self.f;
        let d = &f.dfg.insts[inst];
        let op = d.opcode();
        let rt = ctype(t)?;
        let unsupported = || format!("unsupported instruction {}", f.dfg.display_inst(inst));
        let [a, b] = [0, 1].map(|i| args.get(i).map(ToString::to_string).unwrap_or_default());
        use O::*;
        match op {
            Vconst => {
                let D::UnaryConst {
                    constant_handle, ..
                } = d
                else {
                    return Err(unsupported().into());
                };
                let bits = u128::from_le_bytes(
                    f.dfg
                        .constants
                        .get(*constant_handle)
                        .as_slice()
                        .try_into()
                        .map_err(|_| unsupported())?,
                );
                return Ok(format!(
                    "BITS({rt}, ((u128){}ULL << 64) | {}ULL)",
                    bits >> 64,
                    bits as u64
                ));
            }
            Splat => {
                return Ok(format!(
                    "({rt}){{{}}}",
                    vec![a; t.lane_count() as usize].join(", ")
                ));
            }
            ScalarToVector => return Ok(format!("({rt}){{{a}}}")),
            Extractlane => {
                let D::BinaryImm8 { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                return Ok(format!("{a}[{imm}]"));
            }
            Insertlane => {
                let D::TernaryImm8 { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                return Ok(format!("({{ {rt} tmp = {a}; tmp[{imm}] = {b}; tmp; }})"));
            }
            Shuffle => {
                let D::Shuffle { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                let mask = f
                    .dfg
                    .immediates
                    .get(*imm)
                    .ok_or_else(unsupported)?
                    .as_slice();
                if mask.len() != 16 || mask.iter().any(|&v| v >= 32) {
                    return Err(unsupported().into());
                }
                return Ok(format!(
                    "__builtin_shufflevector({a}, {b}, {})",
                    mask.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            UwidenLow | UwidenHigh => {
                let lanes = t.lane_count();
                let start = if op == UwidenHigh { lanes } else { 0 };
                let values = (start..start + lanes)
                    .map(|i| format!("{a}[{i}]"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Ok(format!("({rt}){{{values}}}"));
            }
            FvpromoteLow | Fvdemote => return Ok(format!("({rt}){{{a}[0], {a}[1]}}")),
            _ => {}
        }
        let input = f
            .dfg
            .value_type(*args.first().ok_or_else(unsupported)?)
            .lane_type();
        let lane = |i: u32| -> Result<String> {
            let (a, b) = if t.is_vector() {
                (format!("{a}[{i}]"), format!("{b}[{i}]"))
            } else {
                (a.clone(), b.clone())
            };
            Ok(match op {
                Fcmp => {
                    use ir::condcodes::FloatCC::*;
                    let D::FloatCompare { cond, .. } = d else {
                        return Err(unsupported().into());
                    };
                    let nan = format!("__builtin_isunordered({a}, {b})");
                    let cmp = match cond {
                        Ordered => format!("!{nan}"),
                        Unordered => nan,
                        Equal => format!("{a} == {b}"),
                        NotEqual => format!("{a} != {b}"),
                        OrderedNotEqual => format!("!{nan} && {a} != {b}"),
                        UnorderedOrEqual => format!("{nan} || {a} == {b}"),
                        LessThan => format!("{a} < {b}"),
                        LessThanOrEqual => format!("{a} <= {b}"),
                        GreaterThan => format!("{a} > {b}"),
                        GreaterThanOrEqual => format!("{a} >= {b}"),
                        UnorderedOrLessThan => format!("!({a} >= {b})"),
                        UnorderedOrLessThanOrEqual => format!("!({a} > {b})"),
                        UnorderedOrGreaterThan => format!("!({a} <= {b})"),
                        UnorderedOrGreaterThanOrEqual => format!("!({a} < {b})"),
                    };
                    if t.is_vector() {
                        format!("-({cmp})")
                    } else {
                        cmp
                    }
                }
                FcvtFromSint => format!("({}){a}", signed(input)?),
                FcvtFromUint | Fpromote | Fdemote => a,
                FcvtToSintSat | FcvtToUintSat => {
                    let lane = t.lane_type();
                    let (cast, lo, hi) = if op == FcvtToSintSat {
                        (
                            signed(lane)?,
                            format!("INT{}_MIN", lane.bits()),
                            format!("INT{}_MAX", lane.bits()),
                        )
                    } else {
                        (
                            ctype(lane)?,
                            "0".to_string(),
                            format!("UINT{}_MAX", lane.bits()),
                        )
                    };
                    format!(
                        "__builtin_isnan({a}) ? 0 : {a} <= {lo} ? {lo} : {a} >= {hi} ? {hi} : ({cast}){a}"
                    )
                }
                Sqrt | Ceil | Floor | Trunc | Nearest | Fabs => {
                    let kind = if op == Nearest {
                        "roundeven".into()
                    } else {
                        op.to_string()
                    };
                    let suffix = if input == ir::types::F32 { "f" } else { "" };
                    format!("__builtin_{kind}{suffix}({a})")
                }
                _ => return Err(unsupported().into()),
            })
        };
        if t.is_vector() {
            Ok(format!(
                "({rt}){{{}}}",
                (0..t.lane_count())
                    .map(lane)
                    .collect::<Result<Vec<_>>>()?
                    .join(", ")
            ))
        } else {
            lane(0)
        }
    }
}

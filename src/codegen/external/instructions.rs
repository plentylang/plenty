//! Translate scalar instructions, calls, memory accesses and branches.
use super::*;

impl Lower<'_> {
    pub(super) fn instruction(&mut self, s: &mut String, inst: ir::Inst) -> Result<()> {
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
        let r = results.first().map(|v| format!("%{v}")).unwrap_or_default();
        let rt = results
            .first()
            .map(|&v| ty(f.dfg.value_type(v)))
            .transpose()?
            .unwrap_or("void");
        let a = |i: usize| self.typed(args[i]);
        let unsupported = || format!("unsupported instruction {}", f.dfg.display_inst(inst));
        match op {
            Fence => writeln!(s, "fence seq_cst")?,
            AtomicLoad | AtomicStore | AtomicCas | AtomicRmw => self.atomic(s, inst)?,
            Vconst | ScalarToVector | Splat | Extractlane | Insertlane | Shuffle | FvpromoteLow
            | UwidenLow | UwidenHigh | Fvdemote | Bitselect => self.vector(s, inst)?,
            FcvtFromSint | FcvtFromUint | Fpromote | Fdemote => {
                let cast = match op {
                    FcvtFromSint => "sitofp",
                    FcvtFromUint => "uitofp",
                    Fpromote => "fpext",
                    _ => "fptrunc",
                };
                writeln!(s, "{r} = {cast} {} to {rt}", a(0)?)?;
            }
            FcvtToSintSat | FcvtToUintSat | Sqrt | Ceil | Floor | Trunc | Nearest | Fabs => {
                // Rust-style saturating conversion clamps out-of-range values
                // and returns zero for NaN. Plain fptosi would produce poison.
                let input = f.dfg.value_type(args[0]);
                let suffix = match input {
                    ir::types::F32 => "f32",
                    ir::types::F64 => "f64",
                    ir::types::F64X2 => "v2f64",
                    ir::types::F32X4 => "v4f32",
                    _ => return Err(unsupported().into()),
                };
                let operation = match op {
                    FcvtToSintSat | FcvtToUintSat => {
                        let kind = if op == FcvtToSintSat {
                            "fptosi"
                        } else {
                            "fptoui"
                        };
                        let output = f.dfg.value_type(results[0]);
                        let result = if output.is_vector() {
                            format!("v{}{}", output.lane_count(), output.lane_type())
                        } else {
                            rt.to_string()
                        };
                        format!("{kind}.sat.{result}")
                    }
                    Nearest => "roundeven".into(),
                    _ => op.to_string(),
                };
                let function = format!("@llvm.{operation}.{suffix}");
                self.declarations
                    .insert(format!("declare {rt} {function}({})", ty(input)?));
                writeln!(s, "{r} = call {rt} {function}({})", self.typed(args[0])?)?;
            }
            F32const | F64const => {
                let bits = crate::codegen::known::known_float_bits(&f.dfg, results[0])
                    .ok_or_else(unsupported)?;
                writeln!(
                    s,
                    "{r} = bitcast i{} {bits} to {rt}",
                    f.dfg.value_type(results[0]).bits()
                )?;
            }
            Fneg => writeln!(s, "{r} = fneg {}", a(0)?)?,
            Fcmp => {
                use ir::condcodes::FloatCC::*;
                let D::FloatCompare { cond, .. } = d else {
                    return Err(unsupported().into());
                };
                let pred = match cond {
                    Ordered => "ord",
                    Unordered => "uno",
                    Equal => "oeq",
                    NotEqual => "une",
                    OrderedNotEqual => "one",
                    UnorderedOrEqual => "ueq",
                    LessThan => "olt",
                    LessThanOrEqual => "ole",
                    GreaterThan => "ogt",
                    GreaterThanOrEqual => "oge",
                    UnorderedOrLessThan => "ult",
                    UnorderedOrLessThanOrEqual => "ule",
                    UnorderedOrGreaterThan => "ugt",
                    UnorderedOrGreaterThanOrEqual => "uge",
                };
                writeln!(s, "%cmp{inst} = fcmp {pred} {}, %{}", a(0)?, args[1])?;
                self.comparison(s, inst)?;
            }
            Udiv | Sdiv | Urem | Srem => {
                // LLVM division by zero and signed MIN / -1 are undefined.
                // CLIF traps on these, except MIN % -1 which produces zero.
                let bits = f.dfg.value_type(args[0]).bits();
                let rhs = args[1];
                writeln!(s, "%zero{inst} = icmp eq {rt} %{rhs}, 0")?;
                let mut bad = format!("%zero{inst}");
                let mut divisor = format!("%{rhs}");
                if matches!(op, Sdiv | Srem) {
                    let min = 1u128 << (bits - 1);
                    writeln!(
                        s,
                        "%min{inst} = icmp eq {}, {min}\n%neg{inst} = icmp eq {rt} %{rhs}, -1\n%ov{inst} = and i1 %min{inst}, %neg{inst}",
                        a(0)?
                    )?;
                    if op == Sdiv {
                        writeln!(s, "%bad{inst} = or i1 %zero{inst}, %ov{inst}")?;
                        bad = format!("%bad{inst}");
                    } else {
                        writeln!(s, "%safe{inst} = select i1 %ov{inst}, {rt} 1, {rt} %{rhs}")?;
                        divisor = format!("%safe{inst}");
                    }
                }
                self.declarations.insert("declare void @llvm.trap()".into());
                writeln!(
                    s,
                    "br i1 {bad}, label %fail{inst}, label %ok{inst}\nfail{inst}:\ncall void @llvm.trap()\nunreachable\nok{inst}:\n{r} = {op} {}, {divisor}",
                    self.typed(args[0])?
                )?;
            }
            Iconst => {
                if let D::UnaryImm { imm, .. } = d {
                    writeln!(s, "{r} = add {rt} 0, {}", imm.bits())?
                }
            }
            Uextend | Sextend | Ireduce | Bitcast => {
                let cast = match op {
                    Uextend => "zext",
                    Sextend => "sext",
                    Ireduce => "trunc",
                    _ => "bitcast",
                };
                writeln!(s, "{r} = {cast} {} to {rt}", a(0)?)?;
            }
            Isplit => {
                let bits = f.dfg.value_type(results[0]).bits();
                writeln!(
                    s,
                    "{r} = trunc {} to {rt}\n%hi{inst} = lshr {}, {bits}\n%{} = trunc i{} %hi{inst} to {rt}",
                    a(0)?,
                    a(0)?,
                    results[1],
                    bits * 2
                )?;
            }
            Iconcat => {
                let bits = f.dfg.value_type(args[0]).bits();
                writeln!(
                    s,
                    "%lo{inst} = zext {} to {rt}\n%hi{inst} = zext {} to {rt}\n%sh{inst} = shl {rt} %hi{inst}, {bits}\n{r} = or {rt} %lo{inst}, %sh{inst}",
                    a(0)?,
                    a(1)?
                )?;
            }
            Band | Bor | Bxor | Bnot if f.dfg.value_type(results[0]).lane_type().is_float() => {
                // CLIF bitwise operations also accept float masks. Preserve
                // signed zero and NaN payloads by working on the raw bits.
                let bits = f.dfg.value_type(results[0]).bits();
                writeln!(s, "%lhs{inst} = bitcast {} to i{bits}", a(0)?)?;
                if op == Bnot {
                    writeln!(s, "%raw{inst} = xor i{bits} %lhs{inst}, -1")?;
                } else {
                    let bin = match op {
                        Band => "and",
                        Bor => "or",
                        _ => "xor",
                    };
                    writeln!(s, "%rhs{inst} = bitcast {} to i{bits}", a(1)?)?;
                    writeln!(s, "%raw{inst} = {bin} i{bits} %lhs{inst}, %rhs{inst}")?;
                }
                writeln!(s, "{r} = bitcast i{bits} %raw{inst} to {rt}")?;
            }
            Iadd | Isub | Imul | Band | Bor | Bxor | Fadd | Fsub | Fmul | Fdiv => {
                let bin = match op {
                    Iadd => "add",
                    Isub => "sub",
                    Imul => "mul",
                    Band => "and",
                    Bor => "or",
                    Bxor => "xor",
                    Fadd => "fadd",
                    Fsub => "fsub",
                    Fmul => "fmul",
                    _ => "fdiv",
                };
                writeln!(s, "{r} = {bin} {}, %{}", a(0)?, args[1])?;
            }
            Smax | Smin | Umax | Umin => {
                let pred = match op {
                    Smax => "sgt",
                    Smin => "slt",
                    Umax => "ugt",
                    _ => "ult",
                };
                writeln!(
                    s,
                    "%cmp{inst} = icmp {pred} {}, %{}\n{r} = select i1 %cmp{inst}, {}, {}",
                    a(0)?,
                    args[1],
                    a(0)?,
                    a(1)?
                )?;
            }
            Umulhi if rt == "i64" => {
                writeln!(
                    s,
                    "%lhs{inst} = zext {} to i128\n%rhs{inst} = zext {} to i128\n%prod{inst} = mul i128 %lhs{inst}, %rhs{inst}\n%high{inst} = lshr i128 %prod{inst}, 64\n{r} = trunc i128 %high{inst} to i64",
                    a(0)?,
                    a(1)?
                )?;
            }
            Ineg => writeln!(s, "{r} = sub {rt} 0, %{}", args[0])?,
            Bnot => writeln!(s, "{r} = xor {}, -1", a(0)?)?,
            Ishl | Ushr | Sshr | Rotl | Rotr => {
                let bits = f.dfg.value_type(args[0]).bits();
                let rhs = f.dfg.value_type(args[1]).bits();
                let count = if rhs == bits {
                    format!("%{}", args[1])
                } else {
                    let cast = if rhs < bits { "zext" } else { "trunc" };
                    writeln!(s, "%count{inst} = {cast} {} to {rt}", a(1)?)?;
                    format!("%count{inst}")
                };
                if matches!(op, Rotl | Rotr) {
                    let kind = if op == Rotl { "fshl" } else { "fshr" };
                    let intrinsic = format!("@llvm.{kind}.{rt}");
                    let value = a(0)?;
                    self.declarations
                        .insert(format!("declare {rt} {intrinsic}({rt}, {rt}, {rt})"));
                    writeln!(
                        s,
                        "{r} = call {rt} {intrinsic}({value}, {value}, {rt} {count})"
                    )?;
                    return Ok(());
                }
                let shift = match op {
                    Ishl => "shl",
                    Ushr => "lshr",
                    _ => "ashr",
                };
                // CLIF masks the count. Overshifts produce poison in LLVM.
                writeln!(
                    s,
                    "%mask{inst} = and {rt} {count}, {}\n{r} = {shift} {}, %mask{inst}",
                    bits - 1,
                    a(0)?
                )?;
            }
            SaddOverflow | UaddOverflow | SsubOverflow | UsubOverflow | SmulOverflow
            | UmulOverflow => {
                let kind = match op {
                    SaddOverflow => "sadd",
                    UaddOverflow => "uadd",
                    SsubOverflow => "ssub",
                    UsubOverflow => "usub",
                    SmulOverflow => "smul",
                    _ => "umul",
                };
                let intrinsic = format!("@llvm.{kind}.with.overflow.{rt}");
                let pair = format!("{{ {rt}, i1 }}");
                self.declarations
                    .insert(format!("declare {pair} {intrinsic}({rt}, {rt})"));
                writeln!(
                    s,
                    "%pair{inst} = call {pair} {intrinsic}({}, {})\n{r} = extractvalue {pair} %pair{inst}, 0\n%ov{inst} = extractvalue {pair} %pair{inst}, 1\n%{} = zext i1 %ov{inst} to i8",
                    self.typed(args[0])?,
                    self.typed(args[1])?,
                    results[1]
                )?;
            }
            Icmp => {
                let D::IntCompare { cond, .. } = d else {
                    return Err(unsupported().into());
                };
                writeln!(s, "%cmp{inst} = icmp {cond} {}, %{}", a(0)?, args[1])?;
                self.comparison(s, inst)?;
            }
            Select => writeln!(
                s,
                "%test{inst} = icmp ne {}, 0\n{r} = select i1 %test{inst}, {}, {}",
                a(0)?,
                a(1)?,
                a(2)?
            )?,
            Jump | Brif | BrTable => {
                let edges = d.branch_destination(&f.dfg.jump_tables, &f.dfg.exception_tables);
                if op == BrTable {
                    // CLIF reserves the first edge for out-of-range indices.
                    writeln!(s, "switch {}, label %edge{inst}_0 [", a(0)?)?;
                    for i in 1..edges.len() {
                        writeln!(s, "i32 {}, label %edge{inst}_{i}", i - 1)?;
                    }
                    writeln!(s, "]")?;
                } else if op == Jump {
                    writeln!(s, "br label %edge{inst}_0")?
                } else {
                    writeln!(
                        s,
                        "%test{inst} = icmp ne {}, 0\nbr i1 %test{inst}, label %edge{inst}_0, label %edge{inst}_1",
                        a(0)?
                    )?
                }
                for (i, edge) in edges.iter().enumerate() {
                    writeln!(
                        s,
                        "edge{inst}_{i}:\nbr label %{}",
                        edge.block(&f.dfg.value_lists)
                    )?;
                }
            }
            Return => match args.as_slice() {
                [] => writeln!(s, "ret void")?,
                [_] => writeln!(s, "ret {}", a(0)?)?,
                [_, _] => {
                    let pair = returns(&f.signature)?;
                    writeln!(
                        s,
                        "%first{inst} = insertvalue {pair} poison, {}, 0\n%both{inst} = insertvalue {pair} %first{inst}, {}, 1\nret {pair} %both{inst}",
                        a(0)?,
                        a(1)?
                    )?;
                }
                _ => return Err(unsupported().into()),
            },
            FuncAddr => {
                let D::FuncAddr { func_ref, .. } = d else {
                    return Err(unsupported().into());
                };
                let (symbol, _) = self.callee(*func_ref)?;
                writeln!(s, "{r} = ptrtoint ptr {symbol} to i64")?;
            }
            Call | ReturnCall | CallIndirect | ReturnCallIndirect => {
                let (symbol, sig_ref, values) = match d {
                    D::Call { func_ref, .. } => {
                        let (symbol, sig) = self.callee(*func_ref)?;
                        (symbol, sig, args.as_slice())
                    }
                    D::CallIndirect { sig_ref, .. } => {
                        writeln!(s, "%callee{inst} = inttoptr {} to ptr", a(0)?)?;
                        (format!("%callee{inst}"), *sig_ref, &args[1..])
                    }
                    _ => return Err(unsupported().into()),
                };
                let ret = returns(&f.dfg.signatures[sig_ref])?;
                let params = values
                    .iter()
                    .map(|&v| self.typed(v))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                let tail = matches!(op, ReturnCall | ReturnCallIndirect);
                let dest = if tail || results.len() > 1 {
                    format!("%call{inst}")
                } else {
                    r
                };
                if ret != "void" {
                    write!(s, "{dest} = ")?
                }
                if tail {
                    write!(s, "tail ")?
                }
                writeln!(s, "call {ret} {symbol}({params})")?;
                if tail {
                    if ret == "void" {
                        writeln!(s, "ret void")?
                    } else {
                        writeln!(s, "ret {ret} {dest}")?
                    }
                } else if results.len() > 1 {
                    for (i, v) in results.iter().enumerate() {
                        writeln!(s, "%{v} = extractvalue {ret} {dest}, {i}")?;
                    }
                }
            }
            StackAddr => {
                if let D::StackAddr {
                    stack_slot, offset, ..
                } = d
                {
                    writeln!(
                        s,
                        "%base{inst} = ptrtoint ptr %{stack_slot} to i64\n{r} = add i64 %base{inst}, {}",
                        i32::from(*offset)
                    )?;
                }
            }
            SymbolValue => {
                if let D::UnaryGlobalValue { global_value, .. } = d {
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
                    writeln!(
                        s,
                        "%base{inst} = ptrtoint ptr @__plenty_external_data_{index} to i64\n{r} = add i64 %base{inst}, {}",
                        offset.bits() + addend
                    )?;
                }
            }
            Load | Store | Uload8 | Uload16 | Uload32 | Sload8 | Sload16 | Sload32 | Istore8
            | Istore16 | Istore32 => {
                let (addr, offset) = match d {
                    D::Load { arg, offset, .. } => (*arg, *offset),
                    D::Store { args, offset, .. } => (args[1], *offset),
                    _ => return Err(unsupported().into()),
                };
                writeln!(
                    s,
                    "%addr{inst} = add i64 %{}, {}\n%p{inst} = inttoptr i64 %addr{inst} to ptr",
                    f.dfg.resolve_aliases(addr),
                    i32::from(offset)
                )?;
                let narrow = match op {
                    Uload8 | Sload8 | Istore8 => "i8",
                    Uload16 | Sload16 | Istore16 => "i16",
                    _ => "i32",
                };
                match op {
                    Load => writeln!(s, "{r} = load {rt}, ptr %p{inst}, align 1")?,
                    Store => writeln!(s, "store {}, ptr %p{inst}, align 1", a(0)?)?,
                    Istore8 | Istore16 | Istore32 => writeln!(
                        s,
                        "%tr{inst} = trunc {} to {narrow}\nstore {narrow} %tr{inst}, ptr %p{inst}, align 1",
                        a(0)?
                    )?,
                    _ => {
                        let ext = if matches!(op, Uload8 | Uload16 | Uload32) {
                            "zext"
                        } else {
                            "sext"
                        };
                        writeln!(
                            s,
                            "%ld{inst} = load {narrow}, ptr %p{inst}, align 1\n{r} = {ext} {narrow} %ld{inst} to {rt}"
                        )?
                    }
                }
            }
            Trap => {
                self.declarations.insert("declare void @llvm.trap()".into());
                writeln!(s, "call void @llvm.trap()\nunreachable")?;
            }
            _ => return Err(unsupported().into()),
        }
        Ok(())
    }

    // CLIF strengthens all source orderings to sequential consistency.
    // Atomic slots are naturally aligned even for narrow payloads.
    fn atomic(&self, s: &mut String, inst: ir::Inst) -> Result<()> {
        use O::*;
        let f = self.f;
        let d = &f.dfg.insts[inst];
        let op = d.opcode();
        let args = f.dfg.inst_args(inst);
        let results = f.dfg.inst_results(inst);
        let a = |i: usize| self.typed(args[i]);
        let (address, value) = if op == AtomicStore {
            (args[1], args[0])
        } else {
            (args[0], results[0])
        };
        let r = format!("%{value}");
        let rt = ty(f.dfg.value_type(value))?;
        let align = f.dfg.value_type(value).bytes();
        writeln!(s, "%p{inst} = inttoptr {} to ptr", self.typed(address)?)?;
        match op {
            AtomicLoad => writeln!(
                s,
                "{r} = load atomic {rt}, ptr %p{inst} seq_cst, align {align}"
            )?,
            AtomicStore => writeln!(
                s,
                "store atomic {}, ptr %p{inst} seq_cst, align {align}",
                a(0)?
            )?,
            AtomicCas => {
                // CLIF returns only the previous value. The shared
                // lowering computes success by comparing it to expected.
                writeln!(
                    s,
                    "%cas{inst} = cmpxchg ptr %p{inst}, {}, {} seq_cst seq_cst, align {align}",
                    a(1)?,
                    a(2)?
                )?;
                writeln!(s, "{r} = extractvalue {{ {rt}, i1 }} %cas{inst}, 0")?;
            }
            _ => {
                use ir::AtomicRmwOp;
                let D::AtomicRmw { op, .. } = d else {
                    return Err("expected atomic read-modify-write".into());
                };
                let operation = match op {
                    AtomicRmwOp::Add => "add",
                    AtomicRmwOp::Sub => "sub",
                    AtomicRmwOp::And => "and",
                    AtomicRmwOp::Or => "or",
                    AtomicRmwOp::Xor => "xor",
                    AtomicRmwOp::Nand => "nand",
                    AtomicRmwOp::Xchg => "xchg",
                    AtomicRmwOp::Smin => "min",
                    AtomicRmwOp::Smax => "max",
                    AtomicRmwOp::Umin => "umin",
                    AtomicRmwOp::Umax => "umax",
                };
                writeln!(
                    s,
                    "{r} = atomicrmw {operation} ptr %p{inst}, {} seq_cst, align {align}",
                    a(1)?
                )?;
            }
        }

        Ok(())
    }
}

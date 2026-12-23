//! LLVM uses i1 predicates. CLIF uses full-width masks for vector lanes.
use super::*;

impl Lower<'_> {
    pub(super) fn comparison(&self, s: &mut String, inst: ir::Inst) -> Result<()> {
        let r = self.f.dfg.inst_results(inst)[0];
        let result = self.f.dfg.value_type(r);
        if result.is_vector() {
            writeln!(
                s,
                "%{r} = sext <{} x i1> %cmp{inst} to {}",
                result.lane_count(),
                ty(result)?
            )?;
        } else {
            writeln!(s, "%{r} = zext i1 %cmp{inst} to i8")?;
        }
        Ok(())
    }

    pub(super) fn vector(&self, s: &mut String, inst: ir::Inst) -> Result<()> {
        use O::*;
        let f = self.f;
        let d = &f.dfg.insts[inst];
        let op = d.opcode();
        let args = f.dfg.inst_args(inst);
        let results = f.dfg.inst_results(inst);
        let r = format!("%{}", results[0]);
        let result = f.dfg.value_type(results[0]);
        let rt = ty(result)?;
        let a = |i: usize| self.typed(args[i]);
        let unsupported = || {
            format!(
                "unsupported vector instruction {}",
                f.dfg.display_inst(inst)
            )
        };
        match op {
            UwidenLow | UwidenHigh => {
                let lanes = result.lane_count();
                let start = if op == UwidenHigh { lanes } else { 0 };
                let mask = (start..start + lanes)
                    .map(|i| format!("i32 {i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let input = f.dfg.value_type(args[0]);
                writeln!(
                    s,
                    "%half{inst} = shufflevector {}, {} poison, <{lanes} x i32> <{mask}>",
                    a(0)?,
                    ty(input)?
                )?;
                writeln!(
                    s,
                    "{r} = zext <{lanes} x {}> %half{inst} to {rt}",
                    input.lane_type()
                )?;
            }
            Vconst => {
                let D::UnaryConst {
                    constant_handle, ..
                } = d
                else {
                    return Err(unsupported().into());
                };
                let bytes = f.dfg.constants.get(*constant_handle).as_slice();
                let bits = u128::from_le_bytes(bytes.try_into().map_err(|_| unsupported())?);
                writeln!(s, "{r} = bitcast i128 {bits} to {rt}")?;
            }
            ScalarToVector | Splat => {
                let lanes = f.dfg.value_type(results[0]).lane_count();
                if op == ScalarToVector {
                    writeln!(
                        s,
                        "{r} = insertelement {rt} zeroinitializer, {}, i32 0",
                        a(0)?
                    )?;
                } else {
                    writeln!(
                        s,
                        "%lane{inst} = insertelement {rt} poison, {}, i32 0",
                        a(0)?
                    )?;
                    writeln!(
                        s,
                        "{r} = shufflevector {rt} %lane{inst}, {rt} poison, <{lanes} x i32> zeroinitializer"
                    )?;
                }
            }
            Extractlane => {
                let D::BinaryImm8 { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                writeln!(s, "{r} = extractelement {}, i32 {imm}", a(0)?)?;
            }
            Insertlane => {
                let D::TernaryImm8 { imm, .. } = d else {
                    return Err(unsupported().into());
                };
                writeln!(s, "{r} = insertelement {}, {}, i32 {imm}", a(0)?, a(1)?)?;
            }

            Bitselect => {
                // Preserve arbitrary bit masks, including floating point data.
                let bits = result.bits();
                for (i, prefix) in ["mask", "yes", "no"].iter().enumerate() {
                    writeln!(s, "%{prefix}{inst} = bitcast {} to i{bits}", a(i)?)?;
                }
                writeln!(s, "%diff{inst} = xor i{bits} %yes{inst}, %no{inst}")?;
                writeln!(s, "%change{inst} = and i{bits} %mask{inst}, %diff{inst}")?;
                writeln!(s, "%chosen{inst} = xor i{bits} %change{inst}, %no{inst}")?;
                writeln!(s, "{r} = bitcast i{bits} %chosen{inst} to {rt}")?;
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
                if mask.len() != 16 || mask.iter().any(|&lane| lane >= 32) {
                    return Err(unsupported().into());
                }
                let indices = mask
                    .iter()
                    .map(|lane| format!("i32 {lane}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    s,
                    "{r} = shufflevector {}, {}, <16 x i32> <{indices}>",
                    a(0)?,
                    a(1)?
                )?;
            }
            FvpromoteLow => {
                writeln!(
                    s,
                    "%low{inst} = shufflevector {}, <4 x float> poison, <2 x i32> <i32 0, i32 1>",
                    a(0)?
                )?;
                writeln!(s, "{r} = fpext <2 x float> %low{inst} to {rt}")?;
            }
            Fvdemote => {
                // CLIF specifies zeros in the two unused upper lanes.
                writeln!(s, "%low{inst} = fptrunc {} to <2 x float>", a(0)?)?;
                writeln!(
                    s,
                    "{r} = shufflevector <2 x float> %low{inst}, <2 x float> zeroinitializer, <4 x i32> <i32 0, i32 1, i32 2, i32 3>"
                )?;
            }
            _ => return Err(unsupported().into()),
        }
        Ok(())
    }
}

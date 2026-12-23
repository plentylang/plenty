//! Map native compiler stack reports back to Plenty's checked call graph.
use super::*;
use crate::hash::HashMap;

impl Translation {
    pub(super) fn measure_frames(&mut self, backend: Backend, path: &Path) -> Result<()> {
        let report = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {backend:?} stack usage report: {e}"))?;
        let frames = parse(&report)?;
        for (id, name) in &self.functions {
            // GCC reports the C identifier, Clang the LLVM symbol.
            let key = match backend {
                Backend::Gcc => format!("fn{}", id.as_u32()),
                Backend::Llvm => name.clone(),
            };
            let bytes = frames
                .get(key.as_str())
                .ok_or_else(|| format!("missing {backend:?} stack usage for {key}"))?;
            self.out.serial_stack.frame(*id, Some(*bytes));
        }
        Ok(())
    }
}

fn parse(report: &str) -> Result<HashMap<&str, u64>> {
    let mut frames = HashMap::default();
    for line in report.lines() {
        let mut fields = line.rsplitn(3, '\t');
        let kind = fields.next();
        let size = fields.next().and_then(|n| n.parse::<u64>().ok());
        let name = fields
            .next()
            .and_then(|s| s.rsplit_once(':'))
            .map(|(_, n)| n);
        let (Some("static" | "dynamic,bounded"), Some(bytes), Some(name)) = (kind, size, name)
        else {
            return Err(format!("invalid or unbounded stack usage: {line}").into());
        };
        // Clang excludes the return address. Reserve a full SysV alignment
        // unit for the call on both paths, even when GCC already counted it.
        let bytes = bytes.checked_add(16).ok_or("stack usage overflow")?;
        if name.is_empty() || frames.insert(name, bytes).is_some() {
            return Err(format!("ambiguous stack usage: {line}").into());
        }
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_report_formats_include_call_space() {
        let frames = parse("program.ll:__plenty_external_fn_1\t0\tstatic\nprogram.c:3:8:fn2\t144\tdynamic,bounded\n").unwrap();
        assert_eq!(frames["__plenty_external_fn_1"], 16);
        assert_eq!(frames["fn2"], 160);
    }

    #[test]
    fn ambiguous_unbounded_or_overflowing_reports_fail_closed() {
        for report in [
            "f:fn1\t8\tstatic\nf:fn1\t32\tstatic",
            "f:fn1\t8\tdynamic",
            "f:fn1\t18446744073709551615\tstatic",
            "f:fn1\t?\tstatic",
            "f:fn1\t8",
        ] {
            assert!(parse(report).is_err(), "{report}");
        }
    }
}

//! Intrinsic methods for the opaque, affine file owner.
use super::*;
use crate::nominal::Nominal;
use crate::record::ClassType;

// One list of modes serves this check and the runtime's `open`.
#[path = "../../plenty-runtime/src/open_modes.rs"]
mod open_modes;

impl Lower<'_> {
    pub(super) fn filesystem_call(
        &mut self,
        operation: crate::filesystem::FsOp,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if !operation.mutable() {
            return self.system_call(CollectionOp::Filesystem(operation), args, at, ops);
        }
        let [arg] = args else {
            return Err(at.error("directory operation takes one owner"));
        };
        let (_, loan) = self.borrow(arg, true, ops)?;
        let (inputs, output) = operation.signature();
        self.same(self.place_type(arg), Some(inputs[0].clone()), &arg.at)?;
        ops.push(Op::ReadRef(inputs[0].clone()));
        ops.push(Op::Collection(CollectionOp::Filesystem(operation)));
        ops.push(Op::UseLoan(loan));
        Ok(Some(output))
    }

    /// The `Bytes` class of `arg`, a buffer or a reference to one.
    fn buffer_class(&self, arg: &Expr) -> Option<Nominal<ClassType>> {
        let ty = match self.place_type(arg)? {
            Ty::Ref(inner, _) => (*inner).clone(),
            other => other,
        };
        byte_buffers::byte_buffer(&ty)
    }

    /// The storage of a `Bytes` buffer given for a `ByteStorage` operand,
    /// read under a loan of the whole buffer that the caller ends. std code
    /// passes its buffers to native hooks this way instead of reaching into
    /// `Bytes._owner` (issue #633). User code passes read-only bytes as
    /// `&[u8]` views instead (B90).
    pub(super) fn buffer_storage(
        &mut self,
        arg: &Expr,
        expected: &Ty,
        mutable: bool,
        ops: &mut Vec<Op>,
    ) -> Result<Option<usize>> {
        let borrowed = matches!(expected, Ty::Ref(inner, mode) if **inner == Ty::ByteStorage && *mode == mutable);
        if *expected != Ty::ByteStorage && !borrowed {
            return Ok(None);
        }
        let standard = arg
            .at
            .source()
            .as_ref()
            .is_some_and(|file| self.generics.source_facts(file).1);
        if !standard {
            return Ok(None);
        }
        let Some(class) = self.buffer_class(arg) else {
            return Ok(None);
        };
        let loan = self.byte_storage_place(&class, arg, mutable, ops)?;
        if !borrowed {
            ops.push(Op::ReadRef(Ty::ByteStorage));
        }
        Ok(Some(loan))
    }

    /// Observes one native operand. A read-only byte operand is a `&[u8]`
    /// view, which a buffer, a literal or `&b[a:b]` supplies in place.
    fn operand(&mut self, arg: &Expr, expected: Ty, ops: &mut Vec<Op>) -> Result<Vec<usize>> {
        // Keep explicitly borrowed native handles as loans. Reading an owned
        // temporary here would leak its retain if a native traps in an actor.
        if let Ty::Ref(inner, mutable) = &expected {
            let (_, loan) = self.borrow(arg, *mutable, ops)?;
            self.same(self.place_type(arg), Some((**inner).clone()), &arg.at)?;
            self.unbox_reference(expected, ops);
            return Ok(vec![loan]);
        }
        if let Ty::View(element, mutable) = &expected {
            let (ty, loan) = self.view_argument(arg, *mutable, **element == Ty::Text, ops)?;
            self.same(Some(ty), Some(expected.clone()), &arg.at)?;
            return Ok(vec![loan]);
        }
        if let Some(loan) = self.buffer_storage(arg, &expected, false, ops)? {
            return Ok(vec![loan]);
        }
        let (actual, loans) = self.observed_argument(arg, expected.clone(), ops)?;
        self.same(Some(actual), Some(expected), &arg.at)?;
        Ok(loans)
    }

    /// `__text_find_in(text, set, member)`: the text and the set are read
    /// through shared loans, so the narrow helper retains neither
    /// (issue #383).
    pub(super) fn text_find_in(
        &mut self,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        use crate::text::TextOp;
        let [text, set, member] = args else {
            return Err(at.error(format!("expected 3 arguments, got {}", args.len())));
        };
        if self.is_text_view(text) {
            return self.system_call(
                CollectionOp::TextView(crate::text::TextViewOp::FindIn),
                args,
                at,
                ops,
            );
        }
        if self.place_type(text) != Some(Ty::Str) {
            return Err(text.at.error("expected a `str` place"));
        }
        let mut loans = vec![self.borrow(text, false, ops)?.1];
        loans.extend(self.operand(set, crate::bytes::byte_view(), ops)?);
        let (actual, reads) = self.observed_argument(member, Ty::U8, ops)?;
        self.same(Some(actual), Some(Ty::U8), &member.at)?;
        loans.extend(reads);
        ops.push(Op::Collection(CollectionOp::Text(TextOp::FindIn)));
        Self::end_reads(loans, ops);
        Ok(Some(Ty::I64))
    }

    pub(super) fn bytes_call(
        &mut self,
        operation: crate::bytes::BytesOp,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        use crate::bytes::BytesOp;
        // Only fold literal arguments. The source still takes its ordinary
        // view loan and evaluates exactly once. Keep the word-at-a-time
        // member scan for sets of at most four bytes.
        if operation == BytesOp::FindIn
            && let [source, set, mode] = args
            && let Expression::Bytes(bytes) = &ungroup(set).kind
            && let Expression::Number(mode) = &ungroup(mode).kind
            && matches!(mode.as_str(), "0u8" | "1u8")
            && (mode == "0u8" || bytes.len() > 4)
        {
            let member = mode == "1u8";
            let mut table = Box::new([u8::from(!member); 256]);
            for &byte in bytes {
                table[byte as usize] = u8::from(member);
            }
            let reads = self.operand(source, crate::bytes::byte_view(), ops)?;
            ops.push(Op::PushBytes(self.heap.add_bytes(table)));
            ops.push(Op::Collection(CollectionOp::Bytes(BytesOp::FindTable)));
            Self::end_reads(reads, ops);
            return Ok(Some(Ty::I64));
        }
        if !operation.mutable() {
            return self.exclusive_call(CollectionOp::Bytes(operation), &|_| false, args, at, ops);
        }
        let (inputs, output) = operation.signature();
        if args.len() != inputs.len() {
            return Err(at.error(format!(
                "expected {} arguments, got {}",
                inputs.len(),
                args.len()
            )));
        }
        // As in `buffer_storage`: std passes a whole buffer, such as
        // `FixedBytes._bytes`, for a written storage reference.
        if matches!(&inputs[0], Ty::Ref(inner, true) if **inner == Ty::ByteStorage)
            && args[0]
                .at
                .source()
                .as_ref()
                .is_some_and(|file| self.generics.source_facts(file).1)
            && let Some(class) = self.buffer_class(&args[0])
        {
            let loan = self.byte_storage_place(&class, &args[0], true, ops)?;
            let mut reads = Vec::new();
            for (arg, expected) in args.iter().zip(inputs).skip(1) {
                reads.extend(self.operand(arg, expected, ops)?);
            }
            ops.push(Op::Collection(CollectionOp::Bytes(operation)));
            ops.push(Op::UseLoan(loan));
            Self::end_reads(reads, ops);
            return Ok(Some(output));
        }
        let (reference, loan) = self.borrow(&args[0], true, ops)?;
        let storage = match &inputs[0] {
            Ty::Ref(inner, _) => (**inner).clone(),
            other => other.clone(),
        };
        self.same(
            self.place_type(&args[0]),
            Some(storage.clone()),
            &args[0].at,
        )?;
        if matches!(inputs[0], Ty::Ref(..)) {
            self.unbox_reference(reference, ops);
        } else {
            ops.push(Op::ReadRef(storage));
        }
        let mut reads = Vec::new();
        for (arg, expected) in args.iter().zip(inputs).skip(1) {
            reads.extend(self.operand(arg, expected, ops)?);
        }
        ops.push(Op::Collection(CollectionOp::Bytes(operation)));
        ops.push(Op::UseLoan(loan));
        Self::end_reads(reads, ops);
        Ok(Some(output))
    }

    /// A native primitive whose `exclusive` operands are written through and
    /// need exclusive loans; the rest are observed.
    pub(super) fn exclusive_call(
        &mut self,
        operation: CollectionOp,
        exclusive: &dyn Fn(usize) -> bool,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let (inputs, output) = operation.signature();
        if args.len() != inputs.len() {
            return Err(at.error(format!(
                "expected {} arguments, got {}",
                inputs.len(),
                args.len()
            )));
        }
        let (mut loans, mut reads) = (Vec::new(), Vec::new());
        for (index, (arg, expected)) in args.iter().zip(inputs).enumerate() {
            if exclusive(index) {
                if let Some(loan) = self.buffer_storage(arg, &expected, true, ops)? {
                    loans.push(loan);
                    continue;
                }
                let (reference, loan) = self.borrow(arg, true, ops)?;
                if let Ty::Ref(inner, true) = expected {
                    self.same(self.place_type(arg), Some((*inner).clone()), &arg.at)?;
                    self.unbox_reference(reference, ops);
                } else {
                    self.same(self.place_type(arg), Some(expected.clone()), &arg.at)?;
                    ops.push(Op::ReadRef(expected));
                }
                loans.push(loan);
            } else {
                reads.extend(self.operand(arg, expected, ops)?);
            }
        }
        #[cfg(feature = "scoped-alloc-spike")]
        let operation = self.scoped_operation(operation, &output, at, ops)?;
        Self::push_query(operation, ops);
        for loan in loans.into_iter().rev() {
            ops.push(Op::UseLoan(loan));
        }
        Self::end_reads(reads, ops);
        Ok(Some(output))
    }

    /// Builtin `open` and std parameters marked `__open_mode` reject the same
    /// literal and module-constant modes; others fail at run time.
    pub(super) fn check_open_mode(&self, mode: &Expr) -> Result<()> {
        let Some(text) = consts::known_text(mode, &self.generics.constants, self.aliases) else {
            return Ok(());
        };
        if open_modes::OpenMode::parse(&text).is_some() {
            return Ok(());
        }
        // Python's `b` and `t` letters select binary or text access, in any
        // position (`rb`, `br`, `rt`). Plenty selects access by type instead.
        let python = text.replace(['b', 't'], "");
        let hint = if python != text && open_modes::OpenMode::parse(&python).is_some() {
            "; modes take no `b` or `t` letter: `File` reads text and `std.io` file streams read bytes"
        } else {
            ""
        };
        Err(mode.at.error(format!(
            "unknown open mode `{text}`; use one of {}{hint}",
            open_modes::NAMES
        )))
    }

    pub(super) fn open_file(
        &mut self,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if !(1..=2).contains(&args.len()) {
            return Err(at.error("open takes a path and optional mode string"));
        }
        if let Some(mode) = args.get(1) {
            self.check_open_mode(mode)?;
        }
        let mut arguments = args.to_vec();
        if arguments.len() == 1 {
            arguments.push(Expr {
                at: at.clone(),
                kind: Expression::Text("r".into()),
            });
        }
        let mut loans = Vec::new();
        for argument in &arguments {
            loans.extend(self.operand(argument, text_view(), ops)?);
        }
        ops.push(Op::Collection(CollectionOp::OpenFile));
        Self::end_reads(loans, ops);
        Ok(Some(CollectionOp::OpenFile.signature().1))
    }

    pub(super) fn file_method(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let operation = match name {
            "close" => CollectionOp::FileClose,
            "read" if !args.is_empty() => CollectionOp::FileReadSized,
            "read" => CollectionOp::FileRead,
            "readline" if !args.is_empty() => CollectionOp::FileReadLineSized,
            "readline" => CollectionOp::FileReadLine,
            "write" => CollectionOp::FileWrite,
            "flush" => CollectionOp::FileFlush,
            "sync" => CollectionOp::FileSync,
            "readable" => CollectionOp::FileReadable,
            "writable" => CollectionOp::FileWritable,
            "tell" => CollectionOp::FileTell,
            "readlines" => CollectionOp::FileReadLines,
            "writelines" => CollectionOp::FileWriteLines,
            "seek" => CollectionOp::FileSeek,
            "truncate" if args.is_empty() => CollectionOp::FileTruncate,
            "truncate" => CollectionOp::FileTruncateSized,
            _ => return Err(base.at.error(format!("unknown File method `{name}`"))),
        };
        let (inputs, output) = operation.signature();
        let count = inputs.len() - 1;
        if args.len() != count {
            return Err(base.at.error(if count == 0 {
                format!("{name} takes no arguments")
            } else {
                format!("{name} takes one argument")
            }));
        }
        let mut reads = Vec::new();
        if let Some(arg) = args.first() {
            let expected = inputs[1].clone();
            let (ty, loans) = self.observed_argument(arg, expected.clone(), ops)?;
            self.same(Some(ty), Some(expected), &arg.at)?;
            reads = loans;
        }
        let (_, loan) = self.borrow(base, !matches!(name, "readable" | "writable"), ops)?;
        ops.push(Op::ReadRef(Ty::File));
        if count == 1 {
            ops.push(Op::Swap);
        }
        ops.push(Op::Collection(operation));
        ops.push(Op::UseLoan(loan));
        Self::end_reads(reads, ops);
        Ok(Some(output))
    }
}

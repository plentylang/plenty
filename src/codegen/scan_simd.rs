//! Bounded SIMD for loops that scan a packed integer source: filter/count over
//! a clist column, list or view, and wrapping folds over a list or view.
//!
//! Each match lowers a vector loop in front of the original loop, which stays
//! as the tail and as the fallback for every other shape. The vector loop
//! always leaves the last element to the scalar one, so every local the body
//! writes ends with its scalar value.
use super::*;
use crate::clist::ClistOp;
use crate::collection::CollectionOp;
use crate::op::{IntegerOp, Pattern};
use crate::value::Value as Literal;
use cranelift_codegen::ir::MemFlagsData;
use cranelift_codegen::ir::condcodes::CondCode;

fn operations(ops: &[Op]) -> Vec<&Op> {
    ops.iter()
        .filter(|op| {
            !matches!(
                op,
                Op::Site(_)
                    | Op::CallerSite(_)
                    | Op::Access(..)
                    | Op::Loan(_)
                    | Op::UseLoan(_)
                    | Op::EndLoan(_)
                    // A lowering no-op: it only licenses tail calls.
                    | Op::ForwardsReferences
            )
        })
        .collect()
}

/// The vector shape of a column type: its lane type, lane count, and how many
/// iterations a lane counter of that width can count before it must be
/// widened into the 64-bit total.
struct Shape {
    vector: cranelift_codegen::ir::Type,
    lanes: i64,
    iterations: i64,
    signed: bool,
}

fn shape(ty: &Ty) -> Option<Shape> {
    let (vector, lanes, iterations) = match ty {
        Ty::I8 | Ty::U8 => (types::I8X16, 16, i64::from(u8::MAX)),
        Ty::I16 | Ty::U16 => (types::I16X8, 8, i64::from(u16::MAX)),
        Ty::I32 | Ty::U32 => (types::I32X4, 4, i64::from(u32::MAX)),
        _ => return None,
    };
    Some(Shape {
        vector,
        lanes,
        iterations,
        signed: matches!(ty, Ty::I8 | Ty::I16 | Ty::I32),
    })
}

/// A literal of the column type, as its value.
fn literal(value: &Literal, ty: &Ty) -> Option<i64> {
    Some(match (value, ty) {
        (Literal::I8(n), Ty::I8) => i64::from(*n),
        (Literal::U8(n), Ty::U8) => i64::from(*n),
        (Literal::I16(n), Ty::I16) => i64::from(*n),
        (Literal::U16(n), Ty::U16) => i64::from(*n),
        (Literal::I32(n), Ty::I32) => i64::from(*n),
        (Literal::U32(n), Ty::U32) => i64::from(*n),
        (Literal::I64(n), Ty::I64) => *n,
        (Literal::U64(n), Ty::U64) => *n as i64,
        _ => return None,
    })
}

/// The signed condition that gives `condition`'s result on operands whose
/// sign bits are flipped. SSE2 compares lanes only as signed integers.
fn biased(condition: IntCC) -> IntCC {
    match condition {
        IntCC::UnsignedLessThan => IntCC::SignedLessThan,
        IntCC::UnsignedLessThanOrEqual => IntCC::SignedLessThanOrEqual,
        IntCC::UnsignedGreaterThan => IntCC::SignedGreaterThan,
        IntCC::UnsignedGreaterThanOrEqual => IntCC::SignedGreaterThanOrEqual,
        other => other,
    }
}

fn distinct(slots: &[u8]) -> bool {
    slots
        .iter()
        .enumerate()
        .all(|(i, slot)| !slots[..i].contains(slot))
}

fn step(ops: &[&Op], index: u8) -> bool {
    matches!(ops, [Op::LoadLocal(a), Op::PushInt(Literal::I64(1)),
        Op::Integer(IntegerOp::WrappingAdd), Op::StoreLocal(b)] if *a == index && *b == index)
}

#[derive(Clone)]
enum Threshold {
    Constant(i64),
    /// A hidden-function parameter: `&T` pointing into the closure environment.
    Capture(u8),
    /// An immutable scalar local of a predicate spliced into the loop.
    Local(u8),
}

#[derive(Clone)]
struct Comparison {
    condition: IntCC,
    threshold: Threshold,
}

#[derive(Clone)]
pub(super) struct Predicate {
    ty: Ty,
    captures: usize,
    comparisons: Vec<Comparison>,
}

type Operand<'a> = &'a dyn Fn(&[&Op]) -> Option<Threshold>;

fn comparison(ops: &[&Op], ty: &Ty, item: u8, operand: Operand) -> Option<Comparison> {
    let (compare, operands) = ops.split_last()?;
    let signed = shape(ty)?.signed;
    let condition = match compare {
        Op::Eq => IntCC::Equal,
        Op::Ne => IntCC::NotEqual,
        Op::Lt if signed => IntCC::SignedLessThan,
        Op::Le if signed => IntCC::SignedLessThanOrEqual,
        Op::Gt if signed => IntCC::SignedGreaterThan,
        Op::Ge if signed => IntCC::SignedGreaterThanOrEqual,
        Op::Lt => IntCC::UnsignedLessThan,
        Op::Le => IntCC::UnsignedLessThanOrEqual,
        Op::Gt => IntCC::UnsignedGreaterThan,
        Op::Ge => IntCC::UnsignedGreaterThanOrEqual,
        _ => return None,
    };
    let reads_item = |ops: &[&Op]| matches!(ops, [Op::LoadLocal(slot), Op::ReadRef(t)] if *slot == item && t == ty);
    let threshold = |ops: &[&Op]| match ops {
        [Op::PushInt(value)] => literal(value, ty).map(Threshold::Constant),
        _ => operand(ops),
    };
    if operands.len() >= 2 && reads_item(&operands[..2]) {
        Some(Comparison {
            condition,
            threshold: threshold(&operands[2..])?,
        })
    } else if operands.len() >= 2 && reads_item(&operands[operands.len() - 2..]) {
        Some(Comparison {
            condition: condition.swap_args(),
            threshold: threshold(&operands[..operands.len() - 2])?,
        })
    } else {
        None
    }
}

/// The comparisons of a predicate body that reads its item through `item`.
fn comparisons(ops: &[&Op], ty: &Ty, item: u8, operand: Operand) -> Option<Vec<Comparison>> {
    if let Some(Op::Match(arms)) = ops.last().copied() {
        // Source `and` short-circuits through this exact branch. Both accepted
        // comparisons only read immutable scalar values, so evaluating their
        // masks eagerly cannot add calls, traps, effects or observable reads.
        let [yes, no] = arms.as_ref() else {
            return None;
        };
        if yes.body.len() > 24
            || no.body.len() > 8
            || yes.pattern != Pattern::Bool(true)
            || no.pattern != Pattern::Bool(false)
            || !matches!(operations(&no.body).as_slice(), [Op::PushBool(false)])
        {
            return None;
        }
        Some(vec![
            comparison(&ops[..ops.len() - 1], ty, item, operand)?,
            comparison(&operations(&yes.body), ty, item, operand)?,
        ])
    } else {
        Some(vec![comparison(ops, ty, item, operand)?])
    }
}

fn predicate(body: &[Op], function: &UserFn) -> Option<Predicate> {
    if body.len() > 48 || function.generator.is_some() || !function.locals.is_empty() {
        return None;
    }
    let inputs = &function.sig.inputs;
    let captures = inputs.len().checked_sub(1)?;
    let Ty::Ref(ty, false) = &inputs.last()?.1 else {
        return None;
    };
    if captures > 2
        || shape(ty).is_none()
        || inputs
            .iter()
            .any(|(_, input)| input != &inputs.last().unwrap().1)
        || function.sig.outputs.as_slice() != [Ty::Bool]
    {
        return None;
    }
    let item = captures as u8;
    let capture = |ops: &[&Op]| match ops {
        [Op::LoadLocal(slot), Op::ReadRef(t)] if *slot < item && t == ty.as_ref() => {
            Some(Threshold::Capture(*slot))
        }
        _ => None,
    };
    let comparisons = comparisons(&operations(body), ty, item, &capture)?;
    Some(Predicate {
        ty: ty.as_ref().clone(),
        captures,
        comparisons,
    })
}

pub(super) fn prepare(bodies: &[(String, Arc<[Op]>)], functions: &mut HashMap<String, UserFn>) {
    for (name, body) in bodies {
        let function = functions.get_mut(name).unwrap();
        function.column_predicate = predicate(body, function).map(Arc::new);
    }
}

/// Where a loop reads packed elements from.
#[derive(Clone, Copy)]
enum Source {
    /// The local holding a column's address.
    Column(u8),
    /// A slice view local.
    View(u8),
    /// The locals holding a list's first row address and its row size.
    Rows(u8, u8),
}

/// The counted loop shared by every source: `while index < length`, reading
/// one element into `item` first.
struct Header<'a> {
    source: Source,
    index: u8,
    length: u8,
    item: u8,
    /// `item` holds the element itself, as in a consumed list, not a
    /// reference to its row.
    loaded: bool,
    ty: Ty,
    /// The body after the element read.
    rest: Vec<&'a Op>,
}

impl Header<'_> {
    fn slots(&self) -> Vec<u8> {
        let mut slots = vec![self.index, self.length, self.item];
        match self.source {
            Source::Column(slot) | Source::View(slot) => slots.push(slot),
            Source::Rows(rows, bytes) => slots.extend([rows, bytes]),
        }
        slots
    }
}

struct Scan {
    source: Source,
    index: u8,
    length: u8,
    count: u8,
    environment: Option<(u8, Arc<crate::closure::ClosureType>)>,
    predicate: Arc<Predicate>,
}

impl Lowerer<'_, '_> {
    fn scan_header<'a>(&self, condition: &[Op], body: &'a [Op]) -> Option<Header<'a>> {
        // Keep work bounded even for large user-written loop bodies. These
        // limits include the source-position and ownership markers we ignore.
        if condition.len() > 16 || body.len() > 96 {
            return None;
        }
        let condition = operations(condition);
        let [Op::LoadLocal(index), Op::LoadLocal(length), Op::Lt] = condition.as_slice() else {
            return None;
        };
        let body = operations(body);
        let (source, position, ty, rest) = match body.as_slice() {
            [
                Op::LoadLocal(address),
                Op::LoadLocal(position),
                Op::Collection(CollectionOp::Clist(ClistOp::Load(ty))),
                rest @ ..,
            ] => (Source::Column(*address), position, ty.clone(), rest),
            [
                Op::LoadLocal(view),
                Op::LoadLocal(position),
                Op::Collection(CollectionOp::ViewItem(ty @ Ty::View(element, _), false)),
                rest @ ..,
            ] if self.locals[*view as usize].1 == *ty => (
                Source::View(*view),
                position,
                (**element).clone(),
                rest,
            ),
            [
                Op::LoadLocal(rows),
                Op::LoadLocal(bytes),
                Op::LoadLocal(position),
                Op::Collection(CollectionOp::ListRowRef(Ty::List(element), false)),
                rest @ ..,
            ]// Lanes need elements packed to the scalar's own size.
                if metadata::list_row_bytes(element)
                    == clif_type((**element).clone()).bytes() as usize => (
                Source::Rows(*rows, *bytes),
                position,
                (**element).clone(),
                rest,
            ),
            _ => return None,
        };
        // A consumed list copies each scalar out of its row.
        let (loaded, item, rest) = match (source, rest) {
            (Source::Column(_), [Op::StoreLocal(item), rest @ ..]) => (true, item, rest),
            (Source::Rows(..), [Op::ReadRef(read), Op::StoreLocal(item), rest @ ..])
                if *read == ty =>
            {
                (true, item, rest)
            }
            (_, [Op::StoreLocal(item), rest @ ..]) => (false, item, rest),
            _ => return None,
        };
        let header = Header {
            source,
            index: *index,
            length: *length,
            item: *item,
            loaded,
            ty,
            rest: rest.to_vec(),
        };
        if position != index || fold_vector(&header.ty).is_none() {
            return None;
        }
        let slots = header.slots();
        if !distinct(&slots) {
            return None;
        }
        // No alias may change the source, bounds or index behind our back.
        let counters = match source {
            Source::Column(address) => vec![*index, *length, address],
            Source::View(_) => vec![*index, *length],
            Source::Rows(rows, bytes) => vec![*index, *length, rows, bytes],
        };
        if counters
            .iter()
            .any(|&slot| self.locals[slot as usize].1 != Ty::I64)
            || slots.iter().any(|&slot| {
                // The predicate takes a loaded item's address.
                !(slot == *item && loaded) && self.local_address(slot).is_some()
            })
        {
            return None;
        }
        Some(header)
    }

    fn count_scan(&self, condition: &[Op], body: &[Op]) -> Option<Scan> {
        let header = self.scan_header(condition, body)?;
        let ty = &header.ty;
        shape(ty)?;
        let tail = header.rest.as_slice();
        let (call, tail) = tail.split_at_checked(tail.len().checked_sub(9)?)?;
        let count = self.count_tail(header.index, tail)?;
        let mut slots = header.slots();
        slots.push(count);
        if !distinct(&slots)
            || self.locals[count as usize].1 != Ty::I64
            || self.local_address(count).is_some()
        {
            return None;
        }
        let scan = |environment, predicate| Scan {
            source: header.source,
            index: header.index,
            length: header.length,
            count,
            environment,
            predicate,
        };
        // A loaded item is lent to the predicate; otherwise the predicate gets
        // the reference the loop iterates with.
        let reference = Ty::Ref(Ty::arc(ty.clone()), false);
        let argument = |ops: &[&Op]| match (header.loaded, ops) {
            (true, [Op::BorrowLocal(slot, false)]) => *slot == header.item,
            (false, [Op::LoadLocal(slot), Op::Reborrow(to)]) => {
                *slot == header.item && *to == reference
            }
            _ => false,
        };
        let width = if header.loaded { 1 } else { 2 };
        // A closure literal spliced into the pipeline binds its `&T` parameter
        // to the item and reads immutable scalar captures as plain locals.
        let (passed, applied) = call.split_at_checked(width)?;
        if let [Op::StoreLocal(parameter), body @ ..] = applied
            && argument(passed)
        {
            if body.len() > 48
                || slots.contains(parameter)
                || self.locals[*parameter as usize].1 != reference
            {
                return None;
            }
            let local = |ops: &[&Op]| match ops {
                [Op::LoadLocal(slot)]
                    if !slots.contains(slot)
                        && slot != parameter
                        && self.locals[*slot as usize].1 == *ty =>
                {
                    Some(Threshold::Local(*slot))
                }
                _ => None,
            };
            let comparisons = comparisons(body, ty, *parameter, &local)?;
            let predicate = Predicate {
                ty: ty.clone(),
                captures: 0,
                comparisons,
            };
            return Some(scan(None, Arc::new(predicate)));
        }
        let (callee, environment, passed) = match call {
            [
                Op::BorrowLocal(env, false),
                passed @ ..,
                Op::ClosureCall(closure),
            ] if !closure.mutable
                && !closure.once
                && closure.captures.len() <= 2
                && closure.captures.iter().all(|(_, t)| t == ty)
                && self.locals[*env as usize].1 == Ty::Closure(closure.clone()) =>
            {
                (closure.name.as_str(), Some((*env, closure.clone())), passed)
            }
            [passed @ .., Op::Call(name)] => (name.as_str(), None, passed),
            _ => return None,
        };
        if !argument(passed)
            || environment
                .as_ref()
                .is_some_and(|(env, _)| slots.contains(env))
        {
            return None;
        }
        let predicate = self.user_fns.get(callee)?.column_predicate.as_ref()?;
        if predicate.ty != *ty
            || predicate.captures != environment.as_ref().map_or(0, |(_, t)| t.captures.len())
        {
            return None;
        }
        Some(scan(environment, predicate.clone()))
    }

    /// The count of a filter/count loop tail: the filter branch, the count
    /// increment and the index step. Returns the count local.
    fn count_tail(&self, index: u8, tail: &[&Op]) -> Option<u8> {
        let [
            Op::Match(arms),
            Op::LoadLocal(count),
            Op::PushInt(Literal::I64(1)),
            Op::Add,
            Op::StoreLocal(result),
            rest @ ..,
        ] = tail
        else {
            return None;
        };
        if result != count || !step(rest, index) {
            return None;
        }
        let [accepted, rejected] = arms.as_ref() else {
            return None;
        };
        let rejected_body = operations(&rejected.body);
        if accepted.pattern != Pattern::Bool(true)
            || !operations(&accepted.body).is_empty()
            || rejected.pattern != Pattern::Bool(false)
            || rejected_body.len() != 5
            || !matches!(rejected_body[4], Op::Continue)
            || !step(&rejected_body[..4], index)
        {
            return None;
        }
        Some(*count)
    }

    /// The address of a source's first element.
    fn source_rows(&mut self, source: Source) -> cranelift_codegen::ir::Value {
        match source {
            Source::Column(slot) | Source::Rows(slot, _) => self.read_local(slot),
            Source::View(slot) => {
                let view = self.read_local(slot);
                self.split_view(view).0
            }
        }
    }

    /// The end of the vector loop: a multiple of `lanes` that leaves at least
    /// one element, and fewer than `lanes + 1`, to the scalar loop.
    fn vector_end(&mut self, length: u8, lanes: i64) -> cranelift_codegen::ir::Value {
        let length = self.read_local(length);
        let last = self.bcx.ins().iadd_imm_s(length, -1);
        self.bcx.ins().band_imm_s(last, -lanes)
    }

    pub(super) fn lower_simd_prefix(&mut self, condition: &[Op], body: &[Op]) {
        if self.gathering() || !self.module.optimizes() {
            return;
        }
        if let Some(scan) = self.count_scan(condition, body) {
            self.lower_count_prefix(scan);
        } else if let Some(fold) = self.fold_scan(condition, body) {
            self.lower_fold_prefix(&fold);
        }
    }

    fn lower_count_prefix(&mut self, scan: Scan) {
        let index = self.read_local(scan.index);
        let count = self.read_local(scan.count);
        // These are the generated pipeline's fresh counters. Starting at zero
        // proves the total count fits i64, including each vector accumulator.
        if known::known_int(&self.bcx.func.dfg, index) != Some(0)
            || known::known_int(&self.bcx.func.dfg, count) != Some(0)
        {
            return;
        }
        let ty = &scan.predicate.ty;
        let shape = shape(ty).expect("validated column type");
        let scalar = clif_type(ty.clone());
        let bits = scalar.bits();
        // Unsigned lanes compare as signed ones once each sign bit is flipped.
        let bias = (!shape.signed).then(|| {
            let bit = self.bcx.ins().iconst(scalar, 1i64 << (bits - 1));
            (bit, self.bcx.ins().splat(shape.vector, bit))
        });
        let address = self.source_rows(scan.source);
        let end = self.vector_end(scan.length, shape.lanes);
        let environment = scan
            .environment
            .as_ref()
            .map(|(slot, ty)| (self.read_local(*slot), ty));
        let comparisons: Vec<_> = scan
            .predicate
            .comparisons
            .iter()
            .map(|comparison| {
                let mut threshold = match comparison.threshold {
                    Threshold::Constant(value) => {
                        let mask = (1i128 << bits) - 1;
                        self.bcx
                            .ins()
                            .iconst(scalar, (i128::from(value) & mask) as i64)
                    }
                    Threshold::Local(slot) => self.read_local(slot),
                    Threshold::Capture(slot) => {
                        let (storage, closure) =
                            environment.as_ref().expect("validated capture environment");
                        // Read the closure's own snapshot, not the source binding.
                        // Only immutable by-value scalar captures reach this path.
                        let packed = self.bcx.ins().load(
                            types::I128,
                            MemFlagsData::trusted(),
                            *storage,
                            closure.offset(slot as usize) as i32,
                        );
                        self.unpack(packed, ty)
                    }
                };
                let mut condition = comparison.condition;
                if let Some((bit, _)) = bias {
                    threshold = self.bcx.ins().bxor(threshold, bit);
                    condition = biased(condition);
                }
                (condition, self.bcx.ins().splat(shape.vector, threshold))
            })
            .collect();
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let sum = self.bcx.ins().splat(types::I64X2, zero);
        let scalar_zero = self.bcx.ins().iconst(scalar, 0);
        let empty = self.bcx.ins().splat(shape.vector, scalar_zero);
        // Each lane counts its matches in a counter of the column's width.
        // A chunk stops before that counter can wrap; its counts are then
        // widened and added to two 64-bit lanes.
        let outer = self.bcx.create_block();
        let chunk = self.bcx.create_block();
        let inner = self.bcx.create_block();
        let iteration = self.bcx.create_block();
        let flush = self.bcx.create_block();
        let exit = self.bcx.create_block();
        self.bcx.append_block_param(outer, types::I64);
        self.bcx.append_block_param(outer, types::I64X2);
        self.bcx.append_block_param(inner, types::I64);
        self.bcx.append_block_param(inner, shape.vector);
        self.bcx.ins().jump(outer, &[index.into(), sum.into()]);
        self.bcx.switch_to_block(outer);
        let start = self.bcx.block_params(outer)[0];
        let total = self.bcx.block_params(outer)[1];
        let more = self.bcx.ins().icmp(IntCC::SignedLessThan, start, end);
        self.bcx.ins().brif(more, chunk, &[], exit, &[]);
        self.bcx.switch_to_block(chunk);
        self.bcx.seal_block(chunk);
        let most = self
            .bcx
            .ins()
            .iadd_imm_s(start, shape.iterations * shape.lanes);
        let stop = self.bcx.ins().smin(most, end);
        self.bcx.ins().jump(inner, &[start.into(), empty.into()]);
        self.bcx.switch_to_block(inner);
        let position = self.bcx.block_params(inner)[0];
        let counts = self.bcx.block_params(inner)[1];
        let go = self.bcx.ins().icmp(IntCC::SignedLessThan, position, stop);
        self.bcx.ins().brif(go, iteration, &[], flush, &[]);
        self.bcx.switch_to_block(iteration);
        self.bcx.seal_block(iteration);
        let width = i64::from(bits / 8);
        let offset = self.bcx.ins().imul_imm_s(position, width);
        let pointer = self.bcx.ins().iadd(address, offset);
        // A source need not be 16-byte aligned. The guard admits only full
        // vectors of live rows, so this never reads padding, another column
        // or a tail.
        let mut values =
            self.bcx
                .ins()
                .load(shape.vector, MemFlagsData::new().with_notrap(), pointer, 0);
        if let Some((_, lanes)) = bias {
            values = self.bcx.ins().bxor(values, lanes);
        }
        let (condition, threshold) = comparisons[0];
        let mut mask = self.bcx.ins().icmp(condition, values, threshold);
        if let Some(&(condition, threshold)) = comparisons.get(1) {
            let other = self.bcx.ins().icmp(condition, values, threshold);
            mask = self.bcx.ins().band(mask, other);
        }
        // A matching lane is all one bits, -1, so subtracting it counts one.
        let counts_next = self.bcx.ins().isub(counts, mask);
        let next = self.bcx.ins().iadd_imm_s(position, shape.lanes);
        self.bcx
            .ins()
            .jump(inner, &[next.into(), counts_next.into()]);
        self.bcx.seal_block(inner);
        self.bcx.switch_to_block(flush);
        self.bcx.seal_block(flush);
        // Counts are unsigned and at most `iterations`, so adding adjacent
        // widened halves cannot overflow the wider lanes.
        let mut wide = counts;
        while self.bcx.func.dfg.value_type(wide) != types::I64X2 {
            let low = self.bcx.ins().uwiden_low(wide);
            let high = self.bcx.ins().uwiden_high(wide);
            wide = self.bcx.ins().iadd(low, high);
        }
        let total_next = self.bcx.ins().iadd(total, wide);
        self.bcx
            .ins()
            .jump(outer, &[position.into(), total_next.into()]);
        self.bcx.seal_block(outer);
        self.bcx.switch_to_block(exit);
        self.bcx.seal_block(exit);
        let a = self.bcx.ins().extractlane(total, 0);
        let b = self.bcx.ins().extractlane(total, 1);
        let count = self.bcx.ins().iadd(a, b);
        self.write_local(scan.count, count);
        self.write_local(scan.index, start);
    }
}

/// An integer expression over one element and values the loop never changes.
#[derive(Clone)]
enum Term {
    Item,
    Constant(i64),
    /// A local read before the body writes it.
    Local(u8),
    Binary(IntegerOp, Arc<Term>, Arc<Term>),
}

impl Term {
    fn reads(&self, slot: u8) -> bool {
        match self {
            Self::Item | Self::Constant(_) => false,
            Self::Local(local) => *local == slot,
            Self::Binary(_, a, b) => a.reads(slot) || b.reads(slot),
        }
    }

    /// Every local read, in order of appearance.
    fn locals(&self, found: &mut Vec<u8>) {
        match self {
            Self::Local(slot) if !found.contains(slot) => found.push(*slot),
            Self::Binary(_, a, b) => {
                a.locals(found);
                b.locals(found);
            }
            _ => {}
        }
    }
}

/// A value on the stack or in a local while the body is evaluated.
#[derive(Clone)]
enum Known {
    /// The reference to the current element.
    Element,
    Number(Arc<Term>),
}

/// The vector type of a fold's lanes, for every integer width.
fn fold_vector(ty: &Ty) -> Option<cranelift_codegen::ir::Type> {
    Some(match ty {
        Ty::I64 | Ty::U64 => types::I64X2,
        _ => shape(ty)?.vector,
    })
}

/// Baseline targets multiply 16- and 32-bit lanes without expanding to
/// scalar work.
fn lane_operation(op: IntegerOp, ty: &Ty) -> bool {
    match op {
        IntegerOp::And
        | IntegerOp::Or
        | IntegerOp::Xor
        | IntegerOp::WrappingAdd
        | IntegerOp::WrappingSub => true,
        IntegerOp::WrappingMul => matches!(ty, Ty::I16 | Ty::U16 | Ty::I32 | Ty::U32),
        _ => false,
    }
}

/// `total = total op term op ...`, where `op` is associative and commutative
/// on every bit pattern, so lanes may accumulate separately.
struct Fold {
    source: Source,
    index: u8,
    length: u8,
    ty: Ty,
    total: u8,
    op: IntegerOp,
    terms: Vec<Arc<Term>>,
}

/// Split `total op a op b` into its operation and the terms beside `total`.
fn reduction(value: &Arc<Term>, total: u8) -> Option<(IntegerOp, Vec<Arc<Term>>)> {
    let Term::Binary(op, ..) = **value else {
        return None;
    };
    if !matches!(
        op,
        IntegerOp::WrappingAdd | IntegerOp::Xor | IntegerOp::And | IntegerOp::Or
    ) {
        return None;
    }
    let mut terms = Vec::new();
    let mut spine = value;
    loop {
        match &**spine {
            Term::Local(slot) if *slot == total => return Some((op, terms)),
            Term::Binary(next, a, b) if *next == op => {
                let (rest, term) = match (a.reads(total), b.reads(total)) {
                    (true, false) => (a, b),
                    (false, true) => (b, a),
                    _ => return None,
                };
                terms.push(Arc::clone(term));
                spine = rest;
            }
            _ => return None,
        }
    }
}

impl Lowerer<'_, '_> {
    /// Match a loop whose body only computes total integer operations and
    /// carries one reduction from pass to pass. Evaluating the straight-line
    /// body symbolically accepts any spelling of the same computation.
    fn fold_scan(&self, condition: &[Op], body: &[Op]) -> Option<Fold> {
        let header = self.scan_header(condition, body)?;
        if matches!(header.source, Source::Column(_)) {
            return None;
        }
        let ty = &header.ty;
        fold_vector(ty)?;
        let control = header.slots();
        let ops = header.rest.as_slice();
        let (ops, advance) = ops.split_at_checked(ops.len().checked_sub(4)?)?;
        if !step(advance, header.index) {
            return None;
        }
        let item = if header.loaded {
            Known::Number(Arc::new(Term::Item))
        } else {
            Known::Element
        };
        let mut stack: Vec<Known> = Vec::new();
        let mut written: Vec<(u8, Known)> = vec![(header.item, item)];
        let mut carried: Vec<u8> = Vec::new();
        for op in ops {
            match op {
                Op::LoadLocal(slot) => {
                    if let Some((_, known)) = written.iter().rev().find(|(s, _)| s == slot) {
                        stack.push(known.clone());
                        continue;
                    }
                    if control.contains(slot)
                        || self.locals[*slot as usize].1 != *ty
                        || self.local_address(*slot).is_some()
                    {
                        return None;
                    }
                    carried.push(*slot);
                    stack.push(Known::Number(Arc::new(Term::Local(*slot))));
                }
                Op::StoreLocal(slot) => {
                    if control.contains(slot) || self.local_address(*slot).is_some() {
                        return None;
                    }
                    written.push((*slot, stack.pop()?));
                }
                Op::PushInt(value) => {
                    stack.push(Known::Number(Arc::new(Term::Constant(literal(value, ty)?))));
                }
                Op::Reborrow(Ty::Ref(to, false)) if **to == *ty => {
                    if !matches!(stack.last()?, Known::Element) {
                        return None;
                    }
                }
                Op::ReadRef(read) if read == ty => {
                    let Known::Element = stack.pop()? else {
                        return None;
                    };
                    stack.push(Known::Number(Arc::new(Term::Item)));
                }
                Op::Integer(op) if lane_operation(*op, ty) => {
                    let (Known::Number(b), Known::Number(a)) = (stack.pop()?, stack.pop()?) else {
                        return None;
                    };
                    stack.push(Known::Number(Arc::new(Term::Binary(*op, a, b))));
                }
                _ => return None,
            }
        }
        if !stack.is_empty() {
            return None;
        }
        // A local read before it is written and written afterwards carries a
        // value between passes. Exactly one may, and it must be a reduction.
        carried.retain(|slot| written.iter().any(|(s, _)| s == slot));
        carried.dedup();
        let [total] = carried.as_slice() else {
            return None;
        };
        let (_, Known::Number(value)) = written.iter().rev().find(|(s, _)| s == total)? else {
            return None;
        };
        let (op, terms) = reduction(value, *total)?;
        Some(Fold {
            source: header.source,
            index: header.index,
            length: header.length,
            ty: ty.clone(),
            total: *total,
            op,
            terms,
        })
    }

    fn lower_fold_prefix(&mut self, fold: &Fold) {
        let index = self.read_local(fold.index);
        // The generated cursor starts at zero, so every full vector below the
        // end lies inside the source.
        if known::known_int(&self.bcx.func.dfg, index) != Some(0) {
            return;
        }
        let vector = fold_vector(&fold.ty).expect("validated element type");
        let scalar = clif_type(fold.ty.clone());
        let lanes = i64::from(vector.lane_count());
        let rows = self.source_rows(fold.source);
        let end = self.vector_end(fold.length, lanes);
        let mut slots = Vec::new();
        for term in &fold.terms {
            term.locals(&mut slots);
        }
        let locals: Vec<_> = slots
            .into_iter()
            .map(|slot| {
                let value = self.read_local(slot);
                (slot, self.bcx.ins().splat(vector, value))
            })
            .collect();
        let identity = self
            .bcx
            .ins()
            .iconst(scalar, lane_bits(identity(fold.op), scalar));
        let identity = self.bcx.ins().splat(vector, identity);
        let header = self.bcx.create_block();
        let pass = self.bcx.create_block();
        let exit = self.bcx.create_block();
        self.bcx.append_block_param(header, types::I64);
        self.bcx.append_block_param(header, vector);
        self.bcx
            .ins()
            .jump(header, &[index.into(), identity.into()]);
        self.bcx.switch_to_block(header);
        let position = self.bcx.block_params(header)[0];
        let mut total = self.bcx.block_params(header)[1];
        let result = total;
        let more = self.bcx.ins().icmp(IntCC::SignedLessThan, position, end);
        self.bcx.ins().brif(more, pass, &[], exit, &[]);
        self.bcx.switch_to_block(pass);
        self.bcx.seal_block(pass);
        let offset = self
            .bcx
            .ins()
            .imul_imm_s(position, i64::from(scalar.bytes()));
        let pointer = self.bcx.ins().iadd(rows, offset);
        // A source need not be 16-byte aligned.
        let item = self
            .bcx
            .ins()
            .load(vector, MemFlagsData::new().with_notrap(), pointer, 0);
        for term in &fold.terms {
            let term = self.lower_term(term, item, &locals, vector);
            total = self.lane_binary(fold.op, total, term);
        }
        let next = self.bcx.ins().iadd_imm_s(position, lanes);
        self.bcx.ins().jump(header, &[next.into(), total.into()]);
        self.bcx.seal_block(header);
        self.bcx.switch_to_block(exit);
        self.bcx.seal_block(exit);
        let reduced = self.reduce_lanes(fold.op, result, scalar);
        let start = self.read_local(fold.total);
        let total = self.lane_binary(fold.op, start, reduced);
        self.write_local(fold.total, total);
        self.write_local(fold.index, position);
    }

    fn lower_term(
        &mut self,
        term: &Term,
        item: cranelift_codegen::ir::Value,
        locals: &[(u8, cranelift_codegen::ir::Value)],
        vector: cranelift_codegen::ir::Type,
    ) -> cranelift_codegen::ir::Value {
        match term {
            Term::Item => item,
            Term::Local(slot) => locals.iter().find(|(s, _)| s == slot).unwrap().1,
            Term::Constant(value) => {
                let lane = vector.lane_type();
                let value = self.bcx.ins().iconst(lane, lane_bits(*value, lane));
                self.bcx.ins().splat(vector, value)
            }
            Term::Binary(op, a, b) => {
                let a = self.lower_term(a, item, locals, vector);
                let b = self.lower_term(b, item, locals, vector);
                self.lane_binary(*op, a, b)
            }
        }
    }

    /// One wrapping or bitwise operation, on scalars or on lanes.
    fn lane_binary(
        &mut self,
        op: IntegerOp,
        a: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        let ins = self.bcx.ins();
        match op {
            IntegerOp::And => ins.band(a, b),
            IntegerOp::Or => ins.bor(a, b),
            IntegerOp::Xor => ins.bxor(a, b),
            IntegerOp::WrappingAdd => ins.iadd(a, b),
            IntegerOp::WrappingSub => ins.isub(a, b),
            IntegerOp::WrappingMul => ins.imul(a, b),
            _ => unreachable!("validated lane operation"),
        }
    }

    /// Combine a vector's lanes into one scalar of the lane type.
    fn reduce_lanes(
        &mut self,
        op: IntegerOp,
        mut lanes: cranelift_codegen::ir::Value,
        scalar: cranelift_codegen::ir::Type,
    ) -> cranelift_codegen::ir::Value {
        if op == IntegerOp::WrappingAdd {
            // Sums of widened lanes keep the narrow sum in their low bits.
            while self.bcx.func.dfg.value_type(lanes) != types::I64X2 {
                let low = self.bcx.ins().uwiden_low(lanes);
                let high = self.bcx.ins().uwiden_high(lanes);
                lanes = self.bcx.ins().iadd(low, high);
            }
        } else if self.bcx.func.dfg.value_type(lanes) != types::I64X2 {
            let little =
                MemFlagsData::new().with_endianness(cranelift_codegen::ir::Endianness::Little);
            lanes = self.bcx.ins().bitcast(types::I64X2, little, lanes);
        }
        let low = self.bcx.ins().extractlane(lanes, 0);
        let high = self.bcx.ins().extractlane(lanes, 1);
        let mut value = self.lane_binary(op, low, high);
        if scalar == types::I64 {
            return value;
        }
        if op != IntegerOp::WrappingAdd {
            // Bitwise lanes do not interact, so halves combine in place.
            let mut half = 32;
            while half >= i64::from(scalar.bits()) {
                let high = self.bcx.ins().ushr_imm_u(value, half);
                value = self.lane_binary(op, value, high);
                half /= 2;
            }
        }
        self.bcx.ins().ireduce(scalar, value)
    }
}

fn identity(op: IntegerOp) -> i64 {
    if op == IntegerOp::And { -1 } else { 0 }
}

/// `value`'s low bits, as `iconst` wants them for a narrow type.
fn lane_bits(value: i64, scalar: cranelift_codegen::ir::Type) -> i64 {
    if scalar.bits() == 64 {
        value
    } else {
        value & ((1 << scalar.bits()) - 1)
    }
}

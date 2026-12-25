//! Native lowering for the closed, trusted std.simd surface. Public values keep
//! the ordinary inline-enum ABI; eligible locals stay in private vector SSA.
//! The Plenty bodies remain the scalar implementation on every other target.
use super::*;
use cranelift_codegen::ir::{Inst, MemFlagsData, Value as NativeValue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    I32,
    U32,
    F32,
    F64x2,
    F64x4,
    /// Masks hold an all-ones or zero integer per logical lane, at the lane
    /// width of the vectors they select. Tagged storage holds `bool` lanes.
    Mask32x4,
    Mask64x2,
    Mask64x4,
}

impl Shape {
    const NUMERIC: [Self; 5] = [Self::I32, Self::U32, Self::F32, Self::F64x2, Self::F64x4];

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "i32x4" => Self::I32,
            "u32x4" => Self::U32,
            "f32x4" => Self::F32,
            "f64x2" => Self::F64x2,
            "f64x4" => Self::F64x4,
            "mask32x4" => Self::Mask32x4,
            "mask64x2" => Self::Mask64x2,
            "mask64x4" => Self::Mask64x4,
            _ => return None,
        })
    }

    fn lane(self) -> Ty {
        match self {
            Self::I32 => Ty::I32,
            Self::U32 => Ty::U32,
            Self::F32 => Ty::F32,
            Self::F64x2 | Self::F64x4 => Ty::F64,
            Self::Mask32x4 | Self::Mask64x2 | Self::Mask64x4 => Ty::Bool,
        }
    }

    /// The Cranelift type of one native part.
    fn part(self, width: Width) -> cranelift_codegen::ir::Type {
        match self {
            Self::I32 | Self::U32 => types::I32X4,
            Self::F32 => types::F32X4,
            Self::F64x4 if width == Width::Wide => types::F64X4,
            Self::F64x2 | Self::F64x4 => types::F64X2,
            Self::Mask32x4 => types::I32X4,
            Self::Mask64x4 if width == Width::Wide => types::I64X4,
            Self::Mask64x2 | Self::Mask64x4 => types::I64X2,
        }
    }

    /// Native parts of one logical vector, in lane order. Every operation
    /// applies to each part, except the halves and their concatenation.
    fn parts(self, width: Width) -> usize {
        self.lanes() / self.part(width).lane_count() as usize
    }

    /// The shape of a comparison's result; a mask's own shape.
    fn mask(self) -> Self {
        match self {
            Self::F64x2 | Self::Mask64x2 => Self::Mask64x2,
            Self::F64x4 | Self::Mask64x4 => Self::Mask64x4,
            _ => Self::Mask32x4,
        }
    }

    fn is_mask(self) -> bool {
        self.mask() == self
    }

    fn lanes(self) -> usize {
        match self {
            Self::F64x2 | Self::Mask64x2 => 2,
            _ => 4,
        }
    }
}

/// How the target lowers `f64x4`. `Wide` is one 256-bit `F64X4` value, which
/// the fork's x64 backend gives `ymm` registers with AVX2; `Narrow` is two
/// `F64X2` parts. See [`super::symbols`]'s `simd_width` for the conditions.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Width {
    #[default]
    Narrow,
    Wide,
}

/// One value per native part of a logical vector, in lane order: SSA
/// values or the variables of a promoted local.
#[derive(Clone, Copy)]
pub(super) struct Parts<T> {
    low: T,
    high: Option<T>,
}

type Native = Parts<NativeValue>;

impl<T: Copy> Parts<T> {
    /// `count` is one or two.
    fn new(count: usize, mut part: impl FnMut(usize) -> T) -> Self {
        let low = part(0);
        Self {
            low,
            high: (count == 2).then(|| part(1)),
        }
    }

    fn get(self, index: usize) -> T {
        if index == 0 {
            self.low
        } else {
            self.high.expect("second native part")
        }
    }

    fn iter(self) -> impl Iterator<Item = T> {
        std::iter::once(self.low).chain(self.high)
    }

    fn map<U>(self, mut f: impl FnMut(T) -> U) -> Parts<U> {
        Parts {
            low: f(self.low),
            high: self.high.map(f),
        }
    }

    fn zip<U: Copy, V>(self, other: Parts<U>, mut f: impl FnMut(T, U) -> V) -> Parts<V> {
        Parts {
            low: f(self.low, other.low),
            high: self.high.zip(other.high).map(|(a, b)| f(a, b)),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Add,
    Sub,
    Mul,
    Div,
    Sqrt,
    /// `to_f32x4()`, `to_f64x2()` and `to_f64x4()`: lanes converted into a
    /// vector of this shape.
    Convert(Shape),
    ToTuple,
    Compare(IntCC, FloatCC),
    /// `yes.selected(mask, no)`, or `mask.select(yes, no)` when `true`.
    Select(bool),
    Any,
    All,
    Count,
    Invert,
    And,
    Or,
    Xor,
    WrappingSum,
    /// `load_*(values, offset)`: a guarded packed read of a view's rows.
    Load,
    /// `vector.store(values, offset)`: the matching guarded packed write.
    Store,
    /// `get_*(values, index)`: a packed read of vector `index` of a view,
    /// which traps in the scalar body when the index is out of range.
    Get,
    /// `vector.set(values, index)`: the matching packed write.
    Set,
    /// `len_*(values)`: the view's whole vectors.
    Len,
    /// `tail_*(values)`: the index of the first element after them.
    Tail,
    /// `splat_*(value)`: one scalar in every lane.
    Splat,
    /// `f64x4.low()` and `f64x4.high()`: lanes 0-1 or 2-3 as an `f64x2`.
    Half(bool),
    /// `f64x2.concat(high)`: an `f64x4` of both operands' lanes.
    Concat,
}

/// A portable SIMD operation as guarded numerical state sees it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Numerical {
    /// Lane arithmetic and `splat`: a value of its operands alone.
    Pure,
    Get,
    Set,
    Len,
    Tail,
}

pub(super) struct Operation {
    shape: Shape,
    action: Action,
    output: Ty,
}

impl Operation {
    /// A view access keeps its scalar body: the body reports an invalid
    /// index, so a call site lowers the access inline and calls the body
    /// only from the cold block of a failed check.
    pub(super) fn indexed(&self) -> bool {
        matches!(self.action, Action::Get | Action::Set)
    }

    /// What guarded numerical state may do with a floating operation: see
    /// [`super::fixed_state`]. Other operations abandon its candidate.
    pub(super) fn numerical(&self) -> Option<(Numerical, i64)> {
        if !self.shape.lane().is_float() {
            return None;
        }
        let kind = match self.action {
            Action::Add
            | Action::Sub
            | Action::Mul
            | Action::Div
            | Action::Sqrt
            | Action::Convert(_)
            | Action::Splat
            | Action::Half(_)
            | Action::Concat => Numerical::Pure,
            Action::Get => Numerical::Get,
            Action::Set => Numerical::Set,
            Action::Len => Numerical::Len,
            Action::Tail => Numerical::Tail,
            _ => return None,
        };
        Some((kind, self.shape.lanes() as i64))
    }

    /// The shape of the vector the operation returns.
    fn result(&self) -> Shape {
        match self.action {
            Action::Half(_) => Shape::F64x2,
            Action::Concat => Shape::F64x4,
            Action::Convert(to) => to,
            Action::Compare(..) => self.shape.mask(),
            _ => self.shape,
        }
    }

    /// Whether the operation takes or returns an `f64x4` or its mask.
    fn f64x4(&self) -> bool {
        [self.shape, self.result()]
            .iter()
            .any(|shape| matches!(shape, Shape::F64x4 | Shape::Mask64x4))
    }
}

/// Whether lowering `name`, whose body is `body`, performs an `f64x4`
/// operation: the function is one, or it or a body it inlines calls one.
/// Only such a function uses [`Width::Wide`]; a function that merely holds
/// four `f64` values, such as a 4-tuple, keeps the two-part lowering and
/// stays identical on every CPU level.
pub(super) fn uses_f64x4(
    name: &str,
    body: &[Op],
    functions: &HashMap<String, UserFn>,
    optimize: bool,
) -> bool {
    let is_f64x4 = |name: &str| {
        functions
            .get(name)
            .and_then(|decl| operation(name, decl, optimize))
            .is_some_and(|operation| operation.f64x4())
    };
    if is_f64x4(name) {
        return true;
    }
    let mut seen = crate::hash::HashSet::default();
    let mut pending = vec![body];
    let mut found = false;
    while let Some(ops) = pending.pop() {
        crate::threading::walk(ops, &mut |op| {
            if let Op::Call(callee) | Op::TailCall(callee) = op {
                if is_f64x4(callee) {
                    found = true;
                } else if let Some(inlined) = functions
                    .get(callee.as_str())
                    .and_then(|decl| decl.inline_body.as_deref())
                    && seen.insert(callee.as_str())
                {
                    pending.push(inlined);
                }
            }
        });
        if found {
            return true;
        }
    }
    false
}

/// Exact numeric vector and mask locals without mutable borrows and split
/// numeric tuple locals without any borrows are promoted. A materialized shared borrow is a snapshot: the ownership checker prevents
/// mutation of the source for its entire lifetime. Mutable borrows and moved
/// slots retain the ordinary canonical storage path throughout the function.
///
/// An unborrowed `Option[Vector]` local is promoted to its tag word and
/// payload vector, so a list load's result reaches `match` and `unwrap`
/// without passing through tagged storage.
#[derive(Default)]
pub(super) struct State {
    locals: HashMap<u8, (Parts<Variable>, Shape)>,
    /// Promoted `Option[Vector]` locals: the tag word and the payload, which
    /// is zero while the tag is `Nothing`.
    options: HashMap<u8, (Variable, Parts<Variable>, Shape)>,
    values: HashMap<NativeValue, Native>,
    /// A native `Option[Vector]` value's canonical payload, itself in `values`.
    payloads: HashMap<NativeValue, NativeValue>,
    /// Option values built by reading a promoted local: no other value
    /// addresses their storage.
    fresh: crate::hash::HashSet<NativeValue>,
    snapshots: Vec<Vec<Inst>>,
    width: Width,
}

fn shape_of(ty: &Ty) -> Option<Shape> {
    let Ty::Enum(t) = ty else { return None };
    let name = t.name.strip_prefix("std.simd.")?;
    let shape = Shape::named(name)?;
    logical_type(ty, name, &shape.lane(), shape.lanes()).then_some(shape)
}

fn borrowed_shape(ty: &Ty) -> Option<Shape> {
    match ty {
        Ty::Ref(vector, false) => shape_of(vector),
        _ => None,
    }
}

/// The vector type and shape inside `Option[Vector]`.
fn option_shape(ty: &Ty) -> Option<(Ty, Shape)> {
    let Ty::Enum(t) = ty else { return None };
    if !t.is_option() {
        return None;
    }
    let definition = t.get();
    let [payload] = definition.variants.get(1)?.fields.as_slice() else {
        return None;
    };
    Some((payload.clone(), shape_of(payload)?))
}

/// The 128-bit half of a 256-bit part type.
fn wide_half(ty: cranelift_codegen::ir::Type) -> Option<cranelift_codegen::ir::Type> {
    (ty.bits() == 256).then(|| ty.lane_type().by(ty.lane_count() / 2))?
}

impl State {
    pub(super) fn new(
        body: &[Op],
        locals: &[(Variable, Ty)],
        inputs: usize,
        builder: &mut FunctionBuilder<'_>,
        enabled: bool,
        width: Width,
    ) -> Self {
        if !enabled || !cfg!(target_arch = "x86_64") {
            return Self::default();
        }
        let empty = Self {
            width,
            ..Self::default()
        };
        // Destructuring introduces a temporary StoreLocal/MoveLocal/Split.
        // Preserve a native tuple through that temporary as well as the stack.
        let mut tuples = Vec::new();
        crate::threading::walk(body, &mut |op| {
            if let Op::Split(t, 0) = op {
                let ty = Ty::Enum(t.clone());
                for shape in Shape::NUMERIC {
                    if ty == crate::sum::tuple(vec![shape.lane(); shape.lanes()])
                        && !tuples.iter().any(|(tuple, _)| tuple == &ty)
                    {
                        tuples.push((ty.clone(), shape));
                    }
                }
            }
        });
        if !locals.iter().skip(inputs).any(|(_, ty)| {
            shape_of(ty).is_some()
                || option_shape(ty).is_some()
                || tuples.iter().any(|(tuple, _)| tuple == ty)
        }) {
            return empty;
        }
        let mut excluded = vec![false; locals.len()];
        fn visit(body: &[Op], excluded: &mut [bool], locals: &[(Variable, Ty)]) {
            for op in body {
                match op {
                    Op::BorrowLocal(index, true) => excluded[*index as usize] = true,
                    Op::MoveLocal(index) if shape_of(&locals[*index as usize].1).is_some() => {
                        excluded[*index as usize] = true;
                    }
                    // Addressable tuples retain ordinary mutable/copy semantics.
                    Op::BorrowLocal(index, _) if shape_of(&locals[*index as usize].1).is_none() => {
                        excluded[*index as usize] = true;
                    }
                    Op::If {
                        then,
                        elifs,
                        otherwise,
                    } => {
                        visit(then, excluded, locals);
                        for arm in elifs.iter() {
                            visit(&arm.condition, excluded, locals);
                            visit(&arm.body, excluded, locals);
                        }
                        visit(otherwise, excluded, locals);
                    }
                    Op::Loop { condition, body } => {
                        visit(condition, excluded, locals);
                        visit(body, excluded, locals);
                    }
                    Op::Match(arms) => {
                        for arm in arms.iter() {
                            visit(&arm.body, excluded, locals);
                        }
                    }
                    Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => {
                        visit(cleanup, excluded, locals)
                    }
                    Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                        visit(body, excluded, locals)
                    }

                    _ => {}
                }
            }
        }
        visit(body, &mut excluded, locals);
        let options = locals
            .iter()
            .enumerate()
            .skip(inputs)
            .filter_map(|(index, (_, ty))| {
                let (_, shape) = option_shape(ty).filter(|_| !excluded[index])?;
                let tag = builder.declare_var(types::I64);
                let payload = Parts::new(shape.parts(width), |_| {
                    builder.declare_var(shape.part(width))
                });
                Some((index as u8, (tag, payload, shape)))
            })
            .collect();
        let locals = locals
            .iter()
            .enumerate()
            .skip(inputs)
            .filter_map(|(index, (_, ty))| {
                if excluded[index] {
                    return None;
                }
                let shape = shape_of(ty).or_else(|| {
                    tuples
                        .iter()
                        .find_map(|(tuple, shape)| (tuple == ty).then_some(*shape))
                })?;
                let parts = Parts::new(shape.parts(width), |_| {
                    builder.declare_var(shape.part(width))
                });
                Some((index as u8, (parts, shape)))
            })
            .collect();
        Self {
            locals,
            options,
            ..empty
        }
    }

    pub(super) fn promoted(&self, index: u8) -> bool {
        self.locals.contains_key(&index) || self.options.contains_key(&index)
    }
    pub(super) fn fresh(&self, value: NativeValue) -> bool {
        self.values.contains_key(&value) || self.fresh.contains(&value)
    }
    /// The payload of a native `Option[Vector]` value: what `unwrap` and a
    /// `Some` projection yield once the tag is known.
    pub(super) fn option_payload(&self, value: NativeValue) -> Option<NativeValue> {
        self.payloads.get(&value).copied()
    }
}

fn logical_type(ty: &Ty, name: &str, lane: &Ty, count: usize) -> bool {
    let Ty::Enum(t) = ty else { return false };
    let t = t.get();
    t.name.strip_prefix("std.simd.") == Some(name)
        && t.variants.len() == 1
        && t.variants[0].name == "Lanes"
        && t.variants[0].fields.len() == count
        && t.variants[0].fields.iter().all(|field| field == lane)
}

fn borrowed(ty: &Ty, name: &str, lane: &Ty, count: usize) -> bool {
    matches!(ty, Ty::Ref(t, false) if logical_type(t, name, lane, count))
}

/// Capability table for the baseline host backend, checked before emitting any
/// vector IR. Other hosts and unoptimized builds execute the scalar module.
pub(super) fn operation(name: &str, decl: &UserFn, optimize: bool) -> Option<Operation> {
    if let Some(shape) = decl.mask_select {
        return Some(Operation {
            shape,
            action: Action::Select(true),
            output: decl.sig.outputs[0].clone(),
        });
    }
    classify(name, &decl.sig, decl.standard_library, optimize)
}

/// Marks each instance of a mask's generic `select` over a vector of this
/// module. An instance's symbol does not name its template, so it is known by
/// its body: `yes.selected(self, no)` and nothing else. Other types run their
/// own `selected`.
pub(super) fn prepare(bodies: &[(String, Arc<[Op]>)], functions: &mut HashMap<String, UserFn>) {
    for (name, body) in bodies {
        let shape = mask_select(&functions[name], body, functions);
        functions.get_mut(name).unwrap().mask_select = shape;
    }
}

fn mask_select(decl: &UserFn, body: &[Op], functions: &HashMap<String, UserFn>) -> Option<Shape> {
    let [(_, mask), (_, yes), (_, no)] = decl.sig.inputs.as_slice() else {
        return None;
    };
    let shape = borrowed_shape(yes).filter(|shape| !shape.is_mask())?;
    if !decl.standard_library || borrowed_shape(mask) != Some(shape.mask()) || no != yes {
        return None;
    }
    let mut ops = body.iter().filter(|op| {
        !matches!(
            op,
            Op::Site(_)
                | Op::CallerSite(_)
                | Op::Access(..)
                | Op::Loan(_)
                | Op::UseLoan(_)
                | Op::EndLoan(_)
                | Op::Reborrow(_)
                | Op::ForwardsReferences
        )
    });
    let mut next = || ops.next();
    let (
        Some(Op::LoadLocal(1)),
        Some(Op::LoadLocal(0)),
        Some(Op::LoadLocal(2)),
        Some(Op::Call(callee) | Op::TailCall(callee)),
        None,
    ) = (next(), next(), next(), next(), next())
    else {
        return None;
    };
    let selected = operation(callee, functions.get(callee.as_str())?, true)?;
    (selected.shape == shape && matches!(selected.action, Action::Select(false))).then_some(shape)
}

/// [`operation`] from a declaration's parts, for passes that run before
/// functions are declared.
pub(super) fn classify(
    name: &str,
    sig: &FnSig,
    standard_library: bool,
    optimize: bool,
) -> Option<Operation> {
    if !cfg!(target_arch = "x86_64") || !optimize || !standard_library {
        return None;
    }
    let (name, method) = if let Some(vector) = name.strip_prefix("std.simd.load_") {
        (vector, "load")
    } else if let Some(vector) = name.strip_prefix("std.simd.get_") {
        (vector, "get")
    } else if let Some(vector) = name.strip_prefix("std.simd.len_") {
        (vector, "len")
    } else if let Some(vector) = name.strip_prefix("std.simd.tail_") {
        (vector, "tail")
    } else if let Some(vector) = name.strip_prefix("std.simd.splat_") {
        (vector, "splat")
    } else {
        name.strip_prefix("__plenty_class_std.simd.")?
            .split_once('.')?
    };
    let shape = Shape::named(name)?;
    if shape.is_mask() {
        return mask_operation(shape, method, sig);
    }
    if matches!(method, "load" | "store") {
        return transfer(name, shape, method == "store", sig);
    }
    if matches!(method, "get" | "set") {
        return view_access(name, shape, method == "set", sig);
    }
    if matches!(method, "len" | "tail" | "splat") {
        let lane = shape.lane();
        let inputs = sig.inputs.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
        let action = match (method, inputs.as_slice(), sig.outputs.as_slice()) {
            ("splat", [input], [output])
                if **input == lane && logical_type(output, name, &lane, shape.lanes()) =>
            {
                Action::Splat
            }
            (_, [Ty::View(element, false)], [Ty::I64]) if **element == lane => {
                if method == "len" {
                    Action::Len
                } else {
                    Action::Tail
                }
            }
            _ => return None,
        };
        return Some(Operation {
            shape,
            action,
            output: sig.outputs[0].clone(),
        });
    }
    if matches!(method, "low" | "high" | "concat") {
        return halves(name, shape, method, sig);
    }
    let float = shape.lane().is_float();
    let unsigned = matches!(shape, Shape::U32);
    let action = match method {
        "wrapping_add" if !float => Action::Add,
        "wrapping_sub" if !float => Action::Sub,
        "wrapping_mul" if !float => Action::Mul,
        "wrapping_sum" if !float => Action::WrappingSum,
        "add" if float => Action::Add,
        "sub" if float => Action::Sub,
        "mul" if float => Action::Mul,
        "div" if float => Action::Div,
        "sqrt" if float => Action::Sqrt,
        "to_f32x4" if matches!(shape, Shape::F64x2 | Shape::F64x4) => Action::Convert(Shape::F32),
        "to_f64x2" if matches!(shape, Shape::F32) => Action::Convert(Shape::F64x2),
        "to_f64x4" if matches!(shape, Shape::F32) => Action::Convert(Shape::F64x4),
        "to_tuple" => Action::ToTuple,
        "simd_eq" => Action::Compare(IntCC::Equal, FloatCC::Equal),
        "simd_ne" => Action::Compare(IntCC::NotEqual, FloatCC::NotEqual),
        "simd_lt" => Action::Compare(
            if unsigned {
                IntCC::UnsignedLessThan
            } else {
                IntCC::SignedLessThan
            },
            FloatCC::LessThan,
        ),
        "simd_le" => Action::Compare(
            if unsigned {
                IntCC::UnsignedLessThanOrEqual
            } else {
                IntCC::SignedLessThanOrEqual
            },
            FloatCC::LessThanOrEqual,
        ),
        "simd_gt" => Action::Compare(
            if unsigned {
                IntCC::UnsignedGreaterThan
            } else {
                IntCC::SignedGreaterThan
            },
            FloatCC::GreaterThan,
        ),
        "simd_ge" => Action::Compare(
            if unsigned {
                IntCC::UnsignedGreaterThanOrEqual
            } else {
                IntCC::SignedGreaterThanOrEqual
            },
            FloatCC::GreaterThanOrEqual,
        ),
        "selected" => Action::Select(false),
        _ => return None,
    };
    let input = &sig.inputs;
    let [output] = sig.outputs.as_slice() else {
        return None;
    };
    if matches!(action, Action::WrappingSum) {
        return (input.len() == 1
            && borrowed(&input[0].1, name, &shape.lane(), shape.lanes())
            && *output == shape.lane())
        .then(|| Operation {
            shape,
            action,
            output: output.clone(),
        });
    }
    if matches!(action, Action::ToTuple) {
        return (input.len() == 1
            && borrowed(&input[0].1, name, &shape.lane(), shape.lanes())
            && *output == crate::sum::tuple(vec![shape.lane(); shape.lanes()]))
        .then(|| Operation {
            shape,
            action,
            output: output.clone(),
        });
    }
    if let Action::Convert(to) = action {
        return (input.len() == 1
            && borrowed(&input[0].1, name, &shape.lane(), shape.lanes())
            && shape_of(output) == Some(to))
        .then(|| Operation {
            shape,
            action,
            output: output.clone(),
        });
    }
    if matches!(action, Action::Sqrt) {
        return (input.len() == 1
            && borrowed(&input[0].1, name, &shape.lane(), shape.lanes())
            && logical_type(output, name, &shape.lane(), shape.lanes()))
        .then(|| Operation {
            shape,
            action,
            output: output.clone(),
        });
    }
    let selected = matches!(action, Action::Select(_));
    let right = if selected { 2 } else { 1 };
    if input.len() != right + 1
        || !borrowed(&input[0].1, name, &shape.lane(), shape.lanes())
        || !borrowed(&input[right].1, name, &shape.lane(), shape.lanes())
        || (selected && borrowed_shape(&input[1].1) != Some(shape.mask()))
    {
        return None;
    }
    let operation = Operation {
        shape,
        action,
        output: output.clone(),
    };
    (shape_of(output) == Some(operation.result())).then_some(operation)
}

/// A mask's methods, except the generic `select`; see [`prepare`].
fn mask_operation(mask: Shape, method: &str, sig: &FnSig) -> Option<Operation> {
    let inputs = sig
        .inputs
        .iter()
        .map(|(_, ty)| borrowed_shape(ty))
        .collect::<Option<Vec<_>>>()?;
    let [output] = sig.outputs.as_slice() else {
        return None;
    };
    let action = match (method, inputs.as_slice()) {
        ("any", [this]) if *this == mask && *output == Ty::Bool => Action::Any,
        ("all", [this]) if *this == mask && *output == Ty::Bool => Action::All,
        ("count", [this]) if *this == mask && *output == Ty::I64 => Action::Count,
        ("invert", [this]) if *this == mask && shape_of(output) == Some(mask) => Action::Invert,
        ("and_mask" | "or_mask" | "xor_mask", [this, other])
            if *this == mask && *other == mask && shape_of(output) == Some(mask) =>
        {
            match method {
                "and_mask" => Action::And,
                "or_mask" => Action::Or,
                _ => Action::Xor,
            }
        }
        _ => return None,
    };
    Some(Operation {
        shape: mask,
        action,
        output: output.clone(),
    })
}

/// `f64x4.low()`, `f64x4.high()` and `f64x2.concat(high)`: borrowed
/// receivers of one shape and a vector of the other.
fn halves(name: &str, shape: Shape, method: &str, sig: &FnSig) -> Option<Operation> {
    let f64x2 = |ty: &Ty| borrowed(ty, "f64x2", &Ty::F64, 2);
    let inputs = sig.inputs.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
    let [output] = sig.outputs.as_slice() else {
        return None;
    };
    let action = match (shape, method, inputs.as_slice()) {
        (Shape::F64x4, "low" | "high", [receiver])
            if borrowed(receiver, name, &Ty::F64, 4)
                && logical_type(output, "f64x2", &Ty::F64, 2) =>
        {
            Action::Half(method == "high")
        }
        (Shape::F64x2, "concat", [receiver, high])
            if f64x2(receiver) && f64x2(high) && logical_type(output, "f64x4", &Ty::F64, 4) =>
        {
            Action::Concat
        }
        _ => return None,
    };
    Some(Operation {
        shape,
        action,
        output: output.clone(),
    })
}

/// A transfer's declared shape: a view of the lane type whose rows are packed
/// at the lane width, an `i64` offset, and `Option[Vector]` from a load or
/// `bool` from a store.
fn transfer(name: &str, shape: Shape, store: bool, sig: &FnSig) -> Option<Operation> {
    let lane = shape.lane();
    let vector = |ty: &Ty| logical_type(ty, name, &lane, shape.lanes());
    let rows = |ty: &Ty| {
        matches!(ty, Ty::View(element, mutable) if *mutable == store
            && **element == lane
            && metadata::list_row_bytes(&lane) == clif_type(lane.clone()).bytes() as usize)
    };
    let inputs = sig.inputs.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
    let [output] = sig.outputs.as_slice() else {
        return None;
    };
    let declared = match (store, inputs.as_slice()) {
        (true, [receiver, list, Ty::I64]) => {
            borrowed(receiver, name, &lane, shape.lanes()) && rows(list) && *output == Ty::Bool
        }
        (false, [list, Ty::I64]) => {
            rows(list) && option_shape(output).is_some_and(|(payload, _)| vector(&payload))
        }
        _ => false,
    };
    declared.then(|| Operation {
        shape,
        action: if store { Action::Store } else { Action::Load },
        output: output.clone(),
    })
}

/// A view access's declared shape: a view of the lane type whose rows are
/// packed at the lane width, an `i64` vector index, and the vector from a
/// read or nothing from a write.
fn view_access(name: &str, shape: Shape, set: bool, sig: &FnSig) -> Option<Operation> {
    let lane = shape.lane();
    let rows = |ty: &Ty| {
        matches!(ty, Ty::View(element, mutable) if *mutable == set
            && **element == lane
            && metadata::list_row_bytes(&lane) == clif_type(lane.clone()).bytes() as usize)
    };
    let inputs = sig.inputs.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
    let declared = match (set, inputs.as_slice(), sig.outputs.as_slice()) {
        (true, [receiver, view, Ty::I64], []) => {
            borrowed(receiver, name, &lane, shape.lanes()) && rows(view)
        }
        (false, [view, Ty::I64], [output]) => {
            rows(view) && logical_type(output, name, &lane, shape.lanes())
        }
        _ => false,
    };
    declared.then(|| Operation {
        shape,
        action: if set { Action::Set } else { Action::Get },
        output: sig.outputs.first().cloned().unwrap_or(Ty::Unit),
    })
}

impl Lowerer<'_, '_> {
    /// Tests a view access's vector index against the view's whole vectors,
    /// `count >> log2(lanes)`: one unsigned comparison, which also rejects a
    /// negative index. Returns the block that continues with the access,
    /// leaving the builder in the cold block for an index out of range with
    /// `args` ready for the scalar body, which reports it. Returns `None`,
    /// leaving the builder in place, when the enclosing versioned loop's
    /// test covers the index.
    pub(super) fn guard_simd_view(
        &mut self,
        op: &Operation,
        args: &mut [NativeValue],
    ) -> Option<cranelift_codegen::ir::Block> {
        let set = matches!(op.action, Action::Set);
        let [view, index] = args[usize::from(set)..] else {
            unreachable!("view access signature checked by `operation`")
        };
        let shift = op.shape.lanes().ilog2();
        if self.versioned_vector(index, view, shift) {
            return None;
        }
        let source = set.then(|| self.simd_lanes(args[0], op.shape));
        let (_, count) = self.split_view(view);
        let vectors = self.bcx.ins().ushr_imm_u(count, i64::from(shift));
        let inside = self.bcx.ins().icmp(IntCC::UnsignedLessThan, index, vectors);
        let [hit, miss] = std::array::from_fn(|_| self.bcx.create_block());
        self.bcx.set_cold_block(miss);
        self.bcx.ins().brif(inside, hit, &[], miss, &[]);
        self.bcx.seal_block(hit);
        self.bcx.switch_to_block(miss);
        self.bcx.seal_block(miss);
        if let Some(vector) = source {
            // The scalar body takes the vector by reference to its lanes'
            // storage. Building that here, not from the caller's lazy
            // snapshot, keeps the vector in a register on the hot path.
            let storage = self.inline_storage(op.shape.lanes() * 16);
            for lane in 0..op.shape.lanes() {
                let value = self.native_lane(vector, lane);
                let slot = self.bcx.ins().iadd_imm_s(storage, (lane * 16) as i64);
                self.store_slot(slot, value, &op.shape.lane());
            }
            let value = self.bcx.ins().uextend(types::I128, storage);
            let slot = self.inline_storage(16);
            self.bcx
                .ins()
                .store(MemFlagsData::trusted(), value, slot, 0);
            args[0] = self.bcx.ins().uextend(types::I128, slot);
        }
        Some(hit)
    }

    /// Whether the versioned loop copy being lowered may skip the check of
    /// the vector index `index` against the whole vectors of `view`,
    /// recording the test that copy then needs. Only the range counter plus
    /// a small constant qualifies; see [`super::induction::Version`].
    fn versioned_vector(&mut self, index: NativeValue, view: NativeValue, shift: u32) -> bool {
        use super::induction::{Assumed, LengthOf, VERSION_OFFSET, offset};
        let dfg = &self.bcx.func.dfg;
        let bounds = &self.counters.bounds;
        let Some(version) = &bounds.version else {
            return false;
        };
        let view = bounds.canonical(dfg, view);
        if version.entries.get(&view) != Some(&true) {
            return false;
        }
        let (base, k) = offset(dfg, index);
        let below_stop = bounds
            .below
            .get(&base)
            .is_some_and(|&bound| Some(bounds.canonical(dfg, bound)) == version.stop);
        if !(0..=VERSION_OFFSET).contains(&k) || !below_stop || !self.nonnegative_operand(base) {
            return false;
        }
        let assumed = Assumed::Counter(LengthOf::Vectors(view, shift));
        let version = self.counters.bounds.version.as_mut().unwrap();
        match version.assumed.iter_mut().find(|(a, _)| *a == assumed) {
            Some((_, most)) => *most = (*most).max(k),
            None => version.assumed.push((assumed, k)),
        }
        true
    }

    /// The packed read or write of vector `index`, whose index is in range.
    pub(super) fn lower_simd_view(&mut self, op: &Operation, args: &[NativeValue]) {
        let set = matches!(op.action, Action::Set);
        let source = set.then(|| self.simd_lanes(args[0], op.shape));
        let [view, index] = args[usize::from(set)..] else {
            unreachable!("view access signature checked by `operation`")
        };
        let (rows, _) = self.split_view(view);
        // x86-64 scales an index by at most 8, so a 16-byte vector's address
        // is `rows + (index + index) * 8`: one `lea` and the access's own
        // addressing mode, not a copy and a shift. A 32-byte vector's is
        // `rows + (index << 2) * 8`, in one 32-byte part or two 16-byte parts.
        let part = self.simd_part(op.shape);
        let part_bytes = part.bytes();
        let scaled = if part_bytes as usize * self.simd_parts(op.shape) == 16 {
            self.bcx.ins().iadd(index, index)
        } else {
            self.bcx.ins().ishl_imm_u(index, 2)
        };
        let address = self.row_address(rows, scaled, 8);
        let flags = MemFlagsData::trusted();
        let offset = |part: usize| (part as u32 * part_bytes) as i32;
        match source {
            // A write returns `()`, which has no value.
            Some(vector) => {
                for (part, value) in vector.iter().enumerate() {
                    self.bcx.ins().store(flags, value, address, offset(part));
                }
            }
            None => {
                let vector = Parts::new(self.simd_parts(op.shape), |index| {
                    self.bcx.ins().load(part, flags, address, offset(index))
                });
                let value = self.materialize_simd(vector, op.shape, &op.output);
                self.stack.push((value, op.output.clone()));
            }
        }
    }

    /// The Cranelift type of one native part of `shape` on this target.
    fn simd_part(&self, shape: Shape) -> cranelift_codegen::ir::Type {
        shape.part(self.portable_simd.width)
    }

    fn simd_parts(&self, shape: Shape) -> usize {
        shape.parts(self.portable_simd.width)
    }

    /// Logical lane `lane` of a native vector. A lane of a 256-bit part is
    /// read from its 128-bit half, so lanes of one half share an extract.
    fn native_lane(&mut self, vector: Native, lane: usize) -> NativeValue {
        let ty = self.bcx.func.dfg.value_type(vector.low);
        let per = ty.lane_count() as usize;
        let mut part = vector.get(lane / per);
        let mut index = lane % per;
        if let Some(half) = wide_half(ty) {
            let halves = half.lane_count() as usize;
            part = self
                .bcx
                .ins()
                .x86_vextractf128(half, part, (index / halves) as u8);
            index %= halves;
        }
        self.bcx.ins().extractlane(part, index as u8)
    }

    /// Lane `lane` of a native `shape`, as tagged storage holds it.
    fn logical_lane(&mut self, vector: Native, shape: Shape, lane: usize) -> NativeValue {
        let lane = self.native_lane(vector, lane);
        if shape.is_mask() {
            self.bcx.ins().icmp_imm_s(IntCC::NotEqual, lane, 0)
        } else {
            lane
        }
    }

    /// A native vector of lanes as tagged storage holds them, in lane order.
    fn native_from_logical_lanes(&mut self, shape: Shape, lanes: &mut [NativeValue]) -> Native {
        let part = self.simd_part(shape);
        if shape.is_mask() {
            for lane in lanes.iter_mut() {
                let wide = self.bcx.ins().uextend(part.lane_type(), *lane);
                *lane = self.bcx.ins().ineg(wide);
            }
        }
        self.native_from_lanes(shape, part, lanes)
    }

    /// A native vector of `lanes`, in lane order.
    fn native_from_lanes(
        &mut self,
        shape: Shape,
        ty: cranelift_codegen::ir::Type,
        lanes: &[NativeValue],
    ) -> Native {
        let per = ty.lane_count() as usize;
        Parts::new(shape.lanes() / per, |part| {
            let lanes = &lanes[part * per..][..per];
            // Two 128-bit halves pair their lanes with one unpack each; a
            // 256-bit insert per lane would broadcast and blend.
            let Some(half) = wide_half(ty) else {
                return self.vector_from_lanes(ty, lanes);
            };
            let (low, high) = lanes.split_at(half.lane_count() as usize);
            let low = self.vector_from_lanes(half, low);
            let high = self.vector_from_lanes(half, high);
            self.bcx.ins().x86_vinsertf128(ty, low, high)
        })
    }

    fn vector_from_lanes(
        &mut self,
        ty: cranelift_codegen::ir::Type,
        lanes: &[NativeValue],
    ) -> NativeValue {
        let mut vector = self.bcx.ins().splat(ty, lanes[0]);
        for (index, &lane) in lanes.iter().enumerate().skip(1) {
            vector = self.bcx.ins().insertlane(vector, lane, index as u8);
        }
        vector
    }

    fn record_simd_snapshot(&mut self, before: Option<Inst>) {
        let block = self.bcx.current_block().expect("SIMD snapshot block");
        let layout = &self.bcx.func.layout;
        let mut next = before.map_or(layout.first_inst(block), |inst| layout.next_inst(inst));
        let mut instructions = Vec::new();
        while let Some(inst) = next {
            instructions.push(inst);
            next = layout.next_inst(inst);
        }
        self.portable_simd.snapshots.push(instructions);
    }

    /// Cranelift conservatively retains stores even in an unused stack slot.
    /// Remove only our private materializations whose SSA results never reach
    /// any other instruction. References between snapshots retain dependencies;
    /// calls, returns and block arguments count as observable uses too.
    pub(super) fn finish_portable_simd(&mut self) {
        let groups = &self.portable_simd.snapshots;
        if groups.is_empty() {
            return;
        }
        let mut owners = HashMap::default();
        let mut values = HashMap::default();
        for (group, instructions) in groups.iter().enumerate() {
            for &inst in instructions {
                owners.insert(inst, group);
                for &value in self.bcx.func.dfg.inst_results(inst) {
                    values.insert(value, group);
                }
            }
        }
        let mut dependencies = vec![Vec::new(); groups.len()];
        let mut live = vec![false; groups.len()];
        let mut work = Vec::new();
        for block in self.bcx.func.layout.blocks() {
            for inst in self.bcx.func.layout.block_insts(block) {
                for value in self.bcx.func.dfg.inst_values(inst) {
                    let value = self.bcx.func.dfg.resolve_aliases(value);
                    let Some(&producer) = values.get(&value) else {
                        continue;
                    };
                    match owners.get(&inst) {
                        Some(&consumer) if producer != consumer => {
                            dependencies[consumer].push(producer)
                        }
                        Some(_) => {}
                        None if !live[producer] => {
                            live[producer] = true;
                            work.push(producer);
                        }
                        None => {}
                    }
                }
            }
        }
        while let Some(consumer) = work.pop() {
            for &producer in &dependencies[consumer] {
                if !live[producer] {
                    live[producer] = true;
                    work.push(producer);
                }
            }
        }
        for (group, instructions) in groups.iter().enumerate() {
            if !live[group] {
                for &inst in instructions {
                    self.bcx.func.layout.remove_inst(inst);
                }
            }
        }
    }

    fn materialize_simd(&mut self, vector: Native, shape: Shape, ty: &Ty) -> NativeValue {
        let before = self
            .bcx
            .func
            .layout
            .last_inst(self.bcx.current_block().unwrap());
        let storage = self.inline_storage(ty.inline_bytes());
        for index in 0..shape.lanes() {
            let lane = self.logical_lane(vector, shape, index);
            let slot = self.bcx.ins().iadd_imm_s(storage, (index * 16) as i64);
            self.store_slot(slot, lane, &shape.lane());
        }
        let value = self.bcx.ins().uextend(types::I128, storage);
        self.portable_simd.values.insert(value, vector);
        self.record_simd_snapshot(before);
        value
    }

    /// Constructors use the same private native value and lazy canonical snapshot
    /// as arithmetic results. Escapes retain the snapshot through ordinary uses.
    pub(super) fn construct_simd(&mut self, ty: &Ty) -> Result<bool> {
        if !self.module.optimizes() || !cfg!(target_arch = "x86_64") {
            return Ok(false);
        }
        let Some(shape) = shape_of(ty) else {
            return Ok(false);
        };
        let mut lanes = Vec::with_capacity(shape.lanes());
        for _ in 0..shape.lanes() {
            lanes.push(self.pop_typed(shape.lane())?.0);
        }
        lanes.reverse();
        let vector = self.native_from_logical_lanes(shape, &mut lanes);
        let value = self.materialize_simd(vector, shape, ty);
        self.stack.push((value, ty.clone()));
        Ok(true)
    }

    /// Only values produced by native lowering are eligible. Ordinary tuples,
    /// addressable copies and values crossing an ABI boundary keep their layout.
    pub(super) fn split_simd(&mut self, value: NativeValue, fields: &[Ty]) -> bool {
        let Some(&vector) = self.portable_simd.values.get(&value) else {
            return false;
        };
        let part = self.bcx.func.dfg.value_type(vector.low);
        let mask = fields.iter().all(|ty| *ty == Ty::Bool);
        if fields.len() != part.lane_count() as usize * vector.iter().count()
            || !mask
                && fields
                    .iter()
                    .any(|ty| clif_type(ty.clone()) != part.lane_type())
        {
            return false;
        }
        for (index, ty) in fields.iter().enumerate() {
            let mut lane = self.native_lane(vector, index);
            if mask {
                lane = self.bcx.ins().icmp_imm_s(IntCC::NotEqual, lane, 0);
            }
            self.stack.push((lane, ty.clone()));
        }
        true
    }

    /// Empty ownership slots have no observable value. Do not interpret their
    /// null canonical pointer as lane storage when clearing a promoted tuple.
    pub(super) fn clear_simd_local(&mut self, index: u8) -> bool {
        if let Some(&(tag, payload, shape)) = self.portable_simd.options.get(&index) {
            let nothing = self.bcx.ins().iconst(types::I64, 0);
            let zero = self.zero_simd(shape);
            self.bcx.def_var(tag, nothing);
            self.define_parts(payload, zero);
            return true;
        }
        let Some(&(variable, shape)) = self.portable_simd.locals.get(&index) else {
            return false;
        };
        let zero = self.zero_simd(shape);
        self.define_parts(variable, zero);
        true
    }

    fn define_parts(&mut self, variables: Parts<Variable>, vector: Native) {
        variables.zip(vector, |variable, value| self.bcx.def_var(variable, value));
    }

    fn use_parts(&mut self, variables: Parts<Variable>) -> Native {
        variables.map(|variable| self.bcx.use_var(variable))
    }

    fn zero_simd(&mut self, shape: Shape) -> Native {
        let part = self.simd_part(shape);
        let zero = match part.lane_type() {
            types::F32 => self.bcx.ins().f32const(0.0),
            types::F64 => self.bcx.ins().f64const(0.0),
            lane => self.bcx.ins().iconst(lane, 0),
        };
        Parts::new(self.simd_parts(shape), |_| self.bcx.ins().splat(part, zero))
    }

    /// The canonical `Option[Vector]` for tag word `tag` (1 is `Some`) and
    /// payload `vector`, as a lazy snapshot. `Nothing` has a zero payload
    /// word, as its constructor gives it.
    fn option_simd(
        &mut self,
        tag: NativeValue,
        vector: Native,
        shape: Shape,
        option: &Ty,
    ) -> NativeValue {
        let (payload_ty, _) = option_shape(option).expect("Option[Vector]");
        let payload = self.materialize_simd(vector, shape, &payload_ty);
        let before = self
            .bcx
            .func
            .layout
            .last_inst(self.bcx.current_block().unwrap());
        let storage = self.raw_word(payload);
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let word = self.bcx.ins().select(tag, storage, zero);
        let value = self.bcx.ins().iconcat(word, tag);
        self.record_simd_snapshot(before);
        self.portable_simd.payloads.insert(value, payload);
        value
    }

    /// The tag word and payload vector of a canonical `Option[Vector]`.
    fn option_simd_parts(&mut self, value: NativeValue, shape: Shape) -> (NativeValue, Native) {
        let tag = self.sum_tag(value);
        let storage = self.raw_word(value);
        let some = self.bcx.create_block();
        let nothing = self.bcx.create_block();
        let done = self.bcx.create_block();
        for _ in 0..self.simd_parts(shape) {
            self.bcx.append_block_param(done, self.simd_part(shape));
        }
        self.bcx.ins().brif(tag, some, &[], nothing, &[]);
        self.bcx.switch_to_block(some);
        self.bcx.seal_block(some);
        let vector = self.gather_simd_lanes(storage, shape);
        let args = vector.iter().map(BlockArg::Value).collect::<Vec<_>>();
        self.bcx.ins().jump(done, &args);
        self.bcx.switch_to_block(nothing);
        self.bcx.seal_block(nothing);
        let zero = self.zero_simd(shape);
        let args = zero.iter().map(BlockArg::Value).collect::<Vec<_>>();
        self.bcx.ins().jump(done, &args);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        let params = self.bcx.block_params(done).to_vec();
        (tag, Parts::new(params.len(), |part| params[part]))
    }

    pub(super) fn read_simd_local(&mut self, index: u8) -> Option<NativeValue> {
        if let Some(&(tag, payload, shape)) = self.portable_simd.options.get(&index) {
            let tag = self.bcx.use_var(tag);
            let vector = self.use_parts(payload);
            let ty = self.locals[index as usize].1.clone();
            let value = self.option_simd(tag, vector, shape, &ty);
            self.portable_simd.fresh.insert(value);
            return Some(value);
        }
        let (variable, shape) = *self.portable_simd.locals.get(&index)?;
        let vector = self.use_parts(variable);
        let ty = self.locals[index as usize].1.clone();
        Some(self.materialize_simd(vector, shape, &ty))
    }

    pub(super) fn write_simd_local(&mut self, index: u8, value: NativeValue) -> bool {
        if let Some(&(tag, payload, shape)) = self.portable_simd.options.get(&index) {
            let native = self
                .portable_simd
                .payloads
                .get(&value)
                .map(|payload| self.portable_simd.values[payload]);
            let (word, vector) = match native {
                // Built by `option_simd` as `iconcat(word, tag)`.
                Some(vector) => (self.high_word(value), vector),
                None => self.option_simd_parts(value, shape),
            };
            self.bcx.def_var(tag, word);
            self.define_parts(payload, vector);
            return true;
        }
        let Some(&(variable, shape)) = self.portable_simd.locals.get(&index) else {
            return false;
        };
        let vector = if let Some(&vector) = self.portable_simd.values.get(&value) {
            vector
        } else {
            let storage = self.raw_word(value);
            self.gather_simd_lanes(storage, shape)
        };
        self.define_parts(variable, vector);
        true
    }

    pub(super) fn borrow_simd_local(&mut self, index: u8) -> Option<NativeValue> {
        let value = self.read_simd_local(index)?;
        let vector = self.portable_simd.values[&value];
        let before = self
            .bcx
            .func
            .layout
            .last_inst(self.bcx.current_block().unwrap());
        let slot = self.inline_storage(16);
        self.bcx
            .ins()
            .store(MemFlagsData::trusted(), value, slot, 0);
        let reference = self.bcx.ins().uextend(types::I128, slot);
        self.portable_simd.values.insert(reference, vector);
        self.record_simd_snapshot(before);
        Some(reference)
    }

    fn simd_lanes(&mut self, reference: NativeValue, shape: Shape) -> Native {
        if let Some(&vector) = self.portable_simd.values.get(&reference) {
            return vector;
        }
        // References may project through enclosing Option/Result payloads. The
        // payload word still addresses the same inline multi-field storage.
        let storage = self.reference_word(reference);
        self.gather_simd_lanes(storage, shape)
    }

    fn gather_simd_lanes(&mut self, storage: NativeValue, shape: Shape) -> Native {
        let lane = clif_type(shape.lane());
        let mut lanes = (0..shape.lanes())
            .map(|index| {
                self.bcx
                    .ins()
                    .load(lane, MemFlagsData::trusted(), storage, (index * 16) as i32)
            })
            .collect::<Vec<_>>();
        self.native_from_logical_lanes(shape, &mut lanes)
    }

    /// Reads or writes all lanes as one packed vector: a scalar view holds
    /// its rows at the lane width, in lane order. The span must satisfy
    /// `0 <= offset <= length - lanes`, the scalar bodies' guard; comparing
    /// against the limit, which is negative for a short view, never adds to
    /// `offset`. A span that does not fit leaves the view untouched and yields
    /// `Nothing` or `False`; neither path traps.
    fn lower_simd_transfer(&mut self, op: &Operation, args: &[NativeValue]) {
        let store = matches!(op.action, Action::Store);
        let source = store.then(|| self.simd_lanes(args[0], op.shape));
        let [view, offset] = args[usize::from(store)..] else {
            unreachable!("transfer signature checked by `operation`")
        };
        let (rows, length) = self.split_view(view);
        let flags = MemFlagsData::trusted();
        let part = self.simd_part(op.shape);
        let row_bytes = i64::from(part.lane_type().bytes());
        let limit = self
            .bcx
            .ins()
            .iadd_imm_s(length, -(op.shape.lanes() as i64));
        let [bounded, hit, miss, done] = std::array::from_fn(|_| self.bcx.create_block());
        self.bcx.set_cold_block(miss);
        // The result's tag word or truth value; a load also merges its vector.
        let outcome = if store { types::I8 } else { types::I64 };
        self.bcx.append_block_param(done, outcome);
        if !store {
            for _ in 0..self.simd_parts(op.shape) {
                self.bcx.append_block_param(done, part);
            }
        }
        let offset_of = |index: usize| (index as u32 * part.bytes()) as i32;
        let negative = self.bcx.ins().icmp_imm_s(IntCC::SignedLessThan, offset, 0);
        self.bcx.ins().brif(negative, miss, &[], bounded, &[]);
        self.bcx.switch_to_block(bounded);
        self.bcx.seal_block(bounded);
        let late = self.bcx.ins().icmp(IntCC::SignedGreaterThan, offset, limit);
        self.bcx.ins().brif(late, miss, &[], hit, &[]);
        for (block, fits) in [(hit, true), (miss, false)] {
            self.bcx.switch_to_block(block);
            self.bcx.seal_block(block);
            let flag = self.bcx.ins().iconst(outcome, i64::from(fits));
            let vector = match source {
                Some(vector) if fits => {
                    let address = self.row_address(rows, offset, row_bytes);
                    for (part, value) in vector.iter().enumerate() {
                        self.bcx.ins().store(flags, value, address, offset_of(part));
                    }
                    None
                }
                Some(_) => None,
                None if fits => {
                    let address = self.row_address(rows, offset, row_bytes);
                    Some(Parts::new(self.simd_parts(op.shape), |index| {
                        self.bcx.ins().load(part, flags, address, offset_of(index))
                    }))
                }
                None => Some(self.zero_simd(op.shape)),
            };
            let mut results = vec![BlockArg::Value(flag)];
            results.extend(
                vector
                    .into_iter()
                    .flat_map(Parts::iter)
                    .map(BlockArg::Value),
            );
            self.bcx.ins().jump(done, &results);
        }
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        let params = self.bcx.block_params(done).to_vec();
        let value = match params[..] {
            [tag, ref vector @ ..] if !store => {
                let vector = Parts::new(vector.len(), |part| vector[part]);
                self.option_simd(tag, vector, op.shape, &op.output)
            }
            _ => params[0],
        };
        self.stack.push((value, op.output.clone()));
    }

    pub(super) fn lower_portable_simd(&mut self, op: &Operation, args: &[NativeValue]) {
        if matches!(op.action, Action::Load | Action::Store) {
            return self.lower_simd_transfer(op, args);
        }
        if op.indexed() {
            return self.lower_simd_view(op, args);
        }
        if matches!(op.action, Action::Len | Action::Tail) {
            let (_, count) = self.split_view(args[0]);
            let shift = i64::from(op.shape.lanes().ilog2());
            let mut result = self.bcx.ins().ushr_imm_u(count, shift);
            if matches!(op.action, Action::Tail) {
                result = self.bcx.ins().ishl_imm_u(result, shift);
            }
            // At most the view's count, which is not negative.
            self.counters.nonnegative.insert(result);
            self.stack.push((result, Ty::I64));
            return;
        }
        if matches!(op.action, Action::Splat) {
            let part = self.simd_part(op.shape);
            let vector = Parts::new(self.simd_parts(op.shape), |_| {
                self.bcx.ins().splat(part, args[0])
            });
            let value = self.materialize_simd(vector, op.shape, &op.output);
            self.stack.push((value, op.output.clone()));
            return;
        }
        if let Action::Select(mask_first) = op.action {
            let [yes, mask] = if mask_first { [1, 0] } else { [0, 1] };
            let yes = self.simd_lanes(args[yes], op.shape);
            let mask = self.simd_lanes(args[mask], op.shape.mask());
            let no = self.simd_lanes(args[2], op.shape);
            let result = mask.zip(yes.zip(no, |yes, no| (yes, no)), |mask, (yes, no)| {
                let ty = self.bcx.func.dfg.value_type(yes);
                let mask = self.bcx.ins().bitcast(ty, MemFlagsData::new(), mask);
                self.bcx.ins().bitselect(mask, yes, no)
            });
            let value = self.materialize_simd(result, op.shape, &op.output);
            self.stack.push((value, op.output.clone()));
            return;
        }
        let left = self.simd_lanes(args[0], op.shape);
        if matches!(op.action, Action::Any | Action::All | Action::Count) {
            let result = self.summarize_mask(left, op);
            self.stack.push((result, op.output.clone()));
            return;
        }
        if matches!(op.action, Action::WrappingSum) {
            // Keep the existing modular lane-order fold, without materializing
            // an enum and calling its scalar body. In particular, a subsequent
            // vector reduction need not survive this reduction's ABI call.
            let mut sum = self.native_lane(left, 0);
            for index in 1..op.shape.lanes() {
                let lane = self.native_lane(left, index);
                sum = self.bcx.ins().iadd(sum, lane);
            }
            self.stack.push((sum, op.output.clone()));
            return;
        }
        if matches!(op.action, Action::ToTuple) {
            let value = self.materialize_simd(left, op.shape, &op.output);
            self.stack.push((value, op.output.clone()));
            return;
        }
        if matches!(op.action, Action::Sqrt | Action::Invert | Action::Half(_)) {
            let result = match op.action {
                Action::Half(high) if left.high.is_none() => Parts {
                    low: self
                        .bcx
                        .ins()
                        .x86_vextractf128(types::F64X2, left.low, u8::from(high)),
                    high: None,
                },
                Action::Half(high) => Parts {
                    low: left.get(usize::from(high)),
                    high: None,
                },
                Action::Invert => left.map(|part| self.bcx.ins().bnot(part)),
                _ => left.map(|part| self.bcx.ins().sqrt(part)),
            };
            let value = self.materialize_simd(result, op.result(), &op.output);
            self.stack.push((value, op.output.clone()));
            return;
        }
        if let Action::Convert(to) = op.action {
            // `cvtpd2ps` rounds as the scalar cast does and zeroes lanes 2
            // and 3; `cvtps2pd` widens lanes 0 and 1 exactly. `f64x4` moves
            // 64-bit halves between its parts and the `f32x4`, viewed as
            // `f64x2`. A 256-bit `f64x4` part is converted as its two halves,
            // which the fork's 256-bit lowering does not convert.
            let little =
                MemFlagsData::new().with_endianness(cranelift_codegen::ir::Endianness::Little);
            let result = if matches!(op.shape, Shape::F32) {
                let low = self.bcx.ins().fvpromote_low(left.low);
                let high = (to == Shape::F64x4).then(|| {
                    // Bytes 8-15 in both halves: one `pshufd`.
                    let mask = (8..16).chain(8..16).collect::<Vec<u8>>();
                    let mask = self
                        .bcx
                        .func
                        .dfg
                        .immediates
                        .push(cranelift_codegen::ir::ConstantData::from(&mask[..]));
                    let bytes = self.bcx.ins().bitcast(types::I8X16, little, left.low);
                    let high = self.bcx.ins().shuffle(bytes, bytes, mask);
                    let high = self.bcx.ins().bitcast(types::F32X4, little, high);
                    self.bcx.ins().fvpromote_low(high)
                });
                match high {
                    Some(high) if self.simd_parts(to) == 1 => Parts {
                        low: self.bcx.ins().x86_vinsertf128(types::F64X4, low, high),
                        high: None,
                    },
                    high => Parts { low, high },
                }
            } else {
                let (low, high) = match left.high {
                    Some(high) => (left.low, Some(high)),
                    None if wide_half(self.bcx.func.dfg.value_type(left.low)).is_some() => (
                        self.bcx.ins().x86_vextractf128(types::F64X2, left.low, 0),
                        Some(self.bcx.ins().x86_vextractf128(types::F64X2, left.low, 1)),
                    ),
                    None => (left.low, None),
                };
                let mut low = self.bcx.ins().fvdemote(low);
                if let Some(high) = high {
                    let high = self.bcx.ins().fvdemote(high);
                    let high = self.bcx.ins().bitcast(types::F64X2, little, high);
                    let high = self.bcx.ins().extractlane(high, 0);
                    let pairs = self.bcx.ins().bitcast(types::F64X2, little, low);
                    let pairs = self.bcx.ins().insertlane(pairs, high, 1);
                    low = self.bcx.ins().bitcast(types::F32X4, little, pairs);
                }
                Parts { low, high: None }
            };
            let value = self.materialize_simd(result, to, &op.output);
            self.stack.push((value, op.output.clone()));
            return;
        }
        let right = self.simd_lanes(args[1], op.shape);
        let float = op.shape.lane().is_float();
        let ins = |lowerer: &mut Self, left, right| {
            let ins = lowerer.bcx.ins();
            match op.action {
                Action::Add if float => ins.fadd(left, right),
                Action::Sub if float => ins.fsub(left, right),
                Action::Mul if float => ins.fmul(left, right),
                Action::Div => ins.fdiv(left, right),
                Action::Add => ins.iadd(left, right),
                Action::Sub => ins.isub(left, right),
                Action::Mul => ins.imul(left, right),
                Action::And => ins.band(left, right),
                Action::Or => ins.bor(left, right),
                Action::Xor => ins.bxor(left, right),
                Action::Compare(_, cc) if float => ins.fcmp(cc, left, right),
                Action::Compare(cc, _) => ins.icmp(cc, left, right),
                _ => unreachable!("lowered separately"),
            }
        };
        let result = match op.action {
            Action::Concat if self.portable_simd.width == Width::Wide => Parts {
                low: self
                    .bcx
                    .ins()
                    .x86_vinsertf128(types::F64X4, left.low, right.low),
                high: None,
            },
            Action::Concat => Parts {
                low: left.low,
                high: Some(right.low),
            },
            _ => left.zip(right, |l, r| ins(self, l, r)),
        };
        let value = self.materialize_simd(result, op.result(), &op.output);
        self.stack.push((value, op.output.clone()));
    }

    /// `any`, `all` or `count` of a mask, from its lanes' sign bits.
    fn summarize_mask(&mut self, mask: Native, op: &Operation) -> NativeValue {
        let part = self.bcx.func.dfg.value_type(mask.low);
        let mask = match wide_half(part) {
            Some(half) => Parts::new(2, |index| {
                self.bcx.ins().x86_vextractf128(half, mask.low, index as u8)
            }),
            None => mask,
        };
        let lanes = op.shape.lanes() / mask.iter().count();
        if matches!(op.action, Action::Count) {
            let mut bits = self.bcx.ins().vhigh_bits(types::I64, mask.low);
            if let Some(high) = mask.high {
                let high = self.bcx.ins().vhigh_bits(types::I64, high);
                let high = self.bcx.ins().ishl_imm_u(high, lanes as i64);
                bits = self.bcx.ins().bor(bits, high);
            }
            // Nibble `n` holds the number of set bits in `n`: baseline x86-64
            // has no population count instruction.
            let table = self.bcx.ins().iconst(types::I64, 0x4332_3221_3221_2110);
            let shift = self.bcx.ins().ishl_imm_u(bits, 2);
            let counts = self.bcx.ins().ushr(table, shift);
            let count = self.bcx.ins().band_imm_u(counts, 15);
            self.counters.nonnegative.insert(count);
            self.counters.at_most.insert(count, op.shape.lanes() as u64);
            return count;
        }
        let all = matches!(op.action, Action::All);
        let folded = match mask.high {
            Some(high) if all => self.bcx.ins().band(mask.low, high),
            Some(high) => self.bcx.ins().bor(mask.low, high),
            None => mask.low,
        };
        let bits = self.bcx.ins().vhigh_bits(types::I32, folded);
        if all {
            let every = (1i64 << lanes) - 1;
            self.bcx.ins().icmp_imm_s(IntCC::Equal, bits, every)
        } else {
            self.bcx.ins().icmp_imm_s(IntCC::NotEqual, bits, 0)
        }
    }
}

//! `Box[T]`: one owned heap value. Recursive types reach themselves through
//! boxes, so every other value can keep its storage inline. `Shared[T]` uses
//! the same counted heap record with several owners, so it never moves its
//! content out and never lends it mutably.
use crate::op::Ty;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Fully resolved public interface; signatures exclude the erased receiver.
pub struct ProtocolType {
    pub name: String,
    pub arguments: Vec<Ty>,
    pub methods: Vec<ProtocolMethod>,
    has_weak: bool,
}
impl Clone for ProtocolType {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            arguments: self.arguments.clone(),
            methods: self.methods.clone(),
            // Cloning promotes every weak edge in arguments and method signatures.
            has_weak: false,
        }
    }
}
impl std::fmt::Debug for ProtocolType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProtocolType")
            .field("name", &self.name)
            .field("arguments", &self.arguments)
            .field("methods", &self.methods)
            .finish()
    }
}
impl PartialEq for ProtocolType {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.arguments == other.arguments
            && self.methods == other.methods
    }
}
impl Eq for ProtocolType {}
impl Hash for ProtocolType {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
        self.arguments.hash(state);
        self.methods.hash(state);
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProtocolMethod {
    pub name: String,
    pub mutable: bool,
    pub signature: crate::op::CallableSig,
}
impl ProtocolType {
    pub fn new(name: String, arguments: Vec<Ty>, methods: Vec<ProtocolMethod>) -> Self {
        let has_weak = arguments.iter().any(Ty::has_weak)
            || methods.iter().any(|method| method.signature.has_weak());
        Self {
            name,
            arguments,
            methods,
            has_weak,
        }
    }
    #[inline]
    pub(crate) fn has_weak(&self) -> bool {
        self.has_weak
    }
    pub fn types(&self) -> impl Iterator<Item = &Ty> {
        self.arguments
            .iter()
            .chain(self.methods.iter().flat_map(|method| {
                method
                    .signature
                    .inputs
                    .iter()
                    .chain(method.signature.output.iter())
            }))
    }
    pub(crate) fn map_types(&self, mut map: impl FnMut(&Ty) -> Ty) -> Self {
        Self::new(
            self.name.clone(),
            self.arguments.iter().map(&mut map).collect(),
            self.methods
                .iter()
                .map(|method| ProtocolMethod {
                    name: method.name.clone(),
                    mutable: method.mutable,
                    signature: crate::op::CallableSig::new(
                        method.signature.inputs.iter().map(&mut map).collect(),
                        method.signature.output.as_ref().map(&mut map),
                    ),
                })
                .collect(),
        )
    }
    pub fn identity_name(&self) -> String {
        if self.arguments.is_empty() {
            return format!("Box[{}]", self.name);
        }
        format!(
            "Box[{}[{}]]",
            self.name,
            self.arguments
                .iter()
                .map(Ty::identity_name)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}
impl std::fmt::Display for ProtocolType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Box[{}", self.name)?;
        if !self.arguments.is_empty() {
            f.write_str("[")?;
            for (i, argument) in self.arguments.iter().enumerate() {
                if i != 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{argument}")?;
            }
            f.write_str("]")?;
        }
        f.write_str("]")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoxOp {
    /// The checked concrete Box or Shared constructor, plus a borrowed
    /// allocator handle after the value being consumed.
    Selected(Arc<BoxOp>),
    /// Move a value into a new box; allocation failure drops the value.
    New(Ty),
    /// Move the content out and free the box.
    Take(Ty),
    /// Borrow the content through a borrowed box.
    Ref(Ty, bool),
    /// Move a value into a new shared owner; allocation failure drops the value.
    Share(Ty),
    /// Borrow the content shared through a borrowed shared owner.
    SharedRef(Ty),
}
impl BoxOp {
    pub fn signature(&self) -> (Vec<Ty>, Ty) {
        match self {
            Self::Selected(original) => {
                let (mut inputs, output) = original.signature();
                inputs.push(crate::collection::allocator_handle());
                (inputs, output)
            }
            Self::New(t) => (
                vec![t.clone()],
                crate::sum::result(Ty::Box(Ty::arc(t.clone())), crate::sum::alloc_error()),
            ),
            Self::Take(t) => (vec![Ty::Box(Ty::arc(t.clone()))], t.clone()),
            Self::Ref(t, mutable) => (
                vec![Ty::Ref(Ty::arc(Ty::Box(Ty::arc(t.clone()))), *mutable)],
                Ty::Ref(Ty::arc(t.clone()), *mutable),
            ),
            Self::Share(t) => (
                vec![t.clone()],
                crate::sum::result(Ty::Shared(Ty::arc(t.clone())), crate::sum::alloc_error()),
            ),
            Self::SharedRef(t) => (
                vec![Ty::Ref(Ty::arc(Ty::Shared(Ty::arc(t.clone()))), false)],
                Ty::Ref(Ty::arc(t.clone()), false),
            ),
        }
    }
}

/// These owners carry obligations that must remain visible to static analysis.
/// Channel endpoints must also remain visible to join/result/shutdown checks.
/// An already-erased callback could conceal the same owners in its captures.
pub fn erasure_barrier(source: &Ty) -> bool {
    let mut pending = vec![source.clone()];
    let mut seen = Vec::new();
    while let Some(ty) = pending.pop() {
        if seen.contains(&ty) {
            continue;
        }
        if matches!(
            ty,
            Ty::Executor | Ty::Submitter | Ty::Future(_) | Ty::BoxedCallable(..) | Ty::Channel(..)
        ) {
            return true;
        }
        crate::threading::contained(&ty, &mut pending);
        seen.push(ty);
    }
    false
}

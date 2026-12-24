//! Compilation-owned nominal definitions. Stored edges are weak; escaped handles
//! retain the table. Neither recursive declarations nor failed compilation leak
//! an Arc cycle, and looking up a definition never expands its children.
use crate::{op::Ty, record::ClassType, sum::EnumType};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, Weak};
use std::sync::{Mutex, OnceLock};

type Slot<T> = Arc<OnceLock<Arc<T>>>;

#[derive(Default)]
pub struct Types {
    classes: Mutex<Vec<Slot<ClassType>>>,
    enums: Mutex<Vec<Slot<EnumType>>>,
    facts: Mutex<crate::hash::HashMap<Arc<str>, crate::type_facts::Facts>>,
}

#[derive(Clone)]
pub struct NominalMeta {
    /// Shared: a type is cloned far more often than it is declared.
    pub name: Arc<str>,
    /// User-facing spelling, excluded from identity and type-table lookup.
    display_name: Option<Arc<str>>,
}

struct Entry<T> {
    meta: NominalMeta,
    link: Link<T>,
}

enum Link<T> {
    Local(Arc<T>),
    Stored(Arc<T>),
    Owned {
        owner: Arc<Types>,
        slot: Slot<T>,
        weak: OnceLock<Arc<Entry<T>>>,
    },
    Weak {
        owner: Weak<Types>,
        slot: Weak<OnceLock<Arc<T>>>,
    },
}

/// Compact `Arc`-backed handle (8 bytes) so cloning and dropping nominal types
/// performs a single atomic refcount update instead of one per string and link.
pub struct Nominal<T>(Arc<Entry<T>>);

impl<T> Deref for Nominal<T> {
    type Target = NominalMeta;

    #[inline]
    fn deref(&self) -> &NominalMeta {
        &self.0.meta
    }
}

pub trait Definition: Clone {
    fn name(&self) -> &str;
    fn weaken(&mut self);
    fn weaken_opt(&self) -> Option<Self>;
    fn cached_facts(&self) -> Option<crate::type_facts::Facts> {
        None
    }
    fn cache_facts(&self, _facts: crate::type_facts::Facts) {}
}

impl<T: Definition> Nominal<T> {
    pub fn new(value: T) -> Self {
        let name = Arc::from(value.name());
        Self(Arc::new(Entry {
            meta: NominalMeta {
                name,
                display_name: None,
            },
            link: Link::Local(Arc::new(value)),
        }))
    }
    pub fn with_display_name(mut self, name: String) -> Self {
        let display = (*name != *self.0.meta.name).then(|| Arc::from(name));
        if self.0.meta.display_name == display {
            return self;
        }
        if let Some(entry) = Arc::get_mut(&mut self.0) {
            entry.meta.display_name = display;
            if let Link::Owned { weak, .. } = &mut entry.link {
                weak.take();
            }
        } else {
            let link = match &self.0.link {
                Link::Local(t) => Link::Local(t.clone()),
                Link::Stored(t) => Link::Stored(t.clone()),
                Link::Owned { owner, slot, .. } => Link::Owned {
                    owner: owner.clone(),
                    slot: slot.clone(),
                    weak: OnceLock::new(),
                },
                Link::Weak { owner, slot } => Link::Weak {
                    owner: owner.clone(),
                    slot: slot.clone(),
                },
            };
            self.0 = Arc::new(Entry {
                meta: NominalMeta {
                    name: self.0.meta.name.clone(),
                    display_name: display,
                },
                link,
            });
        }
        self
    }
    pub fn display_name(&self) -> &str {
        self.0
            .meta
            .display_name
            .as_deref()
            .unwrap_or(&self.0.meta.name)
    }
    pub fn get(&self) -> Arc<T> {
        self.try_get()
            .expect("nominal definition must be finalized before use")
    }
    /// Builtin structural sums are complete local definitions, never table slots.
    pub fn local(&self) -> &T {
        match &self.0.link {
            Link::Local(t) | Link::Stored(t) => t,
            _ => panic!("expected a builtin structural definition"),
        }
    }
    pub fn try_get(&self) -> Option<Arc<T>> {
        match &self.0.link {
            Link::Local(t) | Link::Stored(t) => Some(t.clone()),
            Link::Owned { slot, .. } => slot.get().cloned(),
            Link::Weak { slot, .. } => slot.upgrade()?.get().cloned(),
        }
    }
    pub fn define(&self, mut value: T) {
        match &self.0.link {
            Link::Owned { owner, slot, .. } => {
                value.weaken();
                assert!(slot.set(Arc::new(value)).is_ok());
                owner.facts.lock().unwrap().clear();
            }
            Link::Weak { owner, slot } => {
                value.weaken();
                assert!(slot.upgrade().unwrap().set(Arc::new(value)).is_ok());
                if let Some(owner) = owner.upgrade() {
                    owner.facts.lock().unwrap().clear();
                }
            }
            Link::Local(_) | Link::Stored(_) => {
                panic!("only reserved nominal definitions can be finalized")
            }
        }
    }
    fn with_owner<R>(&self, f: impl FnOnce(&Types) -> R) -> Option<R> {
        match &self.0.link {
            Link::Owned { owner, .. } => Some(f(owner)),
            Link::Weak { owner, .. } => owner.upgrade().map(|owner| f(&owner)),
            Link::Local(_) | Link::Stored(_) => None,
        }
    }
    pub fn cached_facts(&self) -> Option<crate::type_facts::Facts> {
        if let Link::Local(t) | Link::Stored(t) = &self.0.link {
            return t.cached_facts();
        }
        self.with_owner(|owner| owner.facts.lock().unwrap().get(&*self.0.meta.name).copied())
            .flatten()
    }
    pub fn cache_facts(&self, facts: crate::type_facts::Facts) {
        if let Link::Local(t) | Link::Stored(t) = &self.0.link {
            t.cache_facts(facts);
            return;
        }
        self.with_owner(|owner| {
            owner
                .facts
                .lock()
                .unwrap()
                .insert(self.0.meta.name.clone(), facts);
        });
    }
    fn weaken_opt(&self) -> Option<Self> {
        match &self.0.link {
            Link::Owned { owner, slot, weak } => {
                let entry = weak.get_or_init(|| {
                    Arc::new(Entry {
                        meta: self.0.meta.clone(),
                        link: Link::Weak {
                            owner: Arc::downgrade(owner),
                            slot: Arc::downgrade(slot),
                        },
                    })
                });
                Some(Self(Arc::clone(entry)))
            }
            Link::Weak { .. } | Link::Stored(_) => None,
            Link::Local(value) => value.weaken_opt().map(|weakened| {
                Self(Arc::new(Entry {
                    meta: self.0.meta.clone(),
                    link: Link::Stored(Arc::new(weakened)),
                }))
            }),
        }
    }
    #[cfg(test)]
    fn weaken(&self) -> Self {
        self.weaken_opt()
            .unwrap_or_else(|| Self(Arc::clone(&self.0)))
    }
}
impl<T: Definition> Clone for Nominal<T> {
    #[inline]
    fn clone(&self) -> Self {
        match &self.0.link {
            Link::Local(_) | Link::Owned { .. } => Self(Arc::clone(&self.0)),
            // Cloning fields out of the table promotes all weak nominal edges.
            Link::Stored(t) => Self(Arc::new(Entry {
                meta: self.0.meta.clone(),
                link: Link::Local(Arc::new((**t).clone())),
            })),
            Link::Weak { owner, slot } => Self(Arc::new(Entry {
                meta: self.0.meta.clone(),
                link: Link::Owned {
                    owner: owner.upgrade().expect("live type table"),
                    slot: slot.upgrade().expect("live type table"),
                    weak: OnceLock::new(),
                },
            })),
        }
    }
}
impl<T> fmt::Debug for Nominal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.meta.name)
    }
}
impl<T> PartialEq for Nominal<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.meta.name == other.0.meta.name
    }
}
impl<T> Eq for Nominal<T> {}
impl<T> Hash for Nominal<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.meta.name.hash(h);
    }
}
impl Types {
    pub fn class(self: &Arc<Self>, name: &str) -> Nominal<ClassType> {
        let slot = Arc::new(OnceLock::new());
        let value = Nominal(Arc::new(Entry {
            meta: NominalMeta {
                name: name.into(),
                display_name: None,
            },
            link: Link::Owned {
                owner: self.clone(),
                slot: slot.clone(),
                weak: OnceLock::new(),
            },
        }));
        self.classes.lock().unwrap().push(slot);
        value
    }
    pub fn enumeration(self: &Arc<Self>, name: &str) -> Nominal<EnumType> {
        let slot = Arc::new(OnceLock::new());
        let value = Nominal(Arc::new(Entry {
            meta: NominalMeta {
                name: name.into(),
                display_name: None,
            },
            link: Link::Owned {
                owner: self.clone(),
                slot: slot.clone(),
                weak: OnceLock::new(),
            },
        }));
        self.enums.lock().unwrap().push(slot);
        value
    }
}
impl Definition for ClassType {
    fn name(&self) -> &str {
        &self.name
    }
    fn weaken(&mut self) {
        for (_, t) in &mut self.fields {
            if let Some(weakened) = t.weaken_opt() {
                *t = weakened;
            }
        }
    }
    fn weaken_opt(&self) -> Option<Self> {
        let (index, first) = self.fields.iter().enumerate().find_map(|(i, (_, t))| {
            t.weaken_opt()
                .map(|w| (i, Some(w)))
                .or_else(|| t.has_weak().then_some((i, None)))
        })?;
        let mut cloned = self.clone();
        cloned.fields[index].1 = first.unwrap_or_else(|| cloned.fields[index].1.weaken());
        for (_, t) in &mut cloned.fields[index + 1..] {
            if let Some(w) = t.weaken_opt() {
                *t = w;
            }
        }
        Some(cloned)
    }
}
impl Definition for EnumType {
    fn name(&self) -> &str {
        &self.name
    }
    fn weaken(&mut self) {
        for v in &mut self.variants {
            for t in &mut v.fields {
                if let Some(weakened) = t.weaken_opt() {
                    *t = weakened;
                }
            }
        }
    }
    fn weaken_opt(&self) -> Option<Self> {
        let (vi, fi, first) = self.variants.iter().enumerate().find_map(|(vi, v)| {
            v.fields.iter().enumerate().find_map(|(fi, t)| {
                t.weaken_opt()
                    .map(|w| (vi, fi, Some(w)))
                    .or_else(|| t.has_weak().then_some((vi, fi, None)))
            })
        })?;
        let mut cloned = self.clone();
        cloned.variants[vi].fields[fi] =
            first.unwrap_or_else(|| cloned.variants[vi].fields[fi].weaken());
        for t in &mut cloned.variants[vi].fields[fi + 1..] {
            if let Some(w) = t.weaken_opt() {
                *t = w;
            }
        }
        for v in &mut cloned.variants[vi + 1..] {
            for t in &mut v.fields {
                if let Some(w) = t.weaken_opt() {
                    *t = w;
                }
            }
        }
        Some(cloned)
    }
    fn cached_facts(&self) -> Option<crate::type_facts::Facts> {
        self.facts.get().copied()
    }
    fn cache_facts(&self, facts: crate::type_facts::Facts) {
        let _ = self.facts.set(facts);
    }
}

/// Refcounted child type that caches whether its subtree contains any weakened
/// nominal handles, so cloning strong types never walks their children.
struct TyNode {
    ty: Ty,
    has_weak: bool,
}

pub struct TyArc(Arc<TyNode>);

impl TyArc {
    #[inline]
    pub fn new(ty: Ty) -> Self {
        let has_weak = ty.has_weak();
        Self(Arc::new(TyNode { ty, has_weak }))
    }

    #[inline]
    pub(crate) fn has_weak(&self) -> bool {
        self.0.has_weak
    }

    #[inline]
    pub fn ptr_eq(this: &Self, other: &Self) -> bool {
        Arc::ptr_eq(&this.0, &other.0)
    }

    #[inline]
    fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    fn weaken_opt(&self) -> Option<Self> {
        self.0.ty.weaken_opt().map(Self::new)
    }
}

impl Clone for TyArc {
    #[inline]
    fn clone(&self) -> Self {
        if !self.0.has_weak {
            return Self(Arc::clone(&self.0));
        }
        Self::new(self.0.ty.clone())
    }
}

impl Deref for TyArc {
    type Target = Ty;

    #[inline]
    fn deref(&self) -> &Ty {
        &self.0.ty
    }
}

impl AsRef<Ty> for TyArc {
    #[inline]
    fn as_ref(&self) -> &Ty {
        &self.0.ty
    }
}

impl From<Ty> for TyArc {
    #[inline]
    fn from(ty: Ty) -> Self {
        Self::new(ty)
    }
}

impl fmt::Debug for TyArc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.ty.fmt(f)
    }
}

impl fmt::Display for TyArc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.ty.fmt(f)
    }
}

impl PartialEq for TyArc {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.ty == other.0.ty
    }
}

impl Eq for TyArc {}

impl Hash for TyArc {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.ty.hash(state);
    }
}

impl Ty {
    #[inline]
    pub fn arc(self) -> TyArc {
        TyArc::new(self)
    }

    /// O(1) check for whether this type or any structural child holds a
    /// weakened (`Weak` or `Stored`) nominal handle.
    #[inline]
    pub(crate) fn has_weak(&self) -> bool {
        match self {
            Self::Class(t) => matches!(t.0.link, Link::Weak { .. } | Link::Stored(_)),
            Self::Enum(t) => matches!(t.0.link, Link::Weak { .. } | Link::Stored(_)),
            Self::Iter(t, _)
            | Self::Atomic(t)
            | Self::Range(t)
            | Self::List(t)
            | Self::Array(t, _)
            | Self::Slots(t, _)
            | Self::Clist(t)
            | Self::Set(t)
            | Self::KeyView(t)
            | Self::DictView(t, _)
            | Self::View(t, _)
            | Self::Box(t)
            | Self::Shared(t)
            | Self::Future(t)
            | Self::Channel(t, _)
            | Self::Ref(t, _) => t.has_weak(),
            Self::Dict(k, v) => k.has_weak() || v.has_weak(),
            Self::Callable(sig) | Self::BoxedCallable(sig, _) => sig.has_weak(),
            Self::BoxedProtocol(p) => p.has_weak(),
            _ => false,
        }
    }

    #[inline]
    fn clone_sig(sig: &Arc<crate::op::CallableSig>) -> Arc<crate::op::CallableSig> {
        if !sig.has_weak() {
            return Arc::clone(sig);
        }
        Arc::new((**sig).clone())
    }

    #[inline]
    fn clone_protocol(proto: &Arc<crate::boxed::ProtocolType>) -> Arc<crate::boxed::ProtocolType> {
        if !proto.has_weak() {
            return Arc::clone(proto);
        }
        Arc::new((**proto).clone())
    }

    fn share_sig(sig: &crate::op::CallableSig) -> crate::op::CallableSig {
        crate::op::CallableSig::new(
            sig.inputs.iter().map(Self::share).collect(),
            sig.output.as_ref().map(Self::share),
        )
    }

    fn share_method(method: &crate::boxed::ProtocolMethod) -> crate::boxed::ProtocolMethod {
        crate::boxed::ProtocolMethod {
            name: method.name.clone(),
            mutable: method.mutable,
            signature: Self::share_sig(&method.signature),
        }
    }

    /// Shallow copy that preserves weak handles without promoting them.
    fn share(&self) -> Self {
        if !self.has_weak() {
            return self.clone();
        }
        match self {
            Self::Class(t) => Self::Class(Nominal(Arc::clone(&t.0))),
            Self::Enum(t) => Self::Enum(Nominal(Arc::clone(&t.0))),
            Self::Iter(t, id) => Self::Iter(t.share(), *id),
            Self::Atomic(t) => Self::Atomic(t.share()),
            Self::Range(t) => Self::Range(t.share()),
            Self::List(t) => Self::List(t.share()),
            Self::Array(t, n) => Self::Array(t.share(), *n),
            Self::Slots(t, n) => Self::Slots(t.share(), *n),
            Self::Clist(t) => Self::Clist(t.share()),
            Self::Set(t) => Self::Set(t.share()),
            Self::KeyView(t) => Self::KeyView(t.share()),
            Self::DictView(t, values) => Self::DictView(t.share(), *values),
            Self::View(t, mutable) => Self::View(t.share(), *mutable),
            Self::Box(t) => Self::Box(t.share()),
            Self::Shared(t) => Self::Shared(t.share()),
            Self::Future(t) => Self::Future(t.share()),
            Self::Channel(t, sender) => Self::Channel(t.share(), *sender),
            Self::Ref(t, mutable) => Self::Ref(t.share(), *mutable),
            Self::Dict(k, v) => Self::Dict(k.share(), v.share()),
            Self::Callable(sig) => Self::Callable(Arc::clone(sig)),
            Self::BoxedCallable(sig, mode) => Self::BoxedCallable(Arc::clone(sig), *mode),
            Self::BoxedProtocol(p) => Self::BoxedProtocol(Arc::clone(p)),
            _ => self.clone(),
        }
    }

    fn weaken_sig(sig: &crate::op::CallableSig) -> Option<crate::op::CallableSig> {
        let first = sig
            .inputs
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.weaken_opt().map(|w| (i, w)));
        let output = sig.output.as_ref().and_then(Self::weaken_opt);
        if first.is_none() && output.is_none() {
            return None;
        }
        let inputs = match first {
            Some((i, weakened)) => {
                let mut inputs = Vec::with_capacity(sig.inputs.len());
                inputs.extend(sig.inputs[..i].iter().map(Self::share));
                inputs.push(weakened);
                inputs.extend(sig.inputs[i + 1..].iter().map(Self::weaken));
                inputs
            }
            None => sig.inputs.iter().map(Self::share).collect(),
        };
        Some(crate::op::CallableSig::new(
            inputs,
            output.or_else(|| sig.output.as_ref().map(Self::share)),
        ))
    }

    fn weaken_protocol(proto: &crate::boxed::ProtocolType) -> Option<crate::boxed::ProtocolType> {
        let arg_first = proto
            .arguments
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.weaken_opt().map(|w| (i, w)));
        let method_first = proto
            .methods
            .iter()
            .enumerate()
            .find_map(|(i, m)| Self::weaken_sig(&m.signature).map(|s| (i, s)));
        if arg_first.is_none() && method_first.is_none() {
            return None;
        }
        let arguments = match arg_first {
            Some((i, weakened)) => {
                let mut arguments = Vec::with_capacity(proto.arguments.len());
                arguments.extend(proto.arguments[..i].iter().map(Self::share));
                arguments.push(weakened);
                arguments.extend(proto.arguments[i + 1..].iter().map(Self::weaken));
                arguments
            }
            None => proto.arguments.iter().map(Self::share).collect(),
        };
        let methods = match method_first {
            Some((i, weakened)) => {
                let mut methods = Vec::with_capacity(proto.methods.len());
                methods.extend(proto.methods[..i].iter().map(Self::share_method));
                methods.push(crate::boxed::ProtocolMethod {
                    name: proto.methods[i].name.clone(),
                    mutable: proto.methods[i].mutable,
                    signature: weakened,
                });
                methods.extend(proto.methods[i + 1..].iter().map(|m| {
                    crate::boxed::ProtocolMethod {
                        name: m.name.clone(),
                        mutable: m.mutable,
                        signature: Self::weaken_sig(&m.signature)
                            .unwrap_or_else(|| Self::share_sig(&m.signature)),
                    }
                }));
                methods
            }
            None => proto.methods.iter().map(Self::share_method).collect(),
        };
        Some(crate::boxed::ProtocolType::new(
            proto.name.clone(),
            arguments,
            methods,
        ))
    }

    fn weaken(&self) -> Self {
        self.weaken_opt().unwrap_or_else(|| self.share())
    }

    /// Single-pass weakening: returns `Some` only when a descendant converted
    /// a table-owned handle to weak, sharing every untouched subtree.
    fn weaken_opt(&self) -> Option<Self> {
        match self {
            Self::Class(t) => t.weaken_opt().map(Self::Class),
            Self::Enum(t) => t.weaken_opt().map(Self::Enum),
            Self::Iter(t, id) => t.weaken_opt().map(|t| Self::Iter(t, *id)),
            Self::Atomic(t) => t.weaken_opt().map(Self::Atomic),
            Self::Range(t) => t.weaken_opt().map(Self::Range),
            Self::List(t) => t.weaken_opt().map(Self::List),
            Self::Array(t, n) => t.weaken_opt().map(|t| Self::Array(t, *n)),
            Self::Slots(t, n) => t.weaken_opt().map(|t| Self::Slots(t, *n)),
            Self::Clist(t) => t.weaken_opt().map(Self::Clist),
            Self::KeyView(t) => t.weaken_opt().map(Self::KeyView),
            Self::DictView(t, values) => t.weaken_opt().map(|t| Self::DictView(t, *values)),
            Self::View(t, mutable) => t.weaken_opt().map(|t| Self::View(t, *mutable)),
            Self::Channel(t, sender) => t.weaken_opt().map(|t| Self::Channel(t, *sender)),
            Self::Future(t) => t.weaken_opt().map(Self::Future),
            Self::Set(t) => t.weaken_opt().map(Self::Set),
            Self::Box(t) => t.weaken_opt().map(Self::Box),
            Self::Shared(t) => t.weaken_opt().map(Self::Shared),
            Self::Ref(t, m) => t.weaken_opt().map(|t| Self::Ref(t, *m)),
            Self::Dict(k, v) => match (k.weaken_opt(), v.weaken_opt()) {
                (None, None) => None,
                (wk, wv) => Some(Self::Dict(
                    wk.unwrap_or_else(|| k.share()),
                    wv.unwrap_or_else(|| v.share()),
                )),
            },
            Self::Callable(t) => Self::weaken_sig(t).map(|s| Self::Callable(Arc::new(s))),
            Self::BoxedCallable(t, mode) => {
                Self::weaken_sig(t).map(|s| Self::BoxedCallable(Arc::new(s), *mode))
            }
            Self::BoxedProtocol(p) => {
                Self::weaken_protocol(p).map(|p| Self::BoxedProtocol(Arc::new(p)))
            }
            _ => None,
        }
    }
}

impl Clone for Ty {
    fn clone(&self) -> Self {
        match self {
            Self::Dimension(d) => Self::Dimension(d.clone()),
            Self::Iter(t, id) => Self::Iter(t.clone(), *id),
            Self::Task(t) => Self::Task(t.clone()),
            Self::Channel(t, sender) => Self::Channel(t.clone(), *sender),
            Self::Future(t) => Self::Future(t.clone()),
            Self::Atomic(t) => Self::Atomic(t.clone()),
            Self::Class(t) => Self::Class(t.clone()),
            Self::Enum(t) => Self::Enum(t.clone()),
            Self::List(t) => Self::List(t.clone()),
            Self::Array(t, n) => Self::Array(t.clone(), *n),
            Self::Slots(t, n) => Self::Slots(t.clone(), *n),
            Self::Clist(t) => Self::Clist(t.clone()),
            Self::Set(t) => Self::Set(t.clone()),
            Self::KeyView(t) => Self::KeyView(t.clone()),
            Self::DictView(t, values) => Self::DictView(t.clone(), *values),
            Self::View(t, mutable) => Self::View(t.clone(), *mutable),
            Self::Dict(k, v) => Self::Dict(k.clone(), v.clone()),
            Self::Box(t) => Self::Box(t.clone()),
            Self::Shared(t) => Self::Shared(t.clone()),
            Self::Ref(t, m) => Self::Ref(t.clone(), *m),
            Self::Callable(t) => Self::Callable(Self::clone_sig(t)),
            Self::BoxedCallable(t, mode) => Self::BoxedCallable(Self::clone_sig(t), *mode),
            Self::BoxedProtocol(t) => Self::BoxedProtocol(Self::clone_protocol(t)),
            Self::Closure(t) => Self::Closure(t.clone()),
            Self::Generator(t) => Self::Generator(t.clone()),
            Self::Range(t) => Self::Range(t.clone()),
            Self::ForeignPtr(t, threads) => Self::ForeignPtr(t.clone(), *threads),
            Self::I8 => Self::I8,
            Self::I16 => Self::I16,
            Self::I32 => Self::I32,
            Self::I64 => Self::I64,
            Self::U8 => Self::U8,
            Self::U16 => Self::U16,
            Self::U32 => Self::U32,
            Self::U64 => Self::U64,
            Self::F32 => Self::F32,
            Self::F64 => Self::F64,
            Self::Unit => Self::Unit,
            Self::Str => Self::Str,
            Self::Text => Self::Text,
            Self::ByteStr => Self::ByteStr,
            Self::File => Self::File,
            Self::Bool => Self::Bool,
            Self::Executor => Self::Executor,
            Self::Submitter => Self::Submitter,
            Self::CancellationToken => Self::CancellationToken,
            Self::FsReadDir => Self::FsReadDir,
            Self::FsDirEntry => Self::FsDirEntry,
            Self::FsMetadata => Self::FsMetadata,
            Self::ByteStorage => Self::ByteStorage,
            Self::SqliteHandle => Self::SqliteHandle,
        }
    }
}

#[cfg(test)]
mod clone_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_fields_can_escape_but_tables_do_not_leak() {
        let owner = Arc::new(Types::default());
        let witness = Arc::downgrade(&owner);
        let node = owner.class("Node");
        node.define(ClassType {
            name: "Node".into(),
            fields: vec![(
                "children".into(),
                Ty::List(Ty::arc(crate::sum::option(Ty::Class(node.clone())))),
            )],
            destructor: None,
            fallible_init: false,
            copy: false,
            forwards_operators: false,
            storage: false,
            redacted: false,
            no_equality: false,
            compare: None,
            quantity: None,
            bounds: None,
            bytes: std::sync::OnceLock::new(),
            managed: std::sync::OnceLock::new(),
        });
        let field = node.get().fields[0].1.clone();
        drop(node);
        drop(owner);
        assert!(witness.upgrade().is_some());
        assert!(field.recursive_data());
        assert_eq!(format!("{field:?}"), "List(Enum(Option[Node]))");
        drop(field);
        assert!(
            witness.upgrade().is_none(),
            "recursive definitions must not own one another"
        );
    }

    #[test]
    fn boxed_recursive_fields_do_not_leak_tables() {
        let owner = Arc::new(Types::default());
        let witness = Arc::downgrade(&owner);
        let node = owner.class("Node");
        node.define(ClassType {
            name: "Node".into(),
            fields: vec![(
                "next".into(),
                crate::sum::option(Ty::Box(Ty::arc(Ty::Class(node.clone())))),
            )],
            destructor: None,
            fallible_init: false,
            copy: false,
            forwards_operators: false,
            storage: false,
            redacted: false,
            no_equality: false,
            compare: None,
            quantity: None,
            bounds: None,
            bytes: std::sync::OnceLock::new(),
            managed: std::sync::OnceLock::new(),
        });
        let field = node.get().fields[0].1.clone();
        drop(node);
        drop(owner);
        assert!(field.recursive_data());
        assert!(!field.facts().infinite);
        drop(field);
        assert!(witness.upgrade().is_none());
    }

    #[test]
    fn partially_resolved_tables_are_freed_after_a_diagnostic() {
        let owner = Arc::new(Types::default());
        let witness = Arc::downgrade(&owner);
        let a = owner.class("A");
        let b = owner.class("B");
        a.define(ClassType {
            name: "A".into(),
            fields: vec![("b".into(), Ty::Class(b.clone()))],
            destructor: None,
            fallible_init: false,
            copy: false,
            forwards_operators: false,
            storage: false,
            redacted: false,
            no_equality: false,
            compare: None,
            quantity: None,
            bounds: None,
            bytes: std::sync::OnceLock::new(),
            managed: std::sync::OnceLock::new(),
        });
        assert!(!Ty::Class(a.clone()).facts().complete);
        drop(a);
        drop(b);
        drop(owner);
        assert!(witness.upgrade().is_none());
    }
}

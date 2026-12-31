//! Where an actor type holds a value it must not, for the two checks that
//! reject one: `Ty::actor_barrier` and `ParallelActor::check_transfer`.
use crate::nominal::Nominal;
use crate::op::Ty;
use crate::sum::EnumType;

/// What to store instead of a type that an actor node cannot hold.
pub(crate) const NODE_ADVICE: &str = "store plain values, `str` or `Bytes`, and keep shared state in one actor that others reach by message";

/// A type found inside another, and the field or variant that declares it.
#[derive(Clone)]
pub(crate) struct Held {
    pub ty: Ty,
    place: Option<String>,
    /// The library class at `place` whose private fields hold `ty`. A
    /// program can replace that class, not what is inside it.
    library: Option<Ty>,
}

impl Held {
    pub fn root(ty: Ty) -> Self {
        Self {
            ty,
            place: None,
            library: None,
        }
    }
    /// A type held by `self.ty` without a name of its own.
    pub fn item(&self, ty: &Ty) -> Self {
        Self {
            ty: ty.clone(),
            ..self.clone()
        }
    }
    /// A field of the class `self.ty`.
    pub fn field(&self, name: &str, ty: &Ty) -> Self {
        // A generic library class at the root, such as an HTTP connection,
        // is not the program's choice: name its field.
        let library = matches!(&self.ty, Ty::Class(class) if class.name.starts_with("std.")
            && (self.place.is_some() || !class.name.contains('[')));
        if library {
            return Self {
                library: self.library.clone().or_else(|| Some(self.ty.clone())),
                ..self.item(ty)
            };
        }
        Self {
            ty: ty.clone(),
            place: Some(format!("field `{name}` of `{}`", self.ty)),
            library: None,
        }
    }
    /// The payloads of `class`, which is `self.ty`. `Option`, `Result`,
    /// tuples and unions are named by the field that holds them.
    pub fn payloads(&self, class: &Nominal<EnumType>) -> Vec<Self> {
        let structural = class.is_option()
            || class.is_result()
            || class.tuple()
            || class.anonymous()
            || self.place.is_some() && class.name.starts_with("std.");
        let mut held = vec![];
        for variant in &class.get().variants {
            for ty in &variant.fields {
                held.push(if structural {
                    self.item(ty)
                } else {
                    Self {
                        ty: ty.clone(),
                        place: Some(format!("variant `{}` of `{}`", variant.name, self.ty)),
                        library: None,
                    }
                });
            }
        }
        held
    }
}

/// The offending type, then its place in parentheses.
impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "`{}`", self.library.as_ref().unwrap_or(&self.ty))?;
        match &self.place {
            Some(place) => write!(f, " ({place})"),
            None => Ok(()),
        }
    }
}

//! Immutable native type metadata. No runtime parsing or metadata allocation.
use super::*;

mod finite;

fn blob(module: &mut ObjectModule, bytes: Vec<u8>, links: &[(usize, DataId)]) -> Result<DataId> {
    let id = module.declare_anonymous_data(false, false)?;
    define(module, id, bytes, links, &[])?;
    Ok(id)
}
/// `functions` are adapter addresses by byte offset: a class's `__del__` at
/// the descriptor's byte 56, formatting adapters at 88 and 96, and a box
/// type's destroy entry at 128.
fn define(
    module: &mut ObjectModule,
    id: DataId,
    bytes: Vec<u8>,
    links: &[(usize, DataId)],
    functions: &[(u32, FuncId)],
) -> Result<()> {
    let mut data = DataDescription::new();
    data.set_align(8);
    data.define(bytes.into_boxed_slice());
    for &(offset, target) in links {
        let reference = module.declare_data_in_data(target, &mut data);
        data.write_data_addr(offset as u32, reference, 0);
    }
    for &(offset, function) in functions {
        let reference = module.declare_func_in_data(function, &mut data);
        data.write_function_addr(offset, reference);
    }
    module.define_data(id, &data)?;
    Ok(())
}
/// The class record facts at descriptor byte 72, mirroring
/// `plenty_runtime::aggregates::Plan`: the strings' word offsets, whether
/// they are all the record owns, whether its bytes move without repair,
/// and whether the destructor is the only cleanup.
fn plan(module: &mut ObjectModule, ty: &Ty, class: &crate::record::ClassType) -> Result<DataId> {
    let mut strings = Vec::new();
    let only_strings = string_words(class, 0, &mut strings);
    let mut offsets: Vec<u8> = strings.iter().flat_map(|w| w.to_ne_bytes()).collect();
    let len = strings.len();
    // An empty slice still needs a non-null, aligned address.
    offsets.resize(offsets.len().max(4), 0);
    let mut bytes = vec![0; 40];
    word(&mut bytes, 8, len);
    bytes[16] = u8::from(only_strings);
    bytes[17] = u8::from(ty.flat_record());
    // A destructor makes the class managed even when its fields are not.
    // Keep this separate from only_strings, which can skip whole list rows.
    bytes[19] = u8::from(
        class.destructor.is_some() && class.fields.iter().all(|(_, field)| !field.managed()),
    );
    let offsets = blob(module, offsets, &[])?;
    blob(module, bytes, &[(0, offsets)])
}
/// Byte count for an enum alternative whose active payload can move unchanged.
fn variant_copy_size(fields: &[Ty]) -> i64 {
    match fields {
        [] => 0,
        [field] if !field.has_inline_storage() => 0,
        [field] => match &*field.newtype_base() {
            Ty::Enum(_) => -2, // The inner discriminant selects its own size.
            field @ Ty::Class(_) if field.flat_record() => field.payload_bytes() as i64,
            Ty::Range(_) => 32,
            _ => -1,
        },
        fields
            if fields
                .iter()
                .all(|f| !f.has_inline_storage() || f.flat_field() && f.flat_record()) =>
        {
            fields.iter().map(|f| f.field_bytes() as i64).sum()
        }
        _ => -1,
    }
}

/// Collect the word offsets of the strings in `class`'s record, starting at
/// word `base`, through flat class fields. Returns whether they are all it
/// owns: no `__del__` at any depth and no other field needing cleanup.
fn string_words(class: &crate::record::ClassType, base: usize, out: &mut Vec<u32>) -> bool {
    if class.destructor.is_some() {
        return false;
    }
    let mut only = true;
    for (offset, field) in class.field_layout() {
        let at = base + offset / 16;
        match &*field.newtype_base() {
            Ty::Str => out.push(at as u32),
            Ty::Class(nested) if field.flat_field() => {
                only &= string_words(&nested.get(), at, out);
            }
            _ => only &= !field.managed(),
        }
    }
    only
}
fn word(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 8].copy_from_slice(&(value as u64).to_ne_bytes());
}
pub(super) fn declare(module: &mut ObjectModule, runtime: &Runtime, ty: &Ty) -> Result<DataId> {
    let mut pending = Vec::new();
    let root = reserve(module, runtime, ty, &mut pending)?;
    while let Some(ty) = pending.pop() {
        define_type(module, runtime, &ty, &mut pending)?;
    }
    Ok(root)
}

fn reserve(
    module: &mut ObjectModule,
    runtime: &Runtime,
    ty: &Ty,
    pending: &mut Vec<Ty>,
) -> Result<DataId> {
    if let Some(id) = runtime.type_data.lock().unwrap().get(ty) {
        return Ok(*id);
    }
    let id = module.declare_anonymous_data(false, false)?;
    runtime.type_data.lock().unwrap().insert(ty.clone(), id);
    pending.push(ty.clone());
    Ok(id)
}

fn define_type(
    module: &mut ObjectModule,
    runtime: &Runtime,
    ty: &Ty,
    pending: &mut Vec<Ty>,
) -> Result<()> {
    let id = runtime.type_data.lock().unwrap()[ty];
    // Mirrors plenty_runtime::aggregates::{Type, Variant} on the 64-bit host.
    let mut bytes = vec![0; 160];
    let finite = finite::emit(module, ty)?;
    // The formatting adapters belong to the type as written: a newtype's
    // methods are its own, not its field's.
    use crate::collection::HookMode::*;
    let formats: Vec<(u32, FuncId)> = [(88, Debug), (96, Display), (144, SelectedDebug)]
        .into_iter()
        .filter_map(|(offset, mode)| {
            let hook = runtime.format_hooks.get(&(ty.clone(), mode))?;
            Some((offset, *hook))
        })
        .collect();
    // The order also belongs to the type as written. A newtype without one
    // compares as its field does.
    let mut ordered = Some(ty.clone());
    let compare = loop {
        let Some(candidate) = ordered else {
            break None;
        };
        if let Some(hook) = candidate.compare_hook() {
            bytes[84] = u8::from(candidate.replaces_equality());
            // Absent only when no live body compares or constructs the type.
            break runtime.type_hooks.get(&hook).copied();
        }
        ordered = candidate.newtype_field();
    };
    // Taken before a newtype is replaced by its field: a redacted wrapper
    // formats as `Name(@redacted)`, and a plain wrapper over a redacted type
    // reaches the field's own descriptor through the wrapper link.
    bytes[80] = u8::from(match ty {
        Ty::Class(t) => t.get().redacted,
        Ty::Enum(t) => t.get().redacted,
        _ => false,
    });
    // A newtype class has its field's values, so the runtime gets the
    // field's layout under the class's name; the wrapper link at byte 64
    // names the field for formatting and the columnar-list schema.
    // `NonZero[T]` is described, and so formatted, as plain `T`.
    let integer;
    let ty = match ty.domain_element() {
        Some(element) => {
            integer = element;
            &integer
        }
        None => ty,
    };
    let newtype = match ty {
        Ty::Class(t) => t.get().newtype_field().map(|field| (t, field.clone())),
        _ => None,
    };
    // A `@storage` class (`Bytes`, `FixedList`, `FixedDict`) prints as its
    // storage, such as a byte literal, list or dictionary, rather than
    // exposing private fields (issue #596).
    bytes[81] = u8::from(matches!(ty, Ty::Class(class) if class.get().storage));
    // Taken before the newtype replacement too: `StaticBytes` wraps its store.
    bytes[83] = match ty {
        Ty::Class(class) => keyed_code(&class.name),
        _ => 0,
    };
    let base;
    let (display_name, ty) = match &newtype {
        Some((class, _)) => {
            base = ty.newtype_base().into_owned();
            (Some(class.display_name()), &base)
        }
        None => (None, ty),
    };
    // Atomics have their element's layout but stay affine, so the runtime
    // never copies one. The frontend keeps them out of every concurrent or
    // copying runtime operation; unborrowed atomics still move through pop,
    // append, and insert.
    let affine = ty.affine();
    let ty = match ty {
        Ty::Atomic(t) => &**t,
        _ => ty,
    };
    // The descriptor keeps Decimal's normal record layout. Hash and key
    // comparisons use its numeric value while storage retains the source scale.
    bytes[82] = u8::from(matches!(
        ty, Ty::Class(class) if class.name.as_ref() == crate::record::DECIMAL_CLASS
    ));
    bytes[0] = kind_code(ty);
    bytes[1] = u8::from(affine);
    bytes[2] = u8::from(ty.facts().reflexive);
    bytes[85] = u8::from(!ty.managed());
    bytes[3] = u8::from(ty.has_inline_range());
    bytes[4..8].copy_from_slice(&(ty.inline_bytes() as u32).to_ne_bytes());
    let mut links = Vec::new();
    if let Some(finite) = finite {
        links.push((120, finite));
    }
    if let Some((class, _)) = &newtype
        && let Some(dimension) = &class.get().quantity
    {
        let symbol = dimension.symbol();
        word(&mut bytes, 112, symbol.len());
        // Even a dimensionless quantity needs a non-null Some("") pointer.
        let data = if symbol.is_empty() {
            vec![0]
        } else {
            symbol.into_bytes()
        };
        links.push((104, blob(module, data, &[])?));
    }
    match ty {
        Ty::Array(t, n) => {
            links.push((8, reserve(module, runtime, t, pending)?));
            let mut layout = vec![0; 24];
            word(&mut layout, 0, *n);
            word(&mut layout, 8, t.array_stride());
            links.push((136, blob(module, layout, &[])?));
        }
        // An array descriptor whose rows follow a live count, laid out as a
        // list's (`ArrayLayout::rows` in the runtime).
        Ty::Slots(t, n) => {
            links.push((8, reserve(module, runtime, t, pending)?));
            let mut layout = vec![0; 24];
            word(&mut layout, 0, *n);
            word(&mut layout, 8, t.row_bytes());
            word(&mut layout, 16, 1);
            links.push((136, blob(module, layout, &[])?));
        }
        // The streaming join runtime must distinguish a yielded text
        // handle from a reference to the caller's handle.
        Ty::Generator(g) if matches!(&g.element, Ty::Ref(t, false) if **t == Ty::Str) => {
            links.push((8, reserve(module, runtime, &g.element, pending)?));
        }
        Ty::View(t, _) if **t == Ty::Text => {}
        Ty::List(t)
        | Ty::Clist(t)
        | Ty::Set(t)
        | Ty::Range(t)
        | Ty::Channel(t, _)
        | Ty::Future(t)
        | Ty::Box(t)
        | Ty::Shared(t)
        | Ty::Ref(t, _)
        | Ty::View(t, _) => links.push((8, reserve(module, runtime, t, pending)?)),
        Ty::Dict(k, v) => {
            links.push((8, reserve(module, runtime, k, pending)?));
            links.push((16, reserve(module, runtime, v, pending)?));
        }
        _ => {}
    }
    let enum_definition = if let Ty::Enum(t) = ty {
        Some(t.get())
    } else {
        None
    };
    if let Some(definition) = &enum_definition
        && ty.has_inline_storage()
    {
        let sizes: Vec<u8> = definition
            .variants
            .iter()
            .flat_map(|v| variant_copy_size(&v.fields).to_ne_bytes())
            .collect();
        let actions = blob(module, sizes, &[])?;
        let mut layout = vec![0; 40];
        // A sum occupies at least one tag bit, even for one variant.
        layout[18] = definition.variants.len().next_power_of_two().ilog2().max(1) as u8;
        word(&mut layout, 32, definition.variants.len());
        // The class string-offset slice is empty, with a non-null aligned base.
        links.push((72, blob(module, layout, &[(0, actions), (24, actions)])?));
    }
    let class_definition = if let Ty::Class(t) = ty {
        Some(t.get())
    } else {
        None
    };
    let (name, variants): (&str, Vec<(&str, Vec<&Ty>)>) = match ty {
        Ty::Closure(t) => (
            &t.name,
            vec![("captures", t.captures.iter().map(|(_, t)| t).collect())],
        ),
        Ty::Enum(t) => (
            t.display_name(),
            enum_definition
                .as_ref()
                .unwrap()
                .variants
                .iter()
                // Anonymous alternatives have no source constructor: the runtime
                // renders their sole payload without an invented wrapper.
                .map(|v| {
                    (
                        if t.anonymous() { "" } else { v.name.as_str() },
                        v.fields.iter().collect(),
                    )
                })
                .collect(),
        ),
        Ty::Class(t) => (
            t.display_name(),
            class_definition
                .as_ref()
                .unwrap()
                .fields
                .iter()
                .map(|(n, t)| (n.as_str(), vec![t]))
                .collect(),
        ),
        _ => ("", Vec::new()),
    };
    let name = display_name.unwrap_or(name);
    if let Some((class, field)) = &newtype {
        let field_name = class.get().fields[0].0.clone();
        let mut entry = vec![0; 32];
        word(&mut entry, 8, field_name.len());
        word(&mut entry, 24, 1);
        let field_link = reserve(module, runtime, field, pending)?;
        let entry_links = [
            (0, blob(module, field_name.into_bytes(), &[])?),
            (16, blob(module, vec![0; 8], &[(0, field_link)])?),
        ];
        links.push((64, blob(module, entry, &entry_links)?));
    }
    links.push((24, blob(module, name.as_bytes().to_vec(), &[])?));
    word(&mut bytes, 32, name.len());
    let mut entries = vec![0; variants.len() * 32];
    let mut variant_links = Vec::new();
    for (i, (name, fields)) in variants.iter().enumerate() {
        variant_links.push((i * 32, blob(module, name.as_bytes().to_vec(), &[])?));
        word(&mut entries, i * 32 + 8, name.len());
        let mut field_links = Vec::new();
        for (j, ty) in fields.iter().enumerate() {
            field_links.push((j * 8, reserve(module, runtime, ty, pending)?));
        }
        variant_links.push((
            i * 32 + 16,
            blob(module, vec![0; fields.len() * 8], &field_links)?,
        ));
        word(&mut entries, i * 32 + 24, fields.len());
    }
    links.push((40, blob(module, entries, &variant_links)?));
    word(&mut bytes, 48, variants.len());
    if let Ty::Class(class) = ty
        && ty.has_inline_storage()
    {
        links.push((72, plan(module, ty, &class.get())?));
    }
    let hook = class_definition
        .as_ref()
        .and_then(|t| t.destructor.as_ref())
        // Absent only when no live body arms the class (`reachability`), so
        // no instance can reach the hook.
        .and_then(|name| runtime.type_hooks.get(name).copied());
    // A box's slot is released by compiled code when its content allows
    // (`box_release`); the runtime finds that function at the same offset.
    let hook = hook.or_else(|| match ty {
        Ty::Box(content) => runtime.box_releasers.get(&**content).copied(),
        _ => None,
    });
    let mut functions: Vec<_> = hook
        .map(|hook| (56, hook))
        .into_iter()
        .chain(formats)
        .chain(compare.map(|hook| (152, hook)))
        .collect();
    runtime.refer(functions.iter().map(|&(_, function)| function));
    if let Ty::Box(_) = ty {
        functions.push((
            128,
            box_release::declare_destroy_entry(module, runtime, id)?,
        ));
    }
    define(module, id, bytes, &links, &functions)
}

/// The descriptor kind byte of `ty`, after `define_type` has replaced a
/// `NonZero`, newtype, or atomic by the type whose layout it shares.
fn kind_code(ty: &Ty) -> u8 {
    match ty {
        Ty::Dimension(_) => unreachable!("dimensions have no runtime representation"),
        Ty::I8 => b'1',
        Ty::Callable(_) | Ty::Task(_) => b'c',
        Ty::Channel(_, true) => b'X',
        Ty::Channel(_, false) => b'Y',
        Ty::Executor => b'P',
        Ty::Submitter => b'p',
        Ty::CancellationToken => b'K',
        Ty::Future(_) => b'Z',
        Ty::Closure(_) => b'H',
        Ty::BoxedCallable(..) => b'J',
        Ty::BoxedProtocol(_) => b'j',
        Ty::I16 => b'2',
        Ty::I32 => b'3',
        Ty::I64 => b'4',
        Ty::U8 => b'5',
        Ty::U16 => b'6',
        Ty::U32 => b'7',
        Ty::U64 | Ty::ForeignPtr(..) => b'8',
        Ty::F32 => b'f',
        Ty::F64 => b'd',
        // Unit has its own kind so the runtime can tell it from iterator
        // and key-view values: a unit channel stores no queue slots.
        Ty::Unit => b'u',
        Ty::Iter(..) => b'v',
        Ty::Bool => b'b',
        Ty::Str => b's',
        Ty::ByteStr => b'y',
        Ty::File => b'F',
        Ty::FsReadDir => b'A',
        Ty::FsDirEntry => b'I',
        Ty::FsMetadata => b'M',
        Ty::ByteStorage | Ty::SqliteHandle => b'U',
        Ty::List(_) => b'L',
        Ty::Array(..) | Ty::Slots(..) => b'a',
        Ty::Clist(_) => b'Q',
        Ty::Set(_) => b'S',
        Ty::Dict(..) => b'D',
        Ty::Range(_) => b'R',
        Ty::Class(_) => b'C',
        Ty::Box(_) => b'O',
        // A shared owner is a box with more than one counted owner. Its own
        // kind lets `copy()` retain it instead of copying the box.
        Ty::Shared(_) => b'W',
        Ty::Generator(_) => b'G',
        Ty::Enum(_) => b'B',
        Ty::Ref(..) => b'r',
        Ty::KeyView(_) => b'v',
        Ty::DictView(..) => b'r',
        // A view owns nothing, as a reference does. Its key is the element,
        // so formatting can walk the rows. A `&[u8]` prints as a `bytes`
        // literal; a view of `NonZero[u8]`, which shares the rows' layout,
        // prints as a list.
        Ty::View(element, _) if **element == Ty::U8 => b'T',
        // A `&strview` prints as text: the low word addresses its first byte
        // and the high word counts its bytes (issue #595).
        Ty::View(element, _) if **element == Ty::Text => b't',
        Ty::Text => unreachable!("text appears only inside a `&strview` view"),
        Ty::View(..) => b'V',
        Ty::Atomic(_) => unreachable!("replaced by its element"),
    }
}

/// Bytes between the rows of a dense `list[element]`, as the runtime's
/// `Entries::new` derives them from the element's descriptor. Slice views
/// address rows with this constant instead of asking the list.
pub(crate) fn list_row_bytes(element: &Ty) -> usize {
    let ty = row_type(element);
    crate::list_layout::row_bytes(kind_code(&ty), ty.inline_bytes(), ty.has_inline_range())
}

/// The type whose descriptor lays out a row of `element`: a domain type,
/// one-field class or atomic is laid out as what it wraps.
fn row_type(element: &Ty) -> Ty {
    let ty = element.domain_element().unwrap_or_else(|| element.clone());
    match ty.newtype_base().into_owned() {
        Ty::Atomic(inner) => (*inner).clone(),
        base => base,
    }
}

/// Scalar fields and dense rows use the same descriptor kinds and widths.
pub(crate) fn scalar_bytes(ty: &Ty) -> Option<usize> {
    crate::list_layout::scalar_bytes(kind_code(&row_type(ty)))
}

/// The scalar whose bytes are all of a row of `ty`, when a list packs the
/// row to that scalar's width (`list_layout::scalar_bytes`): a number, a
/// `bool` or a foreign pointer, or an atomic or one-field class over one.
/// Such a row has no slot word, so reading, writing, filling or taking it
/// must touch only the scalar's bytes. Every such access classifies its
/// type here, from the kind that sets the row's width, so that none can
/// write a slot word over a neighboring row or field.
pub(super) fn scalar_storage(ty: &Ty) -> Option<Ty> {
    let row = row_type(ty);
    crate::list_layout::scalar_bytes(kind_code(&row)).map(|_| row)
}

/// The runtime's `keyed` code for a static collection of `std.alloc` whose
/// rows print and compare as a set, dictionary or byte string rather than as
/// a list. See plenty-runtime's `KEYED_SET`. Matching the qualified name is
/// as safe as `DECIMAL_CLASS`'s: `std` modules resolve only to the embedded
/// standard library, and no package or import alias may be named `std`.
fn keyed_code(name: &str) -> u8 {
    let base = name.split_once('[').map_or(name, |(base, _)| base);
    match base {
        "std.alloc.StaticSet" => b's',
        "std.alloc.StaticDict" => b'd',
        "std.alloc.StaticBytes" => b'b',
        _ => 0,
    }
}

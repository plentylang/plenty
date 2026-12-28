//! Additional frame commands use the same token, depth, text and node budgets.
use super::*;

// Beyond this point single precision no longer distinguishes adjacent pixels.
pub(super) fn valid_offset(n: f32) -> bool {
    (0.0..=16_777_216.0).contains(&n)
}

#[unsafe(no_mangle)]
pub extern "C" fn plic_v2_fill(token: u64) -> u32 {
    group(token, Kind::ScrollableFill)
}

#[unsafe(no_mangle)]
pub extern "C" fn plic_v2_viewport(token: u64, id: u64, before: f32, after: f32) -> u32 {
    group(token, Kind::Viewport { id, before, after })
}

#[unsafe(no_mangle)]
pub extern "C" fn plic_v2_item(token: u64, key: u64) -> u32 {
    group(token, Kind::Item(key))
}

#[unsafe(no_mangle)]
pub extern "C" fn plic_v2_split(
    token: u64,
    id: u64,
    vertical: bool,
    ratio: f32,
    minimum: u16,
) -> u32 {
    group(
        token,
        Kind::PaneGrid(PaneSplit {
            side_by_side: vertical,
            ratio,
            resize: Some((id, minimum)),
            #[cfg(all(feature = "driver", not(test)))]
            layout: Default::default(),
        }),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn plic_v2_zoom(token: u64, scale: f32) -> u32 {
    command(token, |b| {
        if !(0.25..=4.0).contains(&scale) {
            return Err(Error::InvalidArgument);
        }
        b.scene.zoom = Some(scale);
        Ok(())
    })
}

// The utf8 adapters lend readable bytes for this call only.
#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_styled(
    token: u64,
    p: *const u8,
    len: usize,
    size: u32,
    color: u32,
) -> u32 {
    unsafe { plic_v3_styled(token, p, len, size, color, 0) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v3_styled(
    token: u64,
    p: *const u8,
    len: usize,
    size: u32,
    color: u32,
    family: u32,
) -> u32 {
    if size > 3 || color > 4 || family > 4 {
        return command(token, |_| Err(Error::InvalidArgument));
    }
    unsafe {
        leaf(token, p, len, |s| {
            Kind::Styled(s, size, color, Typeface::Generic(family))
        })
    }
}

// iced::font::Family::Name borrows for the process lifetime. Intern each
// distinct family once, with a hard cap even for an app generating new names.
fn intern(name: &str) -> Result<&'static str, Error> {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    match names.binary_search(&name) {
        Ok(index) => Ok(names[index]),
        Err(index) => {
            if names.len() >= 4096 {
                return Err(Error::LimitExceeded);
            }
            names.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
            let mut owned = String::new();
            owned
                .try_reserve_exact(name.len())
                .map_err(|_| Error::OutOfMemory)?;
            owned.push_str(name);
            let name: &'static str = owned.leak();
            names.insert(index, name);
            Ok(name)
        }
    }
}

unsafe fn named_face(
    builder: &mut Builder,
    name: *const u8,
    bytes: usize,
) -> Result<&'static str, Error> {
    if name.is_null() || bytes == 0 {
        return Err(Error::InvalidArgument);
    }
    if bytes > 256 || builder.text_bytes + bytes > MAX_FRAME_TEXT {
        return Err(Error::LimitExceeded);
    }
    // The UTF-8 adapter lends the family bytes for this call only.
    let name = std::str::from_utf8(unsafe { std::slice::from_raw_parts(name, bytes) })
        .map_err(|_| Error::InvalidArgument)?;
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(Error::InvalidArgument);
    }
    let family = intern(name)?;
    builder.text_bytes += bytes;
    Ok(family)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v5_rich(
    token: u64,
    pixels: u16,
    face: u32,
    name: *const u8,
    bytes: usize,
) -> u32 {
    let mut font = None;
    let status = command(token, |builder| {
        if !(1..=512).contains(&pixels) {
            return Err(Error::InvalidArgument);
        }
        font = Some(match face {
            0..=4 if bytes == 0 => Typeface::Generic(face),
            5 => Typeface::Named(unsafe { named_face(builder, name, bytes)? }),
            _ => return Err(Error::InvalidArgument),
        });
        Ok(())
    });
    let Some(font) = font else { return status };
    group(token, Kind::Rich(pixels, font))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v5_span(
    token: u64,
    p: *const u8,
    len: usize,
    rgb: u32,
    action: u64,
) -> u32 {
    if rgb > 0xffffff {
        return command(token, |_| Err(Error::InvalidArgument));
    }
    unsafe { leaf(token, p, len, |s| Kind::Span(s, rgb, action)) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v4_named(
    token: u64,
    p: *const u8,
    len: usize,
    size: u32,
    color: u32,
    name: *const u8,
    bytes: usize,
) -> u32 {
    let mut family = None;
    let status = command(token, |builder| {
        if size > 3 || color > 4 || name.is_null() || bytes == 0 {
            return Err(Error::InvalidArgument);
        }
        family = Some(unsafe { named_face(builder, name, bytes)? });
        Ok(())
    });
    let Some(family) = family else { return status };
    unsafe {
        leaf(token, p, len, |s| {
            Kind::Styled(s, size, color, Typeface::Named(family))
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_disabled(token: u64, p: *const u8, len: usize) -> u32 {
    unsafe { leaf(token, p, len, Kind::Disabled) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_actions_and_bounds() {
        let render = |size, color, action| {
            build_scene(|t| {
                unsafe {
                    plic_v5_rich(t, size, 0, std::ptr::null(), 0);
                    plic_v5_span(t, b"x".as_ptr(), 1, color, action);
                    plic_v5_span(t, b"y".as_ptr(), 1, 0, 42);
                }
                plic_v1_end(t);
                Ok(())
            })
        };
        assert!(render(16, 0xabcdef, 0).unwrap().has_action(42));
        for result in [render(0, 0, 0), render(16, 0x1000000, 0), render(16, 0, 42)] {
            assert_eq!(result, Err(Error::InvalidArgument));
        }
        assert_eq!(
            build_scene(|t| {
                unsafe {
                    plic_v5_span(t, b"x".as_ptr(), 1, 0, 0);
                }
                Ok(())
            }),
            Err(Error::InvalidLayout)
        );
    }

    #[test]
    fn named_family_is_retained_and_checked() {
        let render = |name: &[u8]| {
            build_scene(|token| {
                unsafe {
                    plic_v4_named(token, b"x".as_ptr(), 1, 2, 0, name.as_ptr(), name.len());
                }
                Ok(())
            })
        };
        let scene = render(b"DejaVu Sans").unwrap();
        assert!(matches!(
            scene.nodes[0].kind,
            Kind::Styled(_, 2, 0, Typeface::Named("DejaVu Sans"))
        ));
        assert!(std::ptr::eq(
            intern("DejaVu Sans").unwrap(),
            intern("DejaVu Sans").unwrap()
        ));
        for invalid in [b"".as_slice(), b"  ", b"a\nb", b"\xff"] {
            assert!(matches!(render(invalid), Err(Error::InvalidArgument)));
        }
        assert!(matches!(render(&[b'a'; 257]), Err(Error::LimitExceeded)));
    }

    #[test]
    fn styled_families_are_checked_and_retained() {
        let caption = b"Sample";
        let render = |family| {
            build_scene(|token| {
                unsafe {
                    plic_v3_styled(token, caption.as_ptr(), caption.len(), 2, 1, family);
                }
                Ok(())
            })
        };
        for family in 0..=4 {
            let scene = render(family).unwrap();
            assert!(
                matches!(scene.nodes[0].kind, Kind::Styled(_, 2, 1, Typeface::Generic(f)) if f == family)
            );
        }
        assert!(matches!(render(5), Err(Error::InvalidArgument)));
    }
}

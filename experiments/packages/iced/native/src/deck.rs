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
        leaf(token, p, len, None, |s| {
            Kind::Styled(s, size, color, family)
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_disabled(token: u64, p: *const u8, len: usize) -> u32 {
    unsafe { leaf(token, p, len, None, Kind::Disabled) }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(matches!(scene.nodes[0].kind, Kind::Styled(_, 2, 1, f) if f == family));
        }
        assert!(matches!(render(5), Err(Error::InvalidArgument)));
    }
}

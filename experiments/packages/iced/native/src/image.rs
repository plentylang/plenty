use super::*;
use iced::widget::image::Handle;
use std::collections::HashMap;

fn handle(node: &Node) -> Option<&Handle> {
    match &node.kind {
        Kind::Image(image, ..) | Kind::FluidImage(image) => Some(image),
        _ => None,
    }
}

fn rgba(image: &Handle) -> Option<(u32, u32, &[u8])> {
    match image {
        Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => Some((*width, *height, pixels.as_ref())),
        _ => None,
    }
}

// iced keys GPU uploads by handle ID. Recreating IDs on scroll can leave a
// large image waiting for a fresh asynchronous upload on every frame.
pub(super) fn reuse_handles(previous: &Scene, next: &mut Scene) -> Result<(), Error> {
    let mut index = None;
    for (i, node) in next.nodes.iter_mut().enumerate() {
        let (Kind::Image(image, ..) | Kind::FluidImage(image)) = &mut node.kind else {
            continue;
        };
        let Some(key) = rgba(image) else { continue };
        // Most scroll events leave the image in the same slot. Compare
        // directly there and only index the old frame if content shifts.
        if let Some(old) = previous.nodes.get(i).and_then(handle)
            && rgba(old) == Some(key)
        {
            *image = old.clone();
            continue;
        }
        if index.is_none() {
            let mut images = HashMap::new();
            images
                .try_reserve(previous.nodes.len())
                .map_err(|_| Error::OutOfMemory)?;
            for old in previous.nodes.iter().filter_map(handle) {
                if let Some(source) = rgba(old) {
                    images.insert(source, old);
                }
            }
            index = Some(images);
        }
        if let Some(&old) = index.as_ref().and_then(|images| images.get(&key)) {
            *image = old.clone();
        }
    }
    Ok(())
}

const MAX_FRAME_RGBA: usize = 32 * 1024 * 1024;

// The strided byte-source adapter lends exactly len bytes until this call returns.
#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v1_image_rgba(
    token: u64,
    data: *const u8,
    len: usize,
    stride: usize,
    w: u16,
    h: u16,
    scale: u16,
) -> u32 {
    unsafe { image_snapshot(token, data, len, stride, w, h, Some(scale)) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_image_fill(
    token: u64,
    data: *const u8,
    len: usize,
    stride: usize,
    w: u16,
    h: u16,
) -> u32 {
    unsafe { image_snapshot(token, data, len, stride, w, h, None) }
}

unsafe fn image_snapshot(
    token: u64,
    data: *const u8,
    len: usize,
    stride: usize,
    w: u16,
    h: u16,
    fixed: Option<u16>,
) -> u32 {
    command(token, |b| {
        let scale = fixed.unwrap_or(1);
        let limit = if fixed.is_some() { 256 } else { 2048 };
        if w == 0 || h == 0 || scale == 0 || data.is_null() || stride == 0 {
            return Err(Error::InvalidArgument);
        }
        if w > limit || h > limit || scale > 16 || len > MAX_FRAME_RGBA - b.image_bytes {
            return Err(Error::LimitExceeded);
        }
        let pixels = unsafe { copy_pixels(data, len, stride, w, h)? };
        let (w, h, s) = (u32::from(w), u32::from(h), u32::from(scale));
        let handle = iced::widget::image::Handle::from_rgba(w, h, pixels);
        b.add(Node {
            kind: if fixed.is_some() {
                Kind::Image(handle, w * s, h * s)
            } else {
                Kind::FluidImage(handle)
            },
            children: vec![],
        })?;
        b.image_bytes += len;
        Ok(())
    })
}

// Caller validates the size cap and lends the strided source through return.
pub(super) unsafe fn copy_pixels(
    data: *const u8,
    len: usize,
    stride: usize,
    w: u16,
    h: u16,
) -> Result<Vec<u8>, Error> {
    if w == 0 || h == 0 || data.is_null() || stride == 0 {
        return Err(Error::InvalidArgument);
    }
    if len != usize::from(w) * usize::from(h) * 4 {
        return Err(Error::InvalidArgument);
    }
    (len - 1)
        .checked_mul(stride)
        .filter(|n| *n <= isize::MAX as usize)
        .ok_or(Error::CapacityOverflow)?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(len)
        .map_err(|_| Error::OutOfMemory)?;
    if stride == 1 {
        pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
        return Ok(pixels);
    }
    for i in 0..len {
        pixels.push(unsafe { *data.add(i * stride) })
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_keep_identity_across_scroll_and_reordering() {
        let mut pixels = vec![42; 600 * 900 * 4];
        let portrait = |bytes: &[u8], w, h| {
            build_scene(|t| {
                assert_eq!(
                    unsafe { plic_v2_image_fill(t, bytes.as_ptr(), bytes.len(), 1, w, h) },
                    0
                );
                Ok(())
            })
            .unwrap()
        };
        let previous = portrait(&pixels, 600, 900);
        let id = handle(&previous.nodes[0]).unwrap().id();
        let mut next = portrait(&pixels, 600, 900);
        reuse_handles(&previous, &mut next).unwrap();
        assert_eq!(handle(&next.nodes[0]).unwrap().id(), id);

        let mut moved = build_scene(|t| {
            assert_eq!(plic_v1_column(t), 0);
            assert_eq!(
                unsafe { plic_v2_image_fill(t, pixels.as_ptr(), pixels.len(), 1, 600, 900) },
                0
            );
            plic_v1_end(t);
            Ok(())
        })
        .unwrap();
        reuse_handles(&next, &mut moved).unwrap();
        assert_eq!(handle(&moved.nodes[1]).unwrap().id(), id);

        let mut reshaped = portrait(&pixels, 900, 600);
        reuse_handles(&previous, &mut reshaped).unwrap();
        assert_ne!(handle(&reshaped.nodes[0]).unwrap().id(), id);
        *pixels.last_mut().unwrap() += 1;
        let mut changed = portrait(&pixels, 600, 900);
        reuse_handles(&previous, &mut changed).unwrap();
        assert_ne!(handle(&changed.nodes[0]).unwrap().id(), id);
    }

    #[test]
    fn reusing_pixels_preserves_updated_display_size() {
        let scaled = |scale| {
            build_scene(|t| {
                assert_eq!(
                    unsafe { plic_v1_image_rgba(t, [0; 4].as_ptr(), 4, 1, 1, 1, scale) },
                    0
                );
                Ok(())
            })
            .unwrap()
        };
        let old = scaled(1);
        let mut next = scaled(3);
        reuse_handles(&old, &mut next).unwrap();
        assert!(matches!(&next.nodes[0].kind, Kind::Image(image, 3, 3)
            if image.id() == handle(&old.nodes[0]).unwrap().id()));
    }

    #[test]
    fn snapshot_owns_strided_pixels() {
        let mut bytes = [1, 0, 2, 0, 3, 0, 255];
        let scene = build_scene(|t| {
            assert_eq!(
                unsafe { plic_v1_image_rgba(t, bytes.as_ptr(), 4, 2, 1, 1, 4) },
                0
            );
            bytes.fill(0);
            Ok(())
        })
        .unwrap();
        assert!(
            matches!(&scene.nodes[0].kind, Kind::Image(iced::widget::image::Handle::Rgba{pixels,..},4,4) if pixels.as_ref()==[1,2,3,255])
        );
    }
    #[test]
    fn rgba_budget_is_separate_and_resets_each_frame() {
        let bytes = vec![255; 256 * 256 * 4];
        for overflow in [true, false] {
            let result = build_scene(|t| {
                assert_eq!(plic_v1_column(t), 0);
                command(t, |b| {
                    b.text_bytes = MAX_FRAME_TEXT;
                    Ok(())
                });
                for _ in 0..128 {
                    assert_eq!(
                        unsafe {
                            plic_v1_image_rgba(t, bytes.as_ptr(), bytes.len(), 1, 256, 256, 1)
                        },
                        0
                    );
                }
                if overflow {
                    unsafe { plic_v1_image_rgba(t, bytes.as_ptr(), 4, 1, 1, 1, 1) };
                }
                plic_v1_end(t);
                Ok(())
            });
            if overflow {
                assert_eq!(result, Err(Error::LimitExceeded));
            } else {
                assert_eq!(result.unwrap().nodes.len(), 129);
            }
        }
    }

    #[test]
    fn fluid_image_has_separate_size_limit() {
        let bytes = vec![255; 2048 * 4];
        let scene = build_scene(|t| {
            assert_eq!(
                unsafe { plic_v2_image_fill(t, bytes.as_ptr(), bytes.len(), 1, 2048, 1) },
                0
            );
            Ok(())
        })
        .unwrap();
        assert!(matches!(scene.nodes[0].kind, Kind::FluidImage(_)));
        assert_eq!(
            build_scene(|t| {
                unsafe { plic_v2_image_fill(t, bytes.as_ptr(), bytes.len(), 1, 2049, 1) };
                Ok(())
            }),
            Err(Error::LimitExceeded)
        );
    }

    #[test]
    fn malformed_image_discards_snapshot() {
        assert_eq!(
            build_scene(|t| {
                unsafe { plic_v1_image_rgba(t, [0; 4].as_ptr(), 4, 1, 2, 1, 1) };
                Ok(())
            }),
            Err(Error::InvalidArgument)
        );
    }
}

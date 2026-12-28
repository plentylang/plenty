use super::*;

const MAX_FRAME_RGBA: usize = 8 * 1024 * 1024;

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
    command(token, |b| {
        if w == 0 || h == 0 || scale == 0 || data.is_null() || stride == 0 {
            return Err(Error::InvalidArgument);
        }
        if w > 256 || h > 256 || scale > 16 || len > MAX_FRAME_RGBA - b.image_bytes {
            return Err(Error::LimitExceeded);
        }
        let pixels = unsafe { copy_pixels(data, len, stride, w, h)? };
        let (w, h, s) = (u32::from(w), u32::from(h), u32::from(scale));
        let handle = iced::widget::image::Handle::from_rgba(w, h, pixels);
        b.add(Node {
            kind: Kind::Image(handle, w * s, h * s),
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
                for _ in 0..32 {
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
                assert_eq!(result.unwrap().nodes.len(), 33);
            }
        }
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

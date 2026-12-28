use crate::{Error, MAIN_THREAD, MAX_TEXT, STARTED};
use iced::{Size, window};
use std::cell::RefCell;

thread_local! {
    static SETTINGS: RefCell<Option<(String, window::Settings)>> = const { RefCell::new(None) };
    static ICON: RefCell<Option<window::Icon>> = const { RefCell::new(None) };
}

fn setup() -> Result<(), Error> {
    if MAIN_THREAD.get() != Some(&std::thread::current().id())
        || STARTED.load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(Error::InvalidContext);
    }
    Ok(())
}

pub(super) fn take() -> (String, window::Settings) {
    let (title, mut settings) = SETTINGS.take().unwrap_or_else(|| {
        (
            "Plenty iced".into(),
            window::Settings {
                size: Size::new(480.0, 280.0),
                ..Default::default()
            },
        )
    });
    settings.icon = ICON.take();
    (title, settings)
}

// Both utf8 spans are immutable and live only during this call.
unsafe fn copy(p: *const u8, len: usize) -> Result<String, Error> {
    if len > MAX_TEXT {
        return Err(Error::LimitExceeded);
    }
    if len == 0 || p.is_null() {
        return Err(Error::InvalidArgument);
    }
    let s = std::str::from_utf8(unsafe { std::slice::from_raw_parts(p, len) })
        .map_err(|_| Error::InvalidArgument)?;
    if s.contains('\0') {
        return Err(Error::InvalidArgument);
    }
    let mut owned = String::new();
    owned
        .try_reserve_exact(len)
        .map_err(|_| Error::OutOfMemory)?;
    owned.push_str(s);
    Ok(owned)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_window(
    title: *const u8,
    len: usize,
    app: *const u8,
    app_len: usize,
    w: u16,
    h: u16,
    min_w: u16,
    min_h: u16,
) -> u32 {
    super::status(|| {
        setup()?;
        if !(1..=w).contains(&min_w) || !(1..=h).contains(&min_h) {
            return Err(Error::InvalidArgument);
        }
        let title = unsafe { copy(title, len)? };
        let mut settings = window::Settings {
            size: Size::new(w.into(), h.into()),
            min_size: Some(Size::new(min_w.into(), min_h.into())),
            ..Default::default()
        };
        settings.platform_specific.application_id = unsafe { copy(app, app_len)? };
        SETTINGS.set(Some((title, settings)));
        Ok(())
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_icon(
    data: *const u8,
    len: usize,
    stride: usize,
    w: u16,
    h: u16,
) -> u32 {
    super::status(|| {
        setup()?;
        if w > 256 || h > 256 {
            return Err(Error::LimitExceeded);
        }
        let bytes = unsafe { crate::image::copy_pixels(data, len, stride, w, h)? };
        ICON.set(Some(
            window::icon::from_rgba(bytes, w.into(), h.into())
                .map_err(|_| Error::InvalidArgument)?,
        ));
        Ok(())
    })
}

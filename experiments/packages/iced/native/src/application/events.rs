use super::{Error, Kind, Scene, StateOwner, diagnostic, text_editor, viewport};
use std::cell::RefCell;

pub(super) enum Origin {
    Headless,
    Window,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Pressed(u64),
    Slider(u64, u16),
    Text(u64, String),
    Editor(u64, text_editor::Action),
    Started,
    Ready,
    Wake,
    Timer(u64),
    Key(String, u32),
    Resized(u64, f32),
    Scrolled(u64, viewport::Metrics),
}

pub(super) fn keyboard(
    event: iced::Event,
    _: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    use iced::keyboard::{Event, Key};
    let iced::Event::Keyboard(Event::KeyPressed {
        modified_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    let name = match modified_key {
        Key::Character(c) => c.to_string(),
        Key::Named(key) => format!("{key:?}"),
        Key::Unidentified => return None,
    };
    let bits = u32::from(modifiers.control())
        | u32::from(modifiers.shift()) << 1
        | u32::from(modifiers.alt()) << 2
        | u32::from(modifiers.logo()) << 3;
    Some(Message::Key(name, bits))
}

impl Message {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(_, s) | Self::Key(s, _) => Some(s),
            _ => None,
        }
    }

    pub fn validate(
        &self,
        scene: &Scene,
        desktop: bool,
        origin: Origin,
    ) -> Result<Option<u64>, Error> {
        if self.text().is_some_and(|s| s.len() > crate::MAX_TEXT) {
            return Err(Error::LimitExceeded);
        }
        let id = match self {
            Self::Pressed(id) | Self::Slider(id, _) | Self::Text(id, _) => *id,
            Self::Wake | Self::Key(..) if desktop => return Ok(Some(0)),
            Self::Timer(id) if desktop => return Ok(Some(*id)),
            Self::Resized(id, _) | Self::Scrolled(id, _) if desktop => *id,
            // A shared view can scroll in an action-only runner. There is
            // no desktop callback to receive its layout measurements.
            Self::Scrolled(..) => return Ok(None),
            _ => return Err(Error::InvalidArgument),
        };
        let widget = scene
            .nodes
            .iter()
            .map(|n| &n.kind)
            .find(|kind| kind.action() == Some(id));
        let valid = match (widget, self) {
            (Some(Kind::Slider { min, max, .. }), Self::Slider(_, n)) => (min..=max).contains(&n),
            (Some(Kind::TextEditor(..)), Self::Text(..)) => true,
            (Some(Kind::TextInput(..)), Self::Text(_, s)) => !s.contains(['\r', '\n']),
            (Some(Kind::Viewport { .. }), Self::Scrolled(..))
            | (Some(Kind::PaneGrid(_)), Self::Resized(..)) => true,
            (
                Some(
                    Kind::Slider { .. }
                    | Kind::TextEditor(..)
                    | Kind::TextInput(..)
                    | Kind::Viewport { .. }
                    | Kind::PaneGrid(_),
                ),
                _,
            ) => false,
            (Some(_), Self::Pressed(_)) => true,
            _ => false,
        };
        if !valid {
            // A previous event can replace a control, reuse the ID for a
            // different kind or change a slider range. Discard stale input,
            // but never accept an invalid explicit headless action.
            if desktop && matches!(origin, Origin::Window) {
                return Ok(None);
            }
            diagnostic(format_args!("unknown action ID: {id}"));
            return Err(Error::InvalidArgument);
        }
        Ok(Some(id))
    }
}

// One synchronous callback owns this payload. No worker can read it or retain
// borrowed parts of the snapshot.
thread_local! { static CURRENT: RefCell<Option<Message>> = const { RefCell::new(None) }; }
pub(super) fn deliver(
    state: &mut StateOwner,
    id: u64,
    event: Message,
) -> Result<viewport::Commands, Error> {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            CURRENT.take();
        }
    }
    CURRENT.set(Some(event));
    let _guard = Clear;
    viewport::commands(|| state.event(id))
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_kind() -> u32 {
    CURRENT.with_borrow(|m| match m {
        Some(Message::Started) => 1,
        Some(Message::Wake) => 2,
        Some(Message::Timer(_)) => 3,
        Some(Message::Key(..)) => 4,
        Some(Message::Resized(..)) => 5,
        Some(Message::Scrolled(..)) => 6,
        _ => 0,
    })
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_bits() -> u32 {
    CURRENT.with_borrow(|m| match m {
        Some(Message::Key(_, bits)) => *bits,
        _ => 0,
    })
}
#[unsafe(no_mangle)]
extern "C" fn plic_v2_key() -> u64 {
    CURRENT.with_borrow(|m| match m {
        Some(Message::Scrolled(_, port)) => port.anchor,
        _ => 0,
    })
}
#[unsafe(no_mangle)]
extern "C" fn plic_v2_number(index: u32) -> f32 {
    CURRENT.with_borrow(|m| match m {
        Some(Message::Resized(_, ratio)) => *ratio,
        Some(Message::Scrolled(_, p)) => [p.offset, p.width, p.height, p.content, p.within]
            .get(index as usize)
            .copied()
            .unwrap_or_default(),
        _ => 0.0,
    })
}

// The scalar out parameters are disjoint exclusive borrows for this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v2_measurement(index: i64, key: *mut u64, height: *mut f32) -> bool {
    CURRENT.with_borrow(|m| {
        if let Some(Message::Scrolled(_, p)) = m
            && let Some(&(k, h)) = p.rows.get(index as usize)
            && !key.is_null()
            && !height.is_null()
        {
            unsafe {
                key.write(k);
                height.write(h);
            }
            return true;
        }
        false
    })
}
#[unsafe(no_mangle)]
extern "C" fn plic_v1_event_text_len() -> i64 {
    CURRENT.with_borrow(|m| {
        m.as_ref()
            .and_then(Message::text)
            .map_or(-1, |s| s.len() as i64)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v1_event_text_copy(out: *mut u8, len: usize, stride: usize) -> u32 {
    CURRENT.with_borrow(|m| {
        let Some(s) = m.as_ref().and_then(Message::text) else {
            return Error::InvalidContext as u32;
        };
        if len != s.len() || (len != 0 && (stride == 0 || out.is_null())) {
            return Error::InvalidArgument as u32;
        }
        for (i, b) in s.bytes().enumerate() {
            unsafe { out.add(i * stride).write(b) }
        }
        0
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plic_v1_slider_value(out: *mut u16) -> bool {
    CURRENT.with_borrow(|m| {
        if let Some(Message::Slider(_, value)) = m
            && !out.is_null()
        {
            unsafe { out.write(*value) };
            true
        } else {
            false
        }
    })
}

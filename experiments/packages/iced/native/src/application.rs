//! Only the checked executable adapters (compiled against iced_app.h) see Plenty state.
mod events;
mod viewport;
mod window;
use crate::{Error, Kind, Scene, Typeface, build_scene, signals};
use events::{Message, Message::Pressed, Origin};
use iced::{
    Element, Task,
    widget::{button, column, container, pane_grid, row, text},
};
use std::{cell::Cell, ffi::c_void, io::Write, ptr::NonNull};

unsafe extern "C" {
    #[cfg(feature = "legacy-application")]
    fn plic_app_create(error: *mut u32) -> *mut c_void;
    fn plic_app_render(state: *const c_void, token: u64, error: *mut u32) -> u32;
    fn plic_app_event(state: *mut c_void, action: u64, error: *mut u32) -> u32;
    #[cfg(feature = "legacy-application")]
    fn plic_app_destroy(state: *mut c_void);
}

fn diagnostic(message: std::fmt::Arguments<'_>) {
    // A full or closed stderr must not replace the status sent to Plenty.
    let _ = writeln!(std::io::stderr().lock(), "{message}");
}

fn checked(status: u32, tag: u32) -> Result<(), Error> {
    match (status, tag) {
        (0, _) => Ok(()),
        (1, 0) => Err(Error::OutOfMemory),
        (1, 1) => Err(Error::CapacityOverflow),
        (1, 2) => Err(Error::InvalidContext),
        (1, 3) => Err(Error::LimitExceeded),
        (1, 4) => Err(Error::InvalidLayout),
        (1, 5) => Err(Error::InvalidArgument),
        _ => Err(Error::NativeFailure),
    }
}

// NonNull is neither Send nor Sync. No callback loans survive a method return.
struct StateOwner(NonNull<c_void>);
#[cfg(feature = "legacy-application")]
impl Drop for StateOwner {
    fn drop(&mut self) {
        unsafe { plic_app_destroy(self.0.as_ptr()) }
    }
}
impl StateOwner {
    #[cfg(feature = "legacy-application")]
    fn create() -> Result<Self, Error> {
        let mut tag = 0;
        NonNull::new(unsafe { plic_app_create(&mut tag) })
            .map(Self)
            .ok_or_else(|| {
                diagnostic(format_args!("Plenty create failed: AllocError code {tag}"));
                match tag {
                    0 => Error::OutOfMemory,
                    1 => Error::CapacityOverflow,
                    _ => Error::NativeFailure,
                }
            })
    }
    fn render(&mut self) -> Result<Scene, Error> {
        build_scene(|token| {
            let mut tag = 0;
            let status = unsafe { plic_app_render(self.0.as_ptr(), token, &mut tag) };
            checked(status, tag)
        })
        .inspect_err(|e| diagnostic(format_args!("Plenty render failed: {e:?}")))
    }
    fn event(&mut self, action: u64) -> Result<(), Error> {
        let mut tag = 0;
        let status = unsafe { plic_app_event(self.0.as_ptr(), action, &mut tag) };
        checked(status, tag).inspect_err(|e| diagnostic(format_args!("Plenty event failed: {e:?}")))
    }
}

use iced::widget::text_editor::{self, Content};
struct Editor {
    id: u64,
    content: Content,
}
// cosmic-text can fall back to a different family if the requested weight
// is absent. Resolve the closest installed weight once per named style.
#[derive(Default)]
struct FontWeights(std::cell::RefCell<std::collections::HashMap<iced::Font, iced::font::Weight>>);

impl FontWeights {
    fn resolve(&self, mut font: iced::Font) -> iced::Font {
        use iced::advanced::graphics::text::{cosmic_text::fontdb, font_system, to_attributes};
        use iced::font::Weight;
        if let iced::font::Family::Name(_) = font.family {
            font.weight = *self.0.borrow_mut().entry(font).or_insert_with(|| {
                let attrs = to_attributes(font);
                let mut system = font_system().write().unwrap_or_else(|e| e.into_inner());
                let db = system.raw().db();
                let id = db.query(&fontdb::Query {
                    families: &[attrs.family],
                    weight: attrs.weight,
                    ..Default::default()
                });
                match id.and_then(|id| db.face(id)).map(|face| face.weight) {
                    Some(fontdb::Weight::THIN) => Weight::Thin,
                    Some(fontdb::Weight::EXTRA_LIGHT) => Weight::ExtraLight,
                    Some(fontdb::Weight::LIGHT) => Weight::Light,
                    Some(fontdb::Weight::NORMAL) => Weight::Normal,
                    Some(fontdb::Weight::MEDIUM) => Weight::Medium,
                    Some(fontdb::Weight::SEMIBOLD) => Weight::Semibold,
                    Some(fontdb::Weight::BOLD) => Weight::Bold,
                    Some(fontdb::Weight::EXTRA_BOLD) => Weight::ExtraBold,
                    Some(fontdb::Weight::BLACK) => Weight::Black,
                    _ => font.weight,
                }
            });
        }
        font
    }
}

struct Session {
    weights: FontWeights,
    editors: Vec<Editor>,
    positions: viewport::Positions,
    desktop: bool,
    state: StateOwner,
    scene: Scene,
}
impl Session {
    fn new(mut state: StateOwner, desktop: bool) -> Result<Self, Error> {
        let commands = if desktop {
            events::deliver(&mut state, 0, Message::Started)?
        } else {
            Vec::new()
        };
        let scene = state.render()?;
        let mut session = Self {
            weights: Default::default(),
            state,
            scene,
            editors: Vec::new(),
            desktop,
            positions: Default::default(),
        };
        session.positions.sync(&session.scene, commands)?;
        session.sync_editors()?;
        Ok(session)
    }

    fn sync_editors(&mut self) -> Result<(), Error> {
        self.editors.retain(|e| {
            self.scene
                .nodes
                .iter()
                .any(|n| matches!(n.kind,Kind::TextEditor(_,id) if id==e.id))
        });
        for node in &self.scene.nodes {
            if let Kind::TextEditor(text, id) = &node.kind {
                if let Some(e) = self.editors.iter_mut().find(|e| e.id == *id) {
                    if e.content.text() != *text {
                        e.content = Content::with_text(text)
                    }
                } else {
                    self.editors
                        .try_reserve(1)
                        .map_err(|_| Error::OutOfMemory)?;
                    self.editors.push(Editor {
                        id: *id,
                        content: Content::with_text(text),
                    });
                }
            }
        }
        Ok(())
    }
    fn dispatch(&mut self, event: Message, origin: Origin) -> Result<(), Error> {
        let event = if let Message::Editor(id, action) = event {
            let Some(e) = self.editors.iter_mut().find(|e| e.id == id) else {
                // A previous message in this window batch removed the editor.
                return Ok(());
            };
            if matches!(&action,text_editor::Action::Edit(text_editor::Edit::Paste(s)) if s.len()>crate::MAX_TEXT)
            {
                return Err(Error::LimitExceeded);
            }
            let edit = action.is_edit();
            e.content.perform(action);
            if !edit {
                return Ok(());
            }
            Message::Text(id, e.content.text())
        } else {
            event
        };
        let event = match event {
            Message::Ready => match signals::take() {
                Some(0) => Message::Wake,
                Some(id) => Message::Timer(id),
                None => return Ok(()),
            },
            other => other,
        };
        let Some(id) = event.validate(&self.scene, self.desktop, origin)? else {
            return Ok(());
        };
        let commands = events::deliver(&mut self.state, id, event)?;
        let mut next = self.state.render()?;
        crate::image::reuse_handles(&self.scene, &mut next)?;
        // A timer or worker can wake an app without changing its view.
        // Keep iced's active combo-box search intact across those updates.
        if next != self.scene {
            self.scene = next;
        }
        self.positions.sync(&self.scene, commands)?;
        self.sync_editors()
    }
}

// `run` and iced updates share the process main thread. Report the original
// error after iced's asynchronous exit without allocating an error channel.
thread_local! { static FAILURE: Cell<Option<Error>> = const { Cell::new(None) }; }

fn update(session: &mut Session, message: Message) -> Task<Message> {
    if FAILURE.get().is_none()
        && let Err(e) = session.dispatch(message, Origin::Window)
    {
        FAILURE.set(Some(e));
        return iced::exit();
    }
    Task::none()
}

struct Drawing<'a>(&'a Scene, &'a [usize]);
impl iced::widget::canvas::Program<Message> for Drawing<'_> {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        let mut frame = iced::widget::canvas::Frame::new(renderer, bounds.size());
        for &i in self.1 {
            let Kind::FillRect { x, y, w, h, rgb } = self.0.nodes[i].kind else {
                unreachable!("validated canvas child")
            };
            let [_, r, g, b] = rgb.to_be_bytes();
            frame.fill_rectangle(
                iced::Point::new(x.into(), y.into()),
                iced::Size::new(w.into(), h.into()),
                iced::Color::from_rgb8(r, g, b),
            );
        }
        vec![frame.into_geometry()]
    }
}
#[derive(Clone, Debug)]
pub(super) struct ComboChoice(String, u64);
impl std::fmt::Display for ComboChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Choice<'a>(&'a str, u64);
impl std::fmt::Display for Choice<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

fn pair(columns: bool, ratio: f32) -> pane_grid::State<usize> {
    use pane_grid::{Axis, Configuration, State};
    State::with_configuration(Configuration::Split {
        axis: if columns {
            Axis::Vertical
        } else {
            Axis::Horizontal
        },
        ratio,
        a: Box::new(Configuration::Pane(0)),
        b: Box::new(Configuration::Pane(1)),
    })
}

// Separate nested PaneGrids cannot see one another's minima. Reserve room
// for both sides of any directly nested split along the same axis.
fn split_minimum(scene: &Scene, index: usize, columns: bool) -> f32 {
    let node = &scene.nodes[index];
    let Kind::PaneGrid(split) = &node.kind else {
        return 0.0;
    };
    let minimum = split.resize.map_or(50.0, |(_, n)| f32::from(n));
    let extent = |i| split_minimum(scene, node.children[i], columns);
    if columns == split.side_by_side {
        minimum.max(extent(0)) + 8.0 + minimum.max(extent(1))
    } else {
        extent(0).max(extent(1))
    }
}

fn theme(dark: bool) -> iced::Theme {
    if dark {
        iced::Theme::Dark
    } else {
        iced::Theme::Light
    }
}

fn view(session: &Session) -> Element<'_, Message> {
    fn font_family(family: &Typeface) -> iced::font::Family {
        match family {
            Typeface::Named(name) => iced::font::Family::Name(name),
            Typeface::Generic(1) => iced::font::Family::Serif,
            Typeface::Generic(2) => iced::font::Family::Monospace,
            Typeface::Generic(3) => iced::font::Family::Cursive,
            Typeface::Generic(4) => iced::font::Family::Fantasy,
            _ => iced::font::Family::SansSerif,
        }
    }
    fn element(session: &Session, i: usize) -> Element<'_, Message> {
        let scene = &session.scene;
        let node = &scene.nodes[i];
        let children = node.children.iter().map(|&i| element(session, i));
        // The builder validates wrapper arity before publishing the snapshot.
        let child = |index: usize| element(session, node.children[index]);
        match &node.kind {
            Kind::FluidImage(handle) => iced::widget::image(handle.clone()).expand(true).into(),
            Kind::Image(handle, w, h) => iced::widget::image(handle.clone())
                .width(*w)
                .height(*h)
                .filter_method(iced::widget::image::FilterMethod::Nearest)
                .into(),
            Kind::Responsive(min) => iced::widget::responsive(move |size| {
                let items = node.children.iter().map(|&i| element(session, i));
                if size.width >= f32::from(*min) {
                    row(items).spacing(8).into()
                } else {
                    column(items).spacing(8).into()
                }
            })
            .into(),
            Kind::ComboBox(selected, cache) => {
                let state = cache.state.get_or_init(|| {
                    let options = node
                        .children
                        .iter()
                        .map(|i| match &scene.nodes[*i].kind {
                            Kind::Choice(s, id) => ComboChoice(s.clone(), *id),
                            _ => unreachable!("validated combo-box child"),
                        })
                        .collect();
                    iced::widget::combo_box::State::new(options)
                });
                let value = state.options().iter().find(|c| c.1 == *selected);
                iced::widget::combo_box(state, "Type to filter…", value, |c| Pressed(c.1)).into()
            }
            Kind::PickList(selected) => {
                let options: Vec<_> = node
                    .children
                    .iter()
                    .map(|i| match &scene.nodes[*i].kind {
                        Kind::Choice(s, a) => Choice(s, *a),
                        _ => unreachable!("validated pick-list child"),
                    })
                    .collect();
                let value = options.iter().find(|c| c.1 == *selected).copied();
                iced::widget::pick_list(options, value, |c: Choice<'_>| Pressed(c.1))
                    .placeholder("Select…")
                    .into()
            }
            Kind::Choice(..) => unreachable!("choices render inside their list"),
            Kind::Canvas(w, h) => iced::widget::canvas(Drawing(scene, &node.children))
                .width(u32::from(*w))
                .height(u32::from(*h))
                .into(),
            Kind::FillRect { .. } => unreachable!("canvas commands render inside their canvas"),
            Kind::Slider {
                vertical,
                value,
                min,
                max,
                id,
            } => {
                let changed = move |n| Message::Slider(*id, n);
                if *vertical {
                    iced::widget::vertical_slider(*min..=*max, *value, changed)
                        .height(144)
                        .into()
                } else {
                    iced::widget::slider(*min..=*max, *value, changed).into()
                }
            }
            Kind::PaneGrid(split) => {
                let grid = move |layout| {
                    pane_grid(layout, |_, i: &usize, _| {
                        pane_grid::Content::new(element(session, node.children[*i]))
                    })
                };
                let columns = split.side_by_side;
                let Some((id, min)) = split.resize else {
                    let layout = split.layout.get_or_init(|| pair(columns, split.ratio));
                    return grid(layout).spacing(8).into();
                };
                let minimum =
                    |i| f32::from(min).max(split_minimum(scene, node.children[i], columns));
                let (left, right) = (minimum(0), minimum(1));
                iced::widget::responsive(move |size| {
                    let span = if columns { size.width } else { size.height };
                    let gap = 8.0_f32.min(span);
                    let usable = span - gap;
                    let (lo, hi) = if usable >= left + right {
                        (left, usable - right)
                    } else {
                        (usable / 2.0, usable / 2.0)
                    };
                    let first = (span * split.ratio - gap / 2.0).round().clamp(lo, hi);
                    let second = usable - first;
                    // PaneGrid only has a symmetric min_size. Pin the shorter
                    // side to its computed extent using the corresponding edge
                    // layout. Both layouts have the same pane and divider IDs.
                    static EDGES: std::sync::LazyLock<[[pane_grid::State<usize>; 2]; 2]> =
                        std::sync::LazyLock::new(|| {
                            [false, true].map(|axis| [pair(axis, 0.0), pair(axis, 1.0)])
                        });
                    let layout = &EDGES[usize::from(columns)][usize::from(first > second)];
                    let grid = grid(layout).spacing(gap).min_size(first.min(second));
                    if !session.desktop {
                        return grid.into();
                    }
                    grid.on_resize(8, move |event| {
                        let ratio = if span > 0.0 && span.is_finite() {
                            event
                                .ratio
                                .clamp((lo + gap / 2.0) / span, (hi + gap / 2.0) / span)
                        } else {
                            0.5
                        };
                        Message::Resized(id, ratio)
                    })
                    .into()
                })
                .into()
            }
            Kind::Grid(n) => iced::widget::grid(children).columns(usize::from(*n)).into(),
            Kind::FloatScaled(n) => iced::widget::float(child(0))
                .scale(f32::from(*n) / 100.0)
                .into(),
            Kind::Themer(dark) => iced::widget::themer(Some(theme(*dark)), child(0))
                // Iced otherwise inherits the parent's surface and default text
                // color even when styled text uses this subtree's palette.
                .background(|theme| theme.palette().background.into())
                .text_color(|theme| theme.palette().text)
                .into(),
            Kind::MousePress(id) => iced::widget::mouse_area(child(0))
                .on_press(Pressed(*id))
                .into(),
            Kind::SensorShow(id) => iced::widget::sensor(child(0))
                .on_show(move |_| Pressed(*id))
                .into(),
            Kind::Container(p) => container(child(0)).padding(*p).into(),
            Kind::Pin(x, y) => iced::widget::pin(child(0))
                .x(f32::from(*x))
                .y(f32::from(*y))
                .into(),
            Kind::ScrollableFill => iced::widget::scrollable(child(0))
                .height(iced::Length::Fill)
                .into(),
            Kind::Viewport { id, before, after } => session.positions.view(
                *id,
                *before,
                *after,
                node.children.iter().map(|&i| {
                    let Kind::Item(key) = scene.nodes[i].kind else {
                        unreachable!("checked row")
                    };
                    (key, element(session, i))
                }),
            ),
            Kind::Item(_) => column(children).width(iced::Length::Fill).into(),
            Kind::Scrollable(h) => iced::widget::scrollable(child(0))
                .height(u32::from(*h))
                .into(),
            Kind::Tooltip => {
                iced::widget::tooltip(child(0), child(1), iced::widget::tooltip::Position::Top)
                    .into()
            }
            Kind::Stack => iced::widget::stack(children).into(),
            Kind::Rule => iced::widget::rule::horizontal(1).into(),
            Kind::Space(w, h) => iced::widget::Space::new()
                .width(u32::from(*w))
                .height(u32::from(*h))
                .into(),
            Kind::ProgressBar(f) => iced::widget::progress_bar(0.0..=1.0, *f).into(),
            Kind::Checkbox(s, on, id) => iced::widget::checkbox(*on)
                .label(s.as_str())
                .on_toggle(move |_| Pressed(*id))
                .into(),
            Kind::Toggler(s, on, id) => iced::widget::toggler(*on)
                .label(s.as_str())
                .on_toggle(move |_| Pressed(*id))
                .into(),
            Kind::Radio(s, on, id) => {
                iced::widget::radio(s.as_str(), true, Some(*on), |_| Pressed(*id)).into()
            }
            Kind::Row => row(children).spacing(8).into(),
            Kind::Column => column(children).spacing(12).into(),
            Kind::QrCode(qr) => iced::widget::qr_code(&qr.data).cell_size(4).into(),
            #[cfg(feature = "shader")]
            Kind::Shader(source, w, h) => {
                iced::widget::shader(crate::shader::Fragment(source.clone()))
                    .width(f32::from(*w))
                    .height(f32::from(*h))
                    .into()
            }
            Kind::Svg(s) => iced::widget::svg(iced::widget::svg::Handle::from_memory(
                s.as_bytes().to_vec(),
            ))
            .width(iced::Length::Shrink)
            .height(iced::Length::Shrink)
            .into(),
            Kind::TextEditor(_, id) => {
                let editor = session
                    .editors
                    .iter()
                    .find(|e| e.id == *id)
                    .expect("editor synchronized before view");
                iced::widget::keyed_column([(
                    *id,
                    iced::widget::text_editor(&editor.content)
                        .height(120)
                        .on_action(move |a| Message::Editor(*id, a))
                        .into(),
                )])
                .into()
            }
            Kind::TextInput(s, id) => iced::widget::keyed_column([(
                *id,
                iced::widget::text_input("", s)
                    .on_input(move |s| Message::Text(*id, s))
                    .into(),
            )])
            .into(),
            Kind::Disabled(s) => button(text(s.as_str())).into(),
            Kind::Span(..) => unreachable!("span outside rich text"),
            Kind::Rich(size, family) => {
                let font = session.weights.resolve(iced::Font {
                    family: font_family(family),
                    ..Default::default()
                });
                let spans = node
                    .children
                    .iter()
                    .map(|&i| {
                        let Kind::Span(s, rgb, id) = &scene.nodes[i].kind else {
                            unreachable!("validated span")
                        };
                        let [_, r, g, b] = rgb.to_be_bytes();
                        iced::widget::span(s.as_str())
                            .color(iced::Color::from_rgb8(r, g, b))
                            .underline(*id != 0)
                            .link_maybe((*id != 0).then_some(*id))
                    })
                    .collect::<Vec<_>>();
                iced::widget::rich_text(spans)
                    .size(f32::from(*size))
                    .font(font)
                    .on_link_click(Pressed)
                    .into()
            }
            Kind::Styled(s, size, tone, family) => {
                let family = font_family(family);
                let (pixels, weight) = match size {
                    0 => (28, iced::font::Weight::Bold),
                    1 => (20, iced::font::Weight::Semibold),
                    2 => (16, iced::font::Weight::Normal),
                    _ => (13, iced::font::Weight::Normal),
                };
                text(s.as_str())
                    .size(pixels)
                    .font(session.weights.resolve(iced::Font {
                        family,
                        weight,
                        ..Default::default()
                    }))
                    .style(move |theme: &iced::Theme| {
                        let p = theme.palette();
                        let color = match tone {
                            1 => iced::theme::palette::readable(p.background, p.primary),
                            2 => iced::Color { a: 0.75, ..p.text },
                            3 => iced::theme::palette::readable(p.background, p.success),
                            4 => iced::theme::palette::readable(p.background, p.danger),
                            _ => p.text,
                        };
                        iced::widget::text::Style { color: Some(color) }
                    })
                    .into()
            }
            Kind::Text(s) => text(s.as_str()).into(),
            Kind::Button(s, id) => button(text(s.as_str())).on_press(Pressed(*id)).into(),
        }
    }
    let root = container(element(session, 0)).padding(24).into();
    if session.desktop {
        viewport::desktop(root)
    } else {
        root
    }
}

fn show(scene: &Scene) {
    for node in &scene.nodes {
        if let Kind::Text(s)
        | Kind::Span(s, ..)
        | Kind::Styled(s, ..)
        | Kind::Disabled(s)
        | Kind::Button(s, _)
        | Kind::Checkbox(s, _, _)
        | Kind::Toggler(s, _, _)
        | Kind::Radio(s, _, _) = &node.kind
        {
            println!("{s}");
        }
    }
    println!("---");
}

fn run(create: impl FnOnce() -> Result<StateOwner, Error>, desktop: bool) -> Result<(), Error> {
    let mut driver = desktop.then(signals::Driver::start);
    let mut args = std::env::args_os().skip(1);
    if let Some(mode) = args.next() {
        if mode != "--headless" {
            diagnostic(format_args!("usage: plenty-iced [--headless [ACTION...]]"));
            return Err(Error::InvalidArgument);
        }
        let mut session = Session::new(create()?, desktop)?;
        show(&session.scene);
        for arg in args {
            let arg = arg.to_str().ok_or(Error::InvalidArgument)?;
            let event = if desktop && arg == "wait" {
                if !signals::headless_wait() {
                    return Err(Error::NativeFailure);
                }
                Message::Ready
            } else if let Some((id, s)) = arg
                .split_once(':')
                .filter(|(id, _)| id.bytes().all(|b| b.is_ascii_digit()))
            {
                Message::Text(
                    id.parse().map_err(|_| Error::InvalidArgument)?,
                    s.to_owned(),
                )
            } else if let Some((id, value)) = arg.split_once('=') {
                Message::Slider(
                    id.parse().map_err(|_| Error::InvalidArgument)?,
                    value.parse().map_err(|_| Error::InvalidArgument)?,
                )
            } else {
                Pressed(arg.parse().map_err(|_| Error::InvalidArgument)?)
            };
            session.dispatch(event, Origin::Headless)?;
            show(&session.scene);
        }
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    crate::xdg_fonts::prepare();

    // boot is Fn, not FnOnce. Transfer the unique preflighted owner exactly once.
    let session = Session::new(create()?, desktop)?;
    let task = match &mut driver {
        Some(driver) => Task::run(driver.stream()?, |_| Message::Ready),
        None => Task::none(),
    };
    let initial = Cell::new(Some((session, task)));
    let (title, settings) = window::take();
    let result = iced::application(
        move || initial.take().expect("one boot per run"),
        update,
        view,
    )
    .title(move |_: &Session| title.clone())
    .window(settings)
    // Only the root themer owns the window surface outside the padded view.
    .theme(|session: &Session| match &session.scene.nodes[0].kind {
        Kind::Themer(dark) => Some(theme(*dark)),
        _ => None,
    })
    .scale_factor(|session| session.scene.zoom.unwrap_or(1.0))
    .subscription(|session| {
        if session.desktop {
            iced::event::listen_with(events::keyboard)
        } else {
            iced::Subscription::none()
        }
    })
    .run()
    .map_err(|e| {
        diagnostic(format_args!("iced: {e}"));
        Error::NativeFailure
    });
    crate::loop_outcome(result, FAILURE.take())
}

#[cfg(feature = "legacy-application")]
#[unsafe(no_mangle)]
extern "C" fn plic_v1_run() -> u32 {
    status(|| {
        crate::begin_application()?;
        run(StateOwner::create, false)
    })
}

#[cfg(not(feature = "legacy-application"))]
#[unsafe(no_mangle)]
extern "C" fn plic_v2_admit() -> u32 {
    status(|| {
        crate::begin_application()?;
        if std::env::args_os()
            .nth(1)
            .is_some_and(|mode| mode != "--headless")
        {
            return Err(Error::InvalidArgument);
        }
        Ok(())
    })
}

#[cfg(not(feature = "legacy-application"))]
#[unsafe(no_mangle)]
extern "C" fn plic_v2_drive(driver: *mut c_void) -> u32 {
    drive(driver, false)
}

#[cfg(not(feature = "legacy-application"))]
#[unsafe(no_mangle)]
extern "C" fn plic_v2_desktop(driver: *mut c_void) -> u32 {
    drive(driver, true)
}

#[cfg(not(feature = "legacy-application"))]
fn drive(driver: *mut c_void, desktop: bool) -> u32 {
    // Borrowed only during this synchronous loop. Plenty drops its own driver.
    status(|| {
        run(
            || {
                NonNull::new(driver)
                    .map(StateOwner)
                    .ok_or(Error::InvalidArgument)
            },
            desktop,
        )
    })
}

fn status(f: impl FnOnce() -> Result<(), Error> + std::panic::UnwindSafe) -> u32 {
    std::panic::catch_unwind(f)
        .unwrap_or(Err(Error::NativeFailure))
        .err()
        .map_or(0, |e| e as u32)
}

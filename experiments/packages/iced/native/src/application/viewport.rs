//! Keep reading positions by application ID, independent of the position of
//! the widget in the iced tree. Only submitted rows need layout or measurement.
use super::{Error, Kind, Message, Scene};
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{
            Id, Operation, Tree,
            operation::{Scrollable, scrollable::AbsoluteOffset},
            tree,
        },
    },
    widget::{column, scrollable},
};
use std::cell::RefCell;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Metrics {
    pub offset: f32,
    pub width: f32,
    pub height: f32,
    pub content: f32,
    pub anchor: u64,
    pub within: f32,
    pub rows: Vec<(u64, f32)>,
    first: Option<f32>,
}

#[derive(Default)]
struct Memory {
    last: Option<Metrics>,
    needs_report: bool,
    target: Option<(u64, f32)>,
}

#[derive(Default)]
pub(super) struct Positions(Vec<(u64, RefCell<Memory>)>);

pub(super) type Commands = Vec<(u64, u64, f32)>;
thread_local! {
    static COMMANDS: RefCell<Option<Commands>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_scroll(id: u64, key: u64, offset: f32) -> u32 {
    super::status(|| {
        COMMANDS.with_borrow_mut(|commands| {
            let commands = commands.as_mut().ok_or(Error::InvalidContext)?;
            if id == 0 || !crate::valid_offset(offset) {
                return Err(Error::InvalidArgument);
            }
            if let Some(cmd) = commands.iter_mut().find(|c| c.0 == id) {
                *cmd = (id, key, offset);
            } else {
                if commands.len() == crate::MAX_NODES {
                    return Err(Error::LimitExceeded);
                }
                commands.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
                commands.push((id, key, offset));
            }
            Ok(())
        })
    })
}

pub(super) fn commands(f: impl FnOnce() -> Result<(), Error>) -> Result<Commands, Error> {
    COMMANDS.set(Some(Vec::new()));
    let result = f();
    let commands = COMMANDS.take().unwrap();
    result.map(|_| commands)
}

impl Positions {
    pub fn sync(&mut self, scene: &Scene, mut commands: Commands) -> Result<(), Error> {
        // Most recently visible entries at the back. Bound hidden history too.
        let mut visible = 0;
        for node in &scene.nodes {
            let Kind::Viewport { id, .. } = node.kind else {
                continue;
            };
            let mut memory = if let Some(i) = self.0.iter().position(|v| v.0 == id) {
                self.0.remove(i).1
            } else {
                if self.0.len() == crate::MAX_NODES {
                    self.0.remove(0);
                }
                self.0.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
                RefCell::default()
            };
            if let Some(i) = commands.iter().position(|c| c.0 == id) {
                let (_, key, offset) = commands.swap_remove(i);
                if key != 0
                    && !node
                        .children
                        .iter()
                        .any(|&i| scene.nodes[i].kind == Kind::Item(key))
                {
                    return Err(Error::InvalidArgument);
                }
                memory.get_mut().target = Some((key, offset));
            }
            self.0.push((id, memory));
            visible += 1;
        }
        // Keep the reading anchor when a feed is replaced by a thread, but
        // discard hidden rows and report a fresh layout when it returns.
        for (_, memory) in self.0.iter_mut().rev().skip(visible) {
            let memory = memory.get_mut();
            if let Some(last) = &mut memory.last {
                last.rows = Vec::new();
                memory.needs_report = true;
            }
        }
        if !commands.is_empty() {
            return Err(Error::InvalidArgument);
        }
        Ok(())
    }

    pub fn view<'a>(
        &'a self,
        id: u64,
        before: f32,
        after: f32,
        rows: impl Iterator<Item = (u64, Element<'a, Message>)>,
    ) -> Element<'a, Message> {
        let (keys, items): (Vec<_>, Vec<_>) = rows.unzip();
        let content = column(items).width(Length::Fill).padding(iced::Padding {
            top: before,
            bottom: after,
            ..Default::default()
        });
        let memory = &self.0.iter().find(|v| v.0 == id).unwrap().1;
        Element::new(Layer {
            tracking: Some(Tracking { id, keys, memory }),
            inner: scrollable(content)
                .height(Length::Fill)
                .width(Length::Fill)
                .into(),
        })
    }
}

// Operate on this scrollable only, never on a scrollable in an item.
#[derive(Default)]
struct Offset {
    set: Option<f32>,
    actual: f32,
}
impl Operation for Offset {
    fn traverse(&mut self, _: &mut dyn FnMut(&mut dyn Operation)) {}
    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        self.actual = translation.y;
        if let Some(y) = self.set {
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(y.min((content.height - bounds.height).max(0.0))),
            });
        }
    }
}

struct Tracking<'a> {
    id: u64,
    keys: Vec<u64>,
    memory: &'a RefCell<Memory>,
}
struct Layer<'a> {
    tracking: Option<Tracking<'a>>,
    inner: Element<'a, Message>,
}
struct Identity(u64, Vec<u64>);

pub(super) fn desktop(inner: Element<'_, Message>) -> Element<'_, Message> {
    Element::new(Layer {
        tracking: None,
        inner,
    })
}

impl Widget<Message, Theme, Renderer> for Layer<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Identity>()
    }
    fn state(&self) -> tree::State {
        match &self.tracking {
            Some(port) => tree::State::new(Identity(port.id, port.keys.clone())),
            None => tree::State::None,
        }
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner)]
    }
    fn diff(&self, tree: &mut Tree) {
        let Some(port) = &self.tracking else {
            tree.children[0].diff(&self.inner);
            return;
        };
        let old = tree.state.downcast_mut::<Identity>();
        if old.0 != port.id {
            tree.children = self.children();
        } else {
            if old.1 != port.keys {
                // Scrollable -> column -> rows. Reconcile before iced's positional
                // diff so even a same-length window shift cannot transfer a press.
                let items = &mut tree.children[0].children[0].children;
                let mut previous = std::mem::take(items);
                *items = port
                    .keys
                    .iter()
                    .map(|key| {
                        old.1
                            .iter()
                            .position(|k| k == key)
                            .map(|i| std::mem::replace(&mut previous[i], Tree::empty()))
                            .unwrap_or_else(Tree::empty)
                    })
                    .collect();
            }
            tree.children[0].diff(&self.inner);
        }
        old.0 = port.id;
        old.1.clone_from(&port.keys);
    }
    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let inner = self.inner.as_widget_mut();
        let node = inner.layout(&mut tree.children[0], renderer, limits);
        let Some(port) = &self.tracking else {
            return node;
        };
        let memory = port.memory.borrow();
        let (key, within) = memory.target.unwrap_or_else(|| {
            memory.last.as_ref().map_or((0, 0.0), |m| {
                if m.anchor == 0 {
                    (0, m.offset)
                } else {
                    (m.anchor, m.within)
                }
            })
        });
        let offset = if key == 0 {
            within
        } else {
            port.keys
                .iter()
                .zip(node.children()[0].children())
                .find(|(k, _)| **k == key)
                .map_or_else(
                    || memory.last.as_ref().map_or(0.0, |m| m.offset),
                    |(_, row)| row.bounds().y.round() + within,
                )
        };
        inner.operate(
            &mut tree.children[0],
            Layout::new(&node),
            renderer,
            &mut Offset {
                set: Some(offset),
                ..Default::default()
            },
        );
        node
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let inner = self.inner.as_widget_mut();
        let Some(port) = &self.tracking else {
            // X11 can supply printable text even for Ctrl shortcuts. Keep the
            // key and native editing commands, but do not insert that text.
            let mut adjusted;
            let event =
                if let Event::Keyboard(iced::keyboard::Event::KeyPressed { modifiers, .. }) = event
                    && modifiers.control()
                    && !modifiers.alt()
                {
                    adjusted = event.clone();
                    if let Event::Keyboard(iced::keyboard::Event::KeyPressed { text, .. }) =
                        &mut adjusted
                    {
                        *text = None;
                    }
                    &adjusted
                } else {
                    event
                };
            return inner.update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        };
        inner.update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let mut scroll = Offset::default();
        inner.operate(&mut tree.children[0], layout, renderer, &mut scroll);
        let bounds = layout.bounds();
        let content = layout.children().next().unwrap();
        let mut memory = port.memory.borrow_mut();
        memory.target = None;
        let rows = || port.keys.iter().zip(content.children());
        if !memory.needs_report
            && let Some(last) = &memory.last
            && last.offset == scroll.actual
            && last.width == bounds.width
            && last.height == bounds.height
            && last.content == content.bounds().height
            && last.rows.len() == port.keys.len()
            && last
                .rows
                .iter()
                .zip(rows())
                .all(|(&(k, h), (&key, row))| k == key && h == row.bounds().height)
            && last.first
                == content
                    .children()
                    .next()
                    .map(|r| r.bounds().y - content.bounds().y)
        {
            return;
        }
        let mut metrics = Metrics {
            offset: scroll.actual,
            width: bounds.width,
            height: bounds.height,
            content: content.bounds().height,
            first: content
                .children()
                .next()
                .map(|r| r.bounds().y - content.bounds().y),
            ..Default::default()
        };
        for (&key, row) in rows() {
            let rect = row.bounds();
            let top = rect.y - content.bounds().y;
            // iced rounds its translation to whole logical pixels. Compare
            // against the same painted edges, including at a fractional seam.
            if top.round() <= metrics.offset && metrics.offset < (top + rect.height).round() {
                metrics.anchor = key;
                metrics.within = metrics.offset - top.round();
            }
            metrics.rows.push((key, rect.height));
        }
        memory.last = Some(metrics.clone());
        memory.needs_report = false;
        shell.publish(Message::Scrolled(port.id, metrics));
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.inner.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.inner
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, op);
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.inner.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

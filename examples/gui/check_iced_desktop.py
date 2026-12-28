#!/usr/bin/env python3
"""Exercise the retained desktop loop with real input on a private X server."""
import argparse
from contextlib import contextmanager
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from Xlib import X, XK, protocol
from Xlib.ext import xtest

EXAMPLES = Path(__file__).resolve().parent
ROOT = EXAMPLES.parents[1]
sys.path.insert(0, str(ROOT / 'experiments/packages/egui/tests'))
from smoke_x11 import private_display, running, wait_for


class Window:
    def __init__(self, server, process, log, title):
        self.server = server
        self.process = process
        self.log = log
        self.root = server.screen().root
        self.win = wait_for(lambda: next((w for w in self.root.query_tree().children
            if w.get_wm_name() == title and w.get_attributes().map_state == X.IsViewable), None), process)
        self.win.set_input_focus(X.RevertToParent, X.CurrentTime)
        server.sync()
        time.sleep(0.35)

    def wait(self, text):
        wait_for(lambda: text in self.log.read_text(), self.process)

    def mouse(self, x, y, button=1, drag=None):
        def move(x):
            p = self.root.translate_coords(self.win, x, y)
            xtest.fake_input(self.server, X.MotionNotify, x=p.x, y=p.y)
            self.server.sync()
            time.sleep(0.05)
        move(x)
        xtest.fake_input(self.server, X.ButtonPress, button)
        self.server.sync()
        time.sleep(0.05)
        if drag is not None:
            move(drag)
        xtest.fake_input(self.server, X.ButtonRelease, button)
        self.server.sync()
        time.sleep(0.1)

    def key(self, key, ctrl=False, shift=False):
        keys = (['Control_L'] if ctrl else []) + (['Shift_L'] if shift else []) + [key]
        for kind, sequence in [(X.KeyPress, keys), (X.KeyRelease, reversed(keys))]:
            for symbol in sequence:
                code = self.server.keysym_to_keycode(XK.string_to_keysym(symbol))
                assert code
                xtest.fake_input(self.server, kind, code)
        self.server.sync()
        time.sleep(0.06)

    def close(self):
        close = protocol.event.ClientMessage(window=self.win, client_type=self.server.intern_atom('WM_PROTOCOLS'),
            data=(32, [self.server.intern_atom('WM_DELETE_WINDOW'), 0, 0, 0, 0]))
        self.win.send_event(close)
        self.server.flush()
        assert self.process.wait(timeout=10) == 0


@contextmanager
def launch(compiler, server, out, name, title, instrument):
    with tempfile.TemporaryDirectory() as tmp:
        package = Path(tmp)
        for file in ('plenty.toml', 'plenty.lock'):
            shutil.copy(EXAMPLES / name / file, package / file)
        (package / 'src').mkdir()
        (package / 'src/main.plenty').write_text(instrument((EXAMPLES / name / 'src/main.plenty').read_text()))
        subprocess.run([compiler, 'build', '--locked'], cwd=package, check=True)
        log = out / (name + '.log')
        with running([package / 'target/optimized' / name], log) as proc:
            yield Window(server, proc, log, title)


def workers(source):
    source = source.replace('    frame.viewport(11u64)?', """    frame.viewport(11u64)?
    if state.count >= 2:
        frame.item(41u64)?
        frame.space(1u16, 48u16 if state.count == 2 else 120u16)?
        frame.end()?""").replace('        frame.styled_text(&state.status', """        frame.text(&"Try again later")?
        frame.styled_text(&state.status""")
    return source.replace('    frame.zoom', '''    drop(print("STATE", state.status, state.page, state.count, state.pending, state.zoom))
    frame.zoom''').replace('        case _:', '''        case iced.DesktopEvent.Scrolled(_, port):
            drop(print("SCROLL", port.anchor, port.within, port.offset, port.height))
        case iced.DesktopEvent.Started:
            iced.every(8u64, &time.milliseconds(80u32))?
        case iced.DesktopEvent.Timer(8u64):
            iced.cancel_timer(8u64)?
            drop(print("TICK"))
        case iced.DesktopEvent.Timer(9u64):
            drop(print("SEARCH", state.draft))
        case iced.DesktopEvent.Input(iced.Event.TextChanged(_, text)):
            state.draft = text
            iced.after(9u64, &time.milliseconds(300u32))?
        case _:''').replace('    count: i64', '    draft: str\n    count: i64').replace(
        '        self.count = 0', '        self.draft = ""\n        self.count = 0').replace(
        '    frame.scrollable_fill()', '    frame.text_editor(&state.draft, 15u64)?\n    frame.scrollable_fill()')


def history(source):
    source = source.replace('    iced.window(', '    iced.window_icon(b"abcd", 1u16, 1u16)?\n    iced.window(')
    source = source.replace('        frame.viewport(', """        drop(print("ROWS", id, first, stop, feed.selected))
        frame.viewport(""").replace('        case _:', """        case iced.DesktopEvent.KeyPressed(key):
            if key.name == "PageDown":
                iced.scroll_to(2u64, state.feeds[1].offset + 500.0f32)?
            elif key.name == "End":
                state.feeds[1].offset = state.feeds[1].edges[990]
                iced.scroll_to_item(2u64, 1000u64)?
        case _:""")
    return source.replace('            state.feeds[feed_index(id)].measure(port)', '''            drop(print("PORT", id, port.anchor, port.offset, port.within, port.height, port.content_height, port.width))
            state.feeds[feed_index(id)].measure(port)''').replace('    frame.column()?\n    frame.row()', '''    drop(print("RATIOS", state.outer, state.inner))
    frame.column()?
    frame.row()''')


def budgets(lines):
    ranges = [list(map(int, line.split()[1:])) for line in lines if line.startswith('ROWS ')]
    assert len(ranges) % 3 == 0
    peak_nodes = peak_bytes = 0
    for i in range(0, len(ranges), 3):
        nodes, size = 18, len('MiddleTop')
        for expected, (feed, first, stop, selected) in enumerate(ranges[i:i+3], 1):
            assert feed == expected and 0 <= first < stop <= 1000
            nodes += 3 * (stop - first)
            size += len(f'Feed {feed}Selected: {selected}')
            size += sum(len(f'Post {row+1}') for row in range(first, stop))
        peak_nodes = max(nodes, peak_nodes)
        peak_bytes = max(size, peak_bytes)
    assert 0 < peak_nodes <= 252 and 0 < peak_bytes <= 65536
    print(f'3,000 records, peak frame of {peak_nodes} nodes and {peak_bytes} text bytes')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--plenty', type=Path, required=True)
    compiler = parser.parse_args().plenty.resolve(strict=True)
    out = ROOT / 'target/iced-desktop-check'
    out.mkdir(parents=True, exist_ok=True)
    with private_display(out, '1400x920') as server:
        with launch(compiler, server, out, 'iced_workers', 'Worker demo', workers) as ui:
            ui.wait('TICK')
            ui.mouse(44, 75)
            ui.mouse(510, 75)
            ui.wait('STATE Loading 0 1')
            ui.mouse(135, 250, button=5)
            ui.wait('STATE Loaded 1 1 0')
            ui.mouse(110, 75)
            ui.wait('STATE Load failed 1 1 0')
            ui.mouse(510, 75)
            ui.mouse(510, 75)
            ui.wait('STATE Load failed 1 3 0')
            scrolls = [s.split()[1:] for s in ui.log.read_text().splitlines() if s.startswith('SCROLL ')]
            # The taller error footer, a prepend and a growing row above the anchor.
            before, error, prepend, grown = scrolls[-4:]
            assert before[0] != '1' and before[:2] == error[:2] == prepend[:2] == grown[:2], scrolls
            assert float(before[3]) > float(error[3])
            assert float(grown[2]) - float(before[2]) == 120
            ui.mouse(510, 165)
            for letter in 'hello':
                ui.key(letter)
            ui.wait('SEARCH hello')
            for key, shift in [('equal', False), ('equal', True), ('minus', False), ('0', False)]:
                ui.key(key, ctrl=True, shift=shift)
            ui.key('x')
            ui.wait('SEARCH hellox')
            lines = ui.log.read_text().splitlines()
            assert lines.count('TICK') == 1
            assert [s for s in lines if s.startswith('SEARCH')] == ['SEARCH hello', 'SEARCH hellox']
            zoom = [int(s.split()[-1]) for s in lines if s.startswith('STATE')]
            assert [x for i, x in enumerate(zoom) if not i or x != zoom[i-1]] == [100, 110, 120, 110, 100]
            ui.mouse(44, 75)
            ui.wait('STATE Loading 1 3')
            ui.close()
        with launch(compiler, server, out, 'iced_history', 'Long histories', history) as ui:
            g = ui.win.get_geometry()
            assert (g.width, g.height) == (1200, 800)
            assert 'org.plenty.Histories' in ui.win.get_wm_class()
            hints = ui.win.get_wm_normal_hints()
            assert (hints.min_width, hints.min_height) == (600, 360)
            icon = ui.win.get_full_property(server.intern_atom('_NET_WM_ICON'), X.AnyPropertyType)
            assert list(icon.value[:3]) == [1, 1, 0x64616263]
            ui.wait('PORT 2 1 ')
            # Move by less than a viewport through every mixed-height record.
            # Only the scroll command is issued, the slice follows measurement.
            for _ in range(150):
                ui.key('Next')
                if ' 1000 0' in ui.log.read_text():
                    break
            ranges = [s.split() for s in ui.log.read_text().splitlines() if s.startswith('ROWS 2 ')]
            covered = set()
            for _, _, first, stop, _ in ranges:
                covered.update(range(int(first), int(stop)))
            assert len(covered) == 1000, len(covered)
            ui.mouse(50, 37)
            ui.wait('PORT 2 501 ')
            ui.mouse(449, 115)
            assert any(s.startswith('ROWS 2 ') and s.endswith(' 501') for s in ui.log.read_text().splitlines())
            ui.mouse(798, 240, drag=905)
            ui.mouse(416, 240, drag=335)
            for width, height in [(600, 360), (1200, 800)]:
                ui.win.configure(width=width, height=height)
                server.sync()
                time.sleep(0.35)
                ports = [s for s in ui.log.read_text().splitlines() if s.startswith('PORT 2 ')]
                assert ports[-1].startswith('PORT 2 501 '), ports
                assert abs(float(ports[-1].split()[5]) - (height - 158)) < 2
            # The right side needs space for both panes of the inner split.
            ui.mouse(335, 240, drag=1190)
            ui.mouse(924, 240, drag=10)
            ui.key('End')
            ui.wait(' 1000 501')
            time.sleep(0.4)
            port = [s for s in ui.log.read_text().splitlines() if s.startswith('PORT 2 ')][-1].split()
            assert float(port[3]) + float(port[5]) >= float(port[6]) - 2, port
            ui.mouse(132, 37)
            time.sleep(0.5)
            ui.close()
            lines = ui.log.read_text().splitlines()
            budgets(lines)
            assert all(s.split()[2] == '1' for s in lines if s.startswith(('PORT 1 ', 'PORT 3 ')))
            ratios = [s.split()[1:] for s in lines if s.startswith('RATIOS')]
            distinct = [r for i, r in enumerate(ratios) if not i or r != ratios[i-1]]
            assert distinct[0][0] == distinct[1][0] and distinct[0][1] != distinct[1][1]
            assert all(pair[1] == distinct[1][1] for pair in distinct[2:])
            assert 0.75 < float(distinct[-2][0]) < 0.8 and 0.2 < float(distinct[-1][0]) < 0.25
            assert all(float(s.split()[-1]) >= 120 for s in lines if s.startswith('PORT '))
            assert [s for s in lines if s.startswith('PORT 2 ')][-1].startswith('PORT 2 1 ')
    print('PASS: idle worker, errors, timers, editor zoom, scroll, split, window and keyed jump')


if __name__ == '__main__':
    main()

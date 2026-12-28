#!/usr/bin/env python3
"""Opt-in Linux GUI package qualification. No windows and no desktop input."""
import argparse
import os
import resource
from pathlib import Path
import subprocess
import tempfile

EXAMPLES = Path(__file__).resolve().parent
ENV = {k: v for k, v in os.environ.items()
       if k not in ('DISPLAY', 'WAYLAND_DISPLAY', 'WAYLAND_SOCKET', 'XAUTHORITY')}


def run(args, cwd, expected=0, stderr=subprocess.PIPE):
    result = subprocess.run(args, cwd=cwd, env=ENV, text=True, stdout=subprocess.PIPE, stderr=stderr,
                            timeout=15 if "--headless" in args else None)
    assert result.returncode == expected, (args, result.returncode, result.stdout, result.stderr)
    return result


def qualify(compiler, toolkit, package):
    name = f'{toolkit}_counter'
    example = EXAMPLES / name
    (package / 'src').mkdir()
    for filename in ('plenty.toml', 'plenty.lock'):
        (package / filename).write_bytes((example / filename).read_bytes())
    path = package / 'src/main.plenty'
    base = (example / 'src/main.plenty').read_text().replace('    count: i64\n', '''    count: i64
    def __del__(self) -> ():
        drop(print("DROP", self.count))
''')
    egui = toolkit == 'egui'
    guard = (EXAMPLES.parents[1] / 'experiments/packages' / toolkit / 'native/expected-contract.txt').read_text().strip()
    clicks = ['20,15', '20,15', '20,36'] if egui else ['1', '1', '2']
    # Pointer move and press don't increment, release does, idle redraws don't.
    expected = [0]*3 + [1]*7 + [2]*7 + [0]*5 if egui else [0, 1, 2, 0]
    # The native bridge sees this trusted fixed header, never application-supplied C text.
    path.write_bytes((example / 'src/main.plenty').read_bytes())
    namespace = f'{toolkit}_app'
    run([compiler, '--emit-object', path, '--executable-exports', namespace, '-o', package / 'app.o'], package)
    native = EXAMPLES.parents[1] / 'experiments/packages' / toolkit / 'native'
    assert (package / f'{namespace}.h').read_bytes() == (native / 'reviewed' / f'{namespace}.h').read_bytes()
    for profile in ('optimized', 'fast-compile'):
        build = [compiler, 'build', '--locked'] + (['--fast-compile'] if profile == 'fast-compile' else [])
        exe = package / 'target' / profile / name
        path.write_text(base)
        for _ in range(2):
            run(build, package)
            result = run([exe, '--headless', *clicks], package)
            assert [int(s[7:]) for s in result.stdout.splitlines() if s.startswith('Count: ')] == expected
            assert [s for s in result.stdout.splitlines() if s.startswith('DROP ')] == ['DROP 0']
        failure = run([exe], package, expected=1)
        assert 'NativeFailure' in failure.stderr and failure.stdout.splitlines().count('DROP 0') == 1
        error = f'{toolkit}.{toolkit.capitalize()}Error'
        registration = 'create=create, draw=draw' if egui else 'create=create, view=view, update=update'
        path.write_text(base.split('def main()')[0] + f'''def main() -> i32:
    match {toolkit}.run({registration}):
        case Err({error}.InvalidArgument):
            match {toolkit}.run({registration}):
                case Err({error}.InvalidContext):
                    42i32
                case _:
                    43i32
        case _:
            44i32
''')
        run(build, package)
        rejected = run([exe, 'document.txt'], package, expected=42)
        assert 'DROP ' not in rejected.stdout  # invalid mode precedes factory
        # Failure on a real click reaches the Plenty caller even when diagnostics fail.
        limit = 2**63-1 if egui else 1000000
        source = base.replace('self.count = 0', f'self.count = {limit}').split('def main()')[0]
        path.write_text(source + f'''def main() -> i32:
    match {toolkit}.run({registration}):
        case Err({toolkit}.{toolkit.capitalize()}Error.LimitExceeded):
            42i32
        case _:
            43i32
''')
        run(build, package)
        with open('/dev/full', 'wb') as sink:
            failure = run([exe, '--headless', clicks[0]], package, expected=42, stderr=sink)
        assert [s for s in failure.stdout.splitlines() if s.startswith('DROP ')] == [f'DROP {limit}']
        # This is valid Plenty with the same C prototype but different ownership.
        # A failed staged link must not replace the last good executable.
        if egui:
            # One executable, two dispatch targets chosen from runtime argv.
            path.write_text(base.split('def main()')[0] + '''def alternate(state: &mut State, ui: &egui.Ui) -> Result[(), egui.EguiError]:
    ui.label(&"Alternate")

def main() -> Result[(), egui.EguiError]:
    arguments = args_bytes().map_error(def(error: IoError) -> egui.EguiError: egui.EguiError.NativeFailure)?
    chosen = alternate if len(arguments) == 2 else draw
    egui.run(draw=chosen, create=create)
''')
            run(build, package)
            for argv, label in [([], 'Alternate'), (clicks[:1], 'Count: 1')]:
                lines = run([exe, '--headless', *argv], package).stdout.splitlines()
                assert label in lines and sum(s.startswith('DROP ') for s in lines) == 1, lines
            # Additional exports change the independently pinned interface.
            path.write_text(base + '\nexport def extra() -> i32 = "egui_app_extra":\n    0i32\n')
            good = exe.read_bytes()
            failed = run(build, package, expected=1)
            assert guard in failed.stderr and exe.read_bytes() == good, failed.stderr
            print(f'egui {profile}: runtime callback choice, checked errors, drops, and interface guard')
            continue
        path.write_text(base.split('def main()')[0] + '''def alternate(state: &mut State, action: u64) -> Result[(), iced.IcedError]:
    state.count = 17
    Ok(())

def main() -> Result[(), iced.IcedError]:
    arguments = args_bytes().map_error(def(error: IoError) -> iced.IcedError: iced.IcedError.NativeFailure)?
    chosen = alternate if len(arguments) == 3 else update
    iced.run(update=chosen, view=view, create=create)
''')
        run(build, package)
        for argv, count in [(['1'], 17), (['1', '1'], 2)]:
            lines = run([exe, '--headless', *argv], package).stdout.splitlines()
            assert f'Count: {count}' in lines and lines.count(f'DROP {count}') == 1, lines
        path.write_text(base.replace(', update=update', ''))
        run(build, package)
        default_error = run([exe, '--headless', '1'], package, expected=1)
        assert 'InvalidArgument' in default_error.stderr
        good = exe.read_bytes()
        path.write_text(base + '\nexport def extra() -> i32 = "iced_app_extra":\n    0i32\n')
        failed = run(build, package, expected=1)
        assert guard in failed.stderr and exe.read_bytes() == good, failed.stderr
        print(f'iced {profile}: runtime update choice, optional update, checked failures, drops, interface guard')


def qualify_workers(compiler, package):
    example = EXAMPLES / 'iced_workers'
    (package / 'src').mkdir()
    for name in ('plenty.toml', 'plenty.lock'):
        (package / name).write_bytes((example / name).read_bytes())
    source = package / 'src/main.plenty'
    build = [compiler, 'build', '--locked']
    exe = package / 'target/optimized/iced_workers'
    # Pool cleanup and result() independently affect blocking inference.
    pool = r"""import std.gui.retained.iced as iced

class State:
    pools: list[ThreadPoolExecutor]

    def __init__(self) -> Result[(), AllocError]:
        self.pools = list[ThreadPoolExecutor]()?
        Ok(())

def create() -> Result[State, AllocError]:
    State()

def view(state: &State, frame: &iced.Frame) -> Result[(), iced.IcedError]:
    frame.text(&"Ready")

def main() -> Result[(), iced.IcedError]:
    iced.run(create=create, view=view)
"""
    future = pool.split('def view')[0].replace('ThreadPoolExecutor', 'Future[str]') + r"""def view(state: &State, frame: &iced.Frame) -> Result[(), iced.IcedError]:
    frame.button(&"Check", 1u64)

def update(state: &mut State, action: u64) -> Result[(), iced.IcedError]:
    if len(state.pools) > 0 and state.pools[0].done():
        if Some(job) = state.pools.pop():
            drop(job.result())
    Ok(())

def main() -> Result[(), iced.IcedError]:
    iced.run(create=create, view=view, update=update)
"""
    for program, args, expected in [(pool, [], 'Ready'), (future, ['1'], 'Check')]:
        source.write_text(program)
        run(build, package)
        assert run([exe, '--headless', *args], package).stdout.splitlines()[0] == expected
    demo = (example / 'src/main.plenty').read_text()
    # Inject a full inbox before the first turn and coalesce all notifications.
    # A stale failure on either side of the current reply cannot affect it.
    source.write_text(demo.replace('        case iced.DesktopEvent.Wake:', """        case iced.DesktopEvent.Started:
            state.generation = 3
            state.pending = 3
            state.busy = True
            for generation in [1, 3, 2].map_error(iced.allocation)?:
                if Err(_) = state.sender.send_nowait(Reply(generation, generation != 3)):
                    return Err(iced.IcedError.NativeFailure)
                drop(iced.wake())
        case iced.DesktopEvent.Wake:""").replace('                complete(state, reply)', """                complete(state, reply)
                if state.pending == 2 and not state.busy:
                    return Err(iced.IcedError.NativeFailure)
            if state.pending != 0 or state.busy:
                return Err(iced.IcedError.NativeFailure)"""))
    run(build, package)
    assert 'Page 3, row 1\n' in run([exe, '--headless', 'wait'], package).stdout
    source.write_text(demo)
    run(build, package)
    # A non-privileged Linux process cannot start a thread at this limit.
    if os.geteuid() != 0:
        failure = subprocess.run([exe, '--headless'], cwd=package, env=ENV, text=True, capture_output=True,
                                 preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_NPROC, (0, 0)))
        assert failure.returncode == 1 and 'PoolError.Thread' in failure.stderr and not failure.stdout
    result = run([exe, '--headless', '2', '4', '3', 'wait', 'wait', '2', 'wait', '1', 'wait', '1'], package)
    frames = result.stdout.split('---\n')
    assert 'Loading' in frames[2] and 'Count: 1' in frames[2]
    assert all('Page 2, row 1\n' in frames[i] and 'Loaded' in frames[i] for i in [4, 5])
    assert 'Load failed' in frames[7] and 'Page 2, row 1\n' in frames[7]
    assert 'Page 4, row 1\n' in frames[9] and 'Loading' in frames[10]
    disabled = run([exe, '--headless', '1', '1'], package, expected=1)
    assert 'InvalidArgument' in disabled.stderr
    # Deliberately exceed a single worker and single queue slot before close.
    source.write_text(demo.replace('ThreadPoolExecutor(2, 3)', 'ThreadPoolExecutor(1, 1)')
                      .replace('delay = 200u32', 'delay = 1200u32'))
    run(build, package)
    full = run([exe, '--headless', '1', '3', '3'], package)
    assert 'Queue unavailable' in full.stdout
    source.write_text(demo.replace('ThreadPoolExecutor(2, 3)', 'ThreadPoolExecutor(1, 9223372036854775807)'))
    run(build, package)
    failure = run([exe, '--headless'], package, expected=1)
    assert 'CapacityOverflow' in failure.stderr and not failure.stdout
    print('iced workers: contracts, stale failure, retry, queue saturation, pending close, startup failure')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--plenty', type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        qualify_workers(args.plenty.resolve(strict=True), Path(directory))
    for toolkit in ('iced', 'egui'):
        with tempfile.TemporaryDirectory() as directory:
            qualify(args.plenty.resolve(strict=True), toolkit, Path(directory))


if __name__ == '__main__':
    main()

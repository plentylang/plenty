"""Verify a foreground Windows launch, native handle, streams, status and owner death."""
import msvcrt
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ARGS = ['', 'argument 🪟', 'one "two"', 'trailing slash \\', r'a\\"b', 'a&b']


def child(handle, args):
    assert args == ARGS, args
    assert os.environ['PLENTY_TEST_EDIT'] == 'new 🪟'
    assert 'PLENTY_TEST_REMOVE' not in os.environ
    # Adopt the actual inherited handle through the child's native protocol.
    with os.fdopen(msvcrt.open_osfhandle(int(handle), os.O_RDONLY), 'rb') as guard:
        assert os.path.samestat(os.fstat(guard.fileno()), os.stat('toolchain.lock'))
        print('ready', flush=True)
        assert input() == 'finish'
    print('finished', file=sys.stderr, flush=True)
    return 43


def check(compiler):
    source = Path(__file__).with_suffix('.plenty').resolve()
    with tempfile.TemporaryDirectory(prefix='dispatch 🪟 ') as directory:
        exe = Path(directory) / 'proxy test.exe'
        subprocess.run([compiler, '--compile', source, '-o', exe], check=True)
        argv = [exe, sys.executable, Path(__file__).resolve(), *ARGS]
        env = os.environ | {'PLENTY_TEST_EDIT': 'old', 'PLENTY_TEST_REMOVE': 'old'}
        first = subprocess.run(argv, cwd=directory, env=env, input='finish\n',
                               text=True, capture_output=True, timeout=30)
        assert (first.returncode, first.stdout.strip(), first.stderr.strip()) == (43, 'ready', 'finished'), first
        # The compiler child inherits these pipes. They remain usable after the proxy dies.
        with subprocess.Popen(argv, cwd=directory, env=env, text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proxy:
            try:
                assert proxy.stdout.readline().strip() == 'ready'
                proxy.kill()
                proxy.wait(timeout=10)
                busy = subprocess.run([exe], cwd=directory, capture_output=True, timeout=10)
                assert busy.returncode and b'WouldBlock' in busy.stderr, busy
                proxy.stdin.write('finish\n')
                proxy.stdin.flush()
                assert proxy.stderr.readline().strip() == 'finished'
            finally:
                proxy.stdin.close()
                if proxy.poll() is None:
                    proxy.kill()
        subprocess.run([exe], cwd=directory, check=True, timeout=10)


if __name__ == '__main__':
    if sys.argv[1] == 'child':
        sys.exit(child(sys.argv[2], sys.argv[3:]))
    check(Path(sys.argv[1]).resolve())

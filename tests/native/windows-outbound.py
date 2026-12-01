"""Run a compiled outbound Plenty client against a loopback-only peer."""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile


def main():
    compiler = Path(sys.argv[1]).resolve(strict=True)
    source = Path(__file__).with_suffix(".plenty").resolve()
    with tempfile.TemporaryDirectory() as work, socket.socket() as listener:
        exe = Path(work) / ("probe.exe" if os.name == "nt" else "probe")
        subprocess.run([compiler, "--compile", source, "-o", exe], check=True)
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(8)
        (Path(work) / "port.txt").write_text(str(listener.getsockname()[1]))
        with subprocess.Popen([exe], cwd=work) as client:
            try:
                peer, _ = listener.accept()
                with peer:
                    peer.settimeout(5)
                    with peer.makefile("rb") as reader:
                        assert reader.read() == b"ping"
                    peer.sendall(b"pong")
                if client.wait(timeout=5):
                    raise RuntimeError("Plenty loopback client failed")
            finally:
                if client.poll() is None:
                    client.kill()


if __name__ == "__main__":
    main()

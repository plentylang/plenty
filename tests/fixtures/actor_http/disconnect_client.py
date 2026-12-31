# Clients that leave while a handler waits on a slow server: PORT CA True|False.
import os, socket, ssl, struct, sys, threading, time

port, ca, secure = int(sys.argv[1]), sys.argv[2], sys.argv[3] == "True"
WAIT = 8
# The handler's own limit is 30 s. This leaves room for a loaded machine.
SOON = 2
# On an idle one, PLENTY_DISCONNECT_LIMIT_MS=100 checks the target.
LIMIT_MS = float(os.environ.get("PLENTY_DISCONNECT_LIMIT_MS", SOON * 1000))
context = ssl.create_default_context(cafile=ca)


def connect():
    raw = socket.create_connection(("127.0.0.1", port), timeout=WAIT)
    raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    return context.wrap_socket(raw, server_hostname="localhost") if secure else raw


def request(path, more=""):
    return f"GET {path} HTTP/1.1\r\nHost: x\r\n{more}\r\n".encode()


def read(stream):
    status = stream.readline()
    assert status.startswith(b"HTTP/1.1 200 "), status
    size = 0
    while (line := stream.readline()) != b"\r\n":
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            size = int(value)
    return stream.read(size).decode()


class Client:
    def __init__(self):
        self.socket = connect()
        self.stream = self.socket.makefile("rb")

    def send(self, *paths):
        self.socket.sendall(b"".join(map(request, paths)))

    def expect(self, *answers):
        for answer in answers:
            got = read(self.stream)
            assert got == answer, (got, answer)

    def ask(self, path):
        self.send(path)
        return read(self.stream)

    def end(self):
        """Ends the sending side, and expects the next answer soon."""
        # The socket's event, not the TLS close alert, tells the server.
        plain = socket.socket(fileno=os.dup(self.socket.fileno()))
        plain.shutdown(socket.SHUT_WR)
        plain.close()
        self.socket.settimeout(SOON)

    def reset(self):
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        self.close()

    def close(self):
        self.stream.close()
        self.socket.close()


observer = Client()


def until(answer, limit=WAIT):
    start = time.monotonic()
    while observer.ask("/free") != answer:
        assert time.monotonic() < start + limit, f"not {answer}"
        time.sleep(0.002)
    return time.monotonic() - start


def waiting(*before):
    client = Client()
    client.send(*before, "/query")
    until("busy")
    return client


# A close and a reset free the pool's only connection.
times = []
for leave in (Client.close, Client.reset) * 5:
    client = waiting()
    leave(client)
    times.append(until("free", SOON))
slowest = max(times) * 1000
print(f"slowest {slowest:.1f} ms", file=sys.stderr)
assert slowest <= LIMIT_MS, f"{slowest:.1f} ms is over the limit of {LIMIT_MS:g} ms"

# The end of the client's sending side counts, and the answer still arrives.
client = waiting()
client.end()
client.expect("cancelled")
client.close()
until("free")

# Every wait of a transport ends so, and ends the transport. The pool of the
# server that never accepts has one connection, so its leases take turns.
for paths, before, pause in (
    (["stream/read", "stream/write", "stream/upgrade"], "plain", 0.2),
    (["lease/read"], "plain", 0.2),
    (["lease/write"], "plain", 0.2),
    (["lease/upgrade"], "plain", 0.2),
    # These shake hands first, which takes longer on a busy machine.
    (["stream/read", "stream/write", "lease/read", "lease/write"], "encrypted", 0.5),
):
    clients = [Client() for _ in paths]
    for client, path in zip(clients, paths):
        client.send(f"/interrupt/{path}/{before}")
    # The connections' buffers are full long before this.
    time.sleep(pause)
    for client in clients:
        client.end()
    for client in clients:
        client.expect(f"{before} cancelled closed waited True")
        client.close()
until("free")

# Input that arrives meanwhile is no end, and is not lost.
client = Client()
client.send("/patient")
until("busy")
client.send("/other", "/patient", "/twice", "/other")
client.expect("timed out", "other", "timed out", "same", "other")

# Each request has its own token, and one connection's end leaves others alone.
# "/twice" cancels its token itself.
client.send("/twice", "/patient", "/twice")
client.expect("same", "timed out", "same")
client.close()

# A handler that did not ask waits until its deadline.
client = Client()
client.send("/deaf")
until("busy")
client.close()
time.sleep(0.05)
assert observer.ask("/free") == "busy"
until("free")

# A trap ends the watch with the connection.
for _ in range(3):
    client = Client()
    client.send("/trap")
    assert client.stream.read() == b""
    client.close()
until("free")

# Clients come and go around some that stay, so descriptor numbers are reused.
# Nobody who stays sees a cancelled wait.
failures = []


def leave_often():
    try:
        for turn in range(40):
            client = Client()
            if turn % 2:
                assert client.ask("/twice") == "same"
            client.send("/patient")
            if turn % 3:
                client.reset()
            else:
                client.close()
    except Exception as error:
        failures.append(repr(error))


def stay():
    try:
        for _ in range(3):
            client = Client()
            for _ in range(4):
                answer = client.ask("/patient")
                assert answer in ("timed out", "busy"), answer
                assert client.ask("/other") == "other"
            client.close()
    except Exception as error:
        failures.append(repr(error))


threads = [threading.Thread(target=run) for run in (leave_often, stay) * 4]
for thread in threads:
    thread.start()
for thread in threads:
    thread.join()
assert not failures, failures
until("free")
observer.close()

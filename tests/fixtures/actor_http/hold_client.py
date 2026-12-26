# Clients that leave while a handler holds its response:
# PORT CA True|False SCENARIO. Prints the turns that the handler had.
import os, select, socket, ssl, struct, sys, time

port, ca, secure, scenario = int(sys.argv[1]), sys.argv[2], sys.argv[3] == "True", sys.argv[4]
WAIT = 8


def connect():
    raw = socket.create_connection(("127.0.0.1", port), timeout=WAIT)
    raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    if not secure:
        return raw
    return ssl.create_default_context(cafile=ca).wrap_socket(raw, server_hostname="localhost")


def request(path, more=""):
    return f"GET {path} HTTP/1.1\r\nHost: x\r\n{more}\r\n".encode()


def read(stream):
    status = stream.readline()
    if not status:
        raise ConnectionError("closed without a response")
    assert status.startswith(b"HTTP/1.1 200 "), status
    size = 0
    while (line := stream.readline()) != b"\r\n":
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            size = int(value)
    return stream.read(size)


def ask(path):
    with connect() as client:
        client.sendall(request(path, "Connection: close\r\n"))
        stream = client.makefile("rb")
        body = read(stream)
        assert stream.read() == b""
        if secure:
            # Without close_notify the connection would count as failed.
            client.unwrap()
        return body


def turns():
    return int(ask("/turns"))


def until(condition):
    end = time.monotonic() + WAIT
    while not condition():
        assert time.monotonic() < end, "timed out"
        time.sleep(0.01)


def advance(count):
    """Waits until the handler has had `count` more turns."""
    start = turns()
    until(lambda: turns() >= start + count)


def stopped():
    """A handler that lives has a turn every 5 ms."""
    before = turns()
    time.sleep(0.2)
    return turns() == before


def hold(path="/hold"):
    client = connect()
    before = turns()
    client.sendall(request(path))
    until(lambda: turns() > before)
    return client


def reset(client):
    client.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
    client.close()


def after_reset(order):
    reset(hold())
    advance(20)
    ask(order)
    until(stopped)


if scenario in ("/release", "/answer", "/let-go", "/stream"):
    after_reset(scenario)
elif scenario == "close":
    # Without close_notify under TLS.
    hold().close()
    advance(20)
    ask("/release")
    until(stopped)
elif scenario == "goodbye":
    client = hold()
    if secure:
        client.settimeout(0.05)
        try:
            client.unwrap()
        except (TimeoutError, ssl.SSLError):
            pass
    else:
        client.shutdown(socket.SHUT_WR)
    advance(20)
    ask("/release")
    until(stopped)
    client.close()
elif scenario in ("pipelined", "pipelined reset"):
    client = hold()
    client.sendall(request("/more") * 40)
    advance(20)
    if scenario == "pipelined reset":
        reset(client)
        advance(20)
    ask("/release")
    if scenario == "pipelined":
        stream = client.makefile("rb")
        assert read(stream) == b"released"
        for _ in range(40):
            assert read(stream) == b"ok"
        if secure:
            client.unwrap()
    until(stopped)
elif scenario == "next request":
    client = hold()
    ask("/answer")
    assert read(client.makefile("rb")) == b"answered"
    before = turns()
    client.sendall(request("/wait"))
    until(lambda: turns() > before)
    # Nobody holds this one.
    reset(client)
    until(stopped)
elif scenario == "early":
    # Held, but the request never arrives whole.
    client = connect()
    before = turns()
    client.sendall(request("/hold", "Content-Length: 10\r\n") + b"abc")
    until(lambda: turns() > before)
    advance(20)
    reset(client)
    until(stopped)
elif scenario == "garbage":
    # Not a TLS record. The connection closes while the handler goes on.
    client = hold()
    os.write(client.fileno(), b"garbage" * 10)
    end = time.monotonic() + WAIT
    while True:
        assert select.select([client.fileno()], [], [], end - time.monotonic())[0], "open"
        try:
            if not os.read(client.fileno(), 4096):
                break
        except ConnectionResetError:
            break
    advance(20)
    ask("/release")
    until(stopped)
elif scenario == "never":
    reset(hold())
    advance(20)
    until(stopped)
elif scenario == "full":
    # Room for two connections, of which the held one keeps one.
    with connect() as other:
        stream = other.makefile("rb")

        def on_other():
            other.sendall(request("/turns"))
            return int(read(stream))

        holder = connect()
        holder.sendall(request("/hold"))
        until(lambda: on_other() > 0)
        reset(holder)
        before = on_other()
        until(lambda: on_other() > before + 10)

        def refused():
            try:
                with connect() as third:
                    third.sendall(request("/more"))
                    return third.recv(1) == b""
            except (ConnectionError, ssl.SSLError):
                return True

        assert refused()
        until(lambda: not refused())
elif scenario == "shutdown":
    reset(hold())
    advance(20)
    ask("/shutdown")
elif scenario == "left":
    reset(hold())
    advance(20)
else:
    raise ValueError(scenario)
if scenario not in ("shutdown", "left"):
    counted = []

    def is_counted():
        # The server may not have freed the last connection's place yet.
        try:
            counted.append(turns())
        except (ConnectionError, ssl.SSLError):
            return False
        return True

    until(is_counted)
    print(counted[0])

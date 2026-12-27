# Clients at the moment a server stops: PORT CA True|False idle|sent|racing.
# Prints "ready" when the server may stop, and "done" when every connection
# has ended as it should. The sockets stay open until standard input ends.
import socket, ssl, sys, threading

port, ca, secure, mode = int(sys.argv[1]), sys.argv[2], sys.argv[3] == "True", sys.argv[4]
# Answered after the whole request was read, so the connection stays open.
REQUEST = b"GET /add/0 HTTP/1.1\r\nHost: x\r\n\r\n"


def connect(handshake=True):
    raw = socket.create_connection(("127.0.0.1", port), timeout=8)
    raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    if not secure or not handshake:
        return raw
    # An end without close_notify is an error.
    return ssl.create_default_context(cafile=ca).wrap_socket(
        raw, server_hostname="localhost", suppress_ragged_eofs=False
    )


def whole(answer):
    head, separator, body = answer.partition(b"\r\n\r\n")
    return separator and f"Content-Length: {len(body)}".encode() in head.split(b"\r\n") and body


def answered(client):
    """True for a whole answer, False if the connection ended before one."""
    got = b""
    while not whole(got):
        try:
            more = client.recv(4096)
        except (ConnectionError, ssl.SSLError):
            if mode != "racing":
                raise
            more = b""
        if not more:
            assert not got, f"cut off after {got!r}"
            return False
        got += more
    assert got.startswith(b"HTTP/1.1 200 "), got
    return True


def ask(client):
    client.sendall(REQUEST)
    return answered(client)


def race(client):
    try:
        while ask(client):
            pass
    except (ConnectionError, ssl.SSLError):
        pass  # The request could not be sent.
    except BaseException as error:
        problems.append(repr(error))


problems = []
silent = []
if mode == "idle":
    # These never send a request, and the last no TLS handshake either. The
    # answers to later connections show that the server has accepted them.
    silent = [connect(), connect(handshake=False)]
clients = [connect() for _ in range(12)]
for client in clients:
    assert ask(client)
if mode == "idle":
    clients += silent
elif mode == "sent":
    for client in clients:
        client.sendall(REQUEST)
else:
    threads = [threading.Thread(target=race, args=(client,)) for client in clients]
    for thread in threads:
        thread.start()
print("ready", flush=True)
if mode == "racing":
    for thread in threads:
        thread.join()
    assert not problems, problems
else:
    for client in clients:
        if mode == "sent":
            assert answered(client), "a request sent before the stop went unanswered"
        end = client.recv(1)
        # A server that has not shaken hands ends the stream or sends an alert.
        assert end == b"" or (secure and not isinstance(client, ssl.SSLSocket)), end
print("done", flush=True)
sys.stdin.read()

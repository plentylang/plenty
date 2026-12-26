# `std.http.websocket.session`

`import std.http.websocket.session` implements the WebSocket protocol of
[RFC 6455](https://www.rfc-editor.org/rfc/rfc6455) without I/O. You pass it
the bytes received and it reports messages; you write the bytes it encodes.
[`std.http.websocket`](websocket.md) and the
[actor HTTP server](actor-http-sockets.md) are both built on it. Use it
directly for another transport or event loop, or to test protocol handling
without sockets.

## Configuration

`config()` returns the defaults.

| Field | Default | Meaning |
|---|---|---|
| `max_frame` | 65536 | Largest frame payload received |
| `max_message` | 1048576 | Largest message received, after joining its frames |
| `subprotocol` | `Nothing` | The subprotocol to offer as a client, or accept as a server |

Both limits are `Positive[i64]`.

## Receiving

`session(&config, client)` returns `Result[Session, SessionError]` for a
connection whose handshake is complete. `client` is this side's role.

`feed(source: &[u8], out: &mut Bytes)` returns
`Result[(i64, Step), SessionError]`: how many bytes it used and what they
completed. Feed the rest again until the step is `More`.

| Step | Meaning |
|---|---|
| `More` | Every byte was used and nothing is complete |
| `Message(Text)`, `Message(Binary)` | `out` ends with the whole message |
| `Message(Close(code))` | The peer closed; `out` ends with its reason. The code is 1005 when it gave none |
| `Ping` | Answer with a pong carrying `control()` |
| `Pong` | `control()` is the payload |

`out` holds a partial message between calls, so leave it alone until the
message completes. After an error it keeps only what it held before the
message, the session has failed, and `close_code(&error)` is the code to
report to the peer, or 0 when there is none.

To avoid a copy, read up to `wanted()` payload bytes directly into `out` and
call `received(&mut out, count)` instead of `feed`.

A session holds at most one frame header and one control payload. Message
bytes stay in the caller's buffer.

## Closing

| Method | Meaning |
|---|---|
| `closed()` | Record that this side sent its close. Messages are discarded until the peer's close |
| `is_close_owed()` | The peer closed first and has not been answered |
| `has_sent_close()` | `closed` was called; send nothing more |
| `fail()` | End the session, for example when the transport is lost |
| `is_open()` | Messages can be sent |
| `is_done()` | The closing handshake finished or the session failed |
| `is_idle()` | No frame or message is partly received |

## Sending

These functions append to a caller's `Bytes` and return
`Result[(), SessionError]`. `key` is a client's fresh random four-byte
masking key, or empty for a server.

| Function | Appends |
|---|---|
| `append_header(&mut out, opcode, length, &key, last)` | The header of a frame with `length` payload bytes |
| `append_masked(&mut out, &source, at, &key)` | Payload that starts at offset `at` of its frame |
| `append_control(&mut out, opcode, &payload, &key)` | A ping or pong with at most 125 bytes |
| `append_close(&mut out, code, &reason, &key)` | A close. Code 1005 sends none |

`header_size(length)` is the size of a server's frame header. The opcodes are
the constants `op_continuation`, `op_text`, `op_binary`, `op_close`,
`op_ping` and `op_pong`.

The session does not generate masking keys, check that outgoing text is
UTF-8, or enforce the order of frames sent; that is the caller's part.

## Handshake

| Function | Result |
|---|---|
| `refusal(&head)` | Why a request is not a handshake: the status to refuse it with, or 0 |
| `refusal_head(status)` | The response head for that refusal |
| `choose(&head, &config)` | The subprotocol to agree on, if any |
| `accept_head(&head, &subprotocol)` | The `101` head that accepts the request |
| `accept_key(&key)` | The `Sec-WebSocket-Accept` value for a key |

`has_token` and `only` read the comma-separated and single-valued header fields
that a client needs to check a server's answer.

## Errors

| `SessionError` | Meaning |
|---|---|
| `Allocation(AllocError)` | A buffer could not grow |
| `Protocol` | The peer broke the framing rules |
| `TooLarge` | A frame or message over its limit |
| `InvalidText` | Text that is not UTF-8 |
| `OutOfRange` | A close code, reason or control payload that may not be sent |
| `Closed` | The session has finished |
| `Http(HttpError)` | The handshake's HTTP head is unusable |

## Acknowledgements

- [RFC 6455](https://www.rfc-editor.org/rfc/rfc6455) defines the protocol.
- [wsproto](https://python-hyper.org/projects/wsproto/en/stable/) is a design
  precedent for a WebSocket implementation without I/O.

# `std.actor.webapp.wire`

Phoenix channel frames, serializer version 2, as pure functions over bytes.
`std.actor.webapp` uses them; use them directly to write a client or another
transport. The published `phoenix.js` reads and writes the same bytes.

```plenty
import std.actor.webapp.wire
from std.actor.webapp.wire import Payload, WireError
from std.bytes import BytesError
from std.json import Json

def main() -> Result[(), WireError | BytesError | IoError]:
    limits = std.actor.webapp.wire.limits()
    source = b"[\"1\",\"2\",\"room:lobby\",\"new_msg\",{\"body\":\"hi\"}]"
    message = std.actor.webapp.wire.decode_text(source, &limits)?
    print(message.topic, message.event)?
    done = Payload.Json(Json.Null)
    frame = std.actor.webapp.wire.reply(message.join_ref, message.ref, &message.topic, "ok", &done, &limits)?
    print(frame.data.to_text()?)?
    Ok(())
```
```output
room:lobby new_msg
["1","2","room:lobby","phx_reply",{"status":"ok","response":null}]
```

## Decoding

```text
decode_text(source: &[u8], bounds: &Limits) -> Result[Message, WireError]
decode_binary(source: &[u8], bounds: &Limits) -> Result[Message, WireError]
```

Both read what a client sends. `Message` has `join_ref` and `ref`, each
`Option[str]`, `topic` and `event`, each `str`, and `payload`, which is
`Payload.Json(Json)` or `Payload.Binary(Bytes)`.

- A text frame is exactly `[join_ref, ref, topic, event, payload]`. The refs
  are strings or null; the payload is any JSON value.
- A binary frame is `0`, the byte lengths of `join_ref`, `ref`, `topic` and
  `event`, those four fields, and the payload. An empty ref is absent.
- Repeated object keys in a payload are an error.

## Encoding

```text
push(join_ref: &str, topic: &str, event: &str, payload: &Payload, bounds: &Limits) -> Result[Frame, WireError]
reply(join_ref: Option[str], ref: Option[str], topic: &str, status: &str, response: &Payload, bounds: &Limits) -> Result[Frame, WireError]
broadcast(topic: &str, event: &str, payload: &Payload, bounds: &Limits) -> Result[Frame, WireError]
ending(join_ref: &str, topic: &str, event: &str, payload: &[u8], bounds: &Limits) -> Result[Frame, WireError]
```

`Frame` has `binary: bool` and `data: Bytes`; a JSON payload gives a text
frame. `push` addresses one join, and `phoenix.js` drops it if the client has
rejoined since. `broadcast` carries no refs, so one frame serves every client.
`ending` makes `phx_close` or `phx_error`, whose `ref` repeats the `join_ref`;
its payload is encoded JSON.

`push_encoded`, `reply_encoded` and `broadcast_encoded` take the payload as
`&[u8]` holding JSON. The bytes are copied into the frame unread: the caller
guarantees that they are one valid JSON value.

## Limits

`limits()` returns `max_message` 65536, the bytes of a whole frame, and
`max_depth` 32, the nesting inside a payload. Both apply in each direction.
`max_values` 1024 limits the JSON values in a received payload, counting lists,
objects and everything in them, but not keys. A parsed value can take hundreds
of bytes, so `decode_text` counts them before it parses anything.
`without_payload` decodes the rest of a frame that `decode_text` found
`TooComplex`, with `null` for its payload, so that a server can answer it.
A topic, event, ref or status holds at most `max_field`, 255, bytes in either
form, because a binary frame stores each length in one byte. The exceptions
are `decode_text` and a JSON `reply`, which take any topic that fits the frame,
so that a server can refuse a topic that is too long by name.

## Errors

| `WireError` | Cause |
|---|---|
| `Json(JsonError)` | Text that is not one JSON document |
| `TooComplex` | Text with more values or deeper nesting than `Limits` allows |
| `Shape` | JSON that is not the five-element array |
| `Truncated` | A binary frame that ends inside its header |
| `UnknownKind(u8)` | A binary frame that is not a client push |
| `InvalidText` | A binary frame's field that is not UTF-8 |
| `FieldTooLong` | A field over `max_field` |
| `TooLarge` | A frame over `max_message` |
| `Allocation(AllocError)` | Allocation failed |

## Reserved names

`event_join`, `event_leave`, `event_reply`, `event_error`, `event_close` and
`event_heartbeat` are the protocol's events. Heartbeats use the topic
`topic_control`.

## Acknowledgements

The format is that of [Phoenix](https://github.com/phoenixframework/phoenix),
by Chris McCord and contributors, under the MIT license. The test vectors were
produced by its JavaScript client's serializer.

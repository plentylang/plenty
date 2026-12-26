// Writes phoenix_vectors.txt with the serializer published in phoenix.js:
//   node vectors.mjs PHOENIX_CHECKOUT > phoenix_vectors.txt
// "client" lines hold messages phoenix.js encoded. "server" lines hold frames
// built here, after checking that phoenix.js decodes them to the same fields.
import {readFileSync} from "node:fs"
import {deepStrictEqual} from "node:assert"

const root = `${process.argv[2]}/assets/js/phoenix`
// The sources import one another without extensions, which node rejects.
const source = readFileSync(`${root}/serializer.js`, "utf8")
  .replace(/import \{[^}]*\} from "\.\/constants"/, `const CHANNEL_EVENTS = {reply: "phx_reply"}`)
const serializer = (await import(`data:text/javascript,${encodeURIComponent(source)}`)).default

const hex = data => Buffer.from(data).toString("hex")
const optional = value => value === null || value === undefined ? "-" : hex(value)
const bytes = (...values) => Uint8Array.from(values).buffer
const isBinary = payload => payload instanceof ArrayBuffer
const payloadFields = payload => isBinary(payload) ?
  ["binary", hex(payload)] : ["json", hex(JSON.stringify(payload))]

const long = "é".repeat(127) + "x"
const client = [
  // Messages as Channel and Socket build them; a heartbeat has no join_ref.
  {join_ref: "1", ref: "1", topic: "room:lobby", event: "phx_join", payload: {}},
  {topic: "phoenix", event: "heartbeat", payload: {}, ref: "2"},
  {join_ref: "1", ref: "3", topic: "room:lobby", event: "phx_leave", payload: {}},
  {join_ref: "1", ref: "4", topic: "room:é😀", event: "new_msg",
    payload: {body: "naïve \"quoted\"\n\u2028\u0001", list: [1, -2.5, null, true], nested: {"": []}}},
  {join_ref: "1", ref: "5", topic: "t", event: "e", payload: [1, 2]},
  {join_ref: "1", ref: "6", topic: "t", event: "e", payload: "text"},
  {join_ref: "1", ref: "7", topic: long, event: long, payload: 0},
  {join_ref: "1", ref: "8", topic: "room:lobby", event: "upload", payload: bytes(1, 2, 0, 255)},
  {join_ref: "10", ref: "1000", topic: "room:é😀", event: "é", payload: bytes()},
  {join_ref: long, ref: long, topic: long, event: long, payload: bytes(7)},
  {join_ref: undefined, ref: undefined, topic: "t", event: "e", payload: bytes(9)},
]
for(const message of client){
  serializer.encode(message, wire => {
    const kind = typeof wire === "string" ? "decode_text" : "decode_binary"
    console.log(["client", kind, hex(wire), optional(message.join_ref), optional(message.ref),
      hex(message.topic), hex(message.event), ...payloadFields(message.payload)].join("\t"))
  })
}

const encoder = new TextEncoder()
function binary(kind, fields, data){
  const encoded = fields.map(field => encoder.encode(field))
  return new Uint8Array([kind, ...encoded.map(field => field.length),
    ...encoded.flatMap(field => [...field]), ...new Uint8Array(data)]).buffer
}
const server = [
  {operation: "push", join_ref: "1", topic: "room:lobby", event: "joined", payload: {status: "connected"}},
  {operation: "push", join_ref: "1", topic: "room:lobby", event: "file", payload: bytes(0, 255, 10)},
  {operation: "push", join_ref: long, topic: long, event: long, payload: bytes()},
  {operation: "reply", join_ref: "1", ref: "2", topic: "room:lobby", event: "ok", payload: {}},
  {operation: "reply", join_ref: null, ref: "9", topic: "phoenix", event: "ok", payload: {}},
  {operation: "reply", join_ref: "1", ref: "2", topic: "room:é", event: "error", payload: {reason: "é\"\\"}},
  {operation: "reply", join_ref: "1", ref: "2", topic: "room:lobby", event: "ok", payload: bytes(1, 2)},
  {operation: "broadcast", topic: "room:lobby", event: "new_msg", payload: {body: "hi", n: [1, {}]}},
  {operation: "broadcast", topic: "room:lobby", event: "new_msg", payload: bytes(1)},
]
for(const {operation, join_ref = null, ref = null, topic, event, payload} of server){
  const isReply = operation === "reply"
  const body = isReply ? {status: event, response: payload} : payload
  const name = isReply ? "phx_reply" : event
  const wire = !isBinary(payload) ? JSON.stringify([join_ref, ref, topic, name, body]) :
    operation === "push" ? binary(0, [join_ref, topic, event], payload) :
    isReply ? binary(1, [join_ref, ref, topic, event], payload) : binary(2, [topic, event], payload)
  serializer.decode(wire, decoded => deepStrictEqual(decoded, {join_ref, ref, topic, event: name, payload: body}))
  console.log(["server", operation, optional(join_ref), optional(ref), hex(topic), hex(event),
    ...payloadFields(payload), isBinary(payload) ? "binary" : "text", hex(wire)].join("\t"))
}

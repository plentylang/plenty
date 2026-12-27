// A stand-in for std.actor.webapp's live pages, for testing the browser client
// without a Plenty server. It serves one page and speaks Phoenix's channel
// protocol; the test decides every reply, so it can also misbehave.
"use strict"
const crypto = require("node:crypto")
const fs = require("node:fs")
const http = require("node:http")
const path = require("node:path")

const ASSETS = path.join(__dirname, "../../stdlib/std/actor/webapp/assets")
require(path.join(ASSETS, "live.js"))
const {render} = globalThis.PlentyLive.tree

const POLICY = "default-src 'none'; script-src 'self'; connect-src 'self'; " +
  "require-trusted-types-for 'script'; trusted-types plenty-live"

function frame(opcode, data){
  const body = Buffer.from(data)
  const head = body.length < 126 ? Buffer.from([0x80 | opcode, body.length]) : Buffer.alloc(4)
  if(body.length >= 126){
    if(body.length > 0xffff){ throw new Error("frame too large for the fake server") }
    head[0] = 0x80 | opcode
    head[1] = 126
    head.writeUInt16BE(body.length, 2)
  }
  return Buffer.concat([head, body])
}

class FakeServer {
  constructor(){
    this.tree = {s: [""], d: []}
    this.script = "" // served as /page.js, before live pages start
    this.sockets = new Set()
    this.reset()
    this.http = http.createServer((request, response) => this.serve(request, response))
    this.http.on("upgrade", (request, socket) => this.accept(request, socket))
  }

  reset(){
    this.joins = [] // payloads
    this.events = []
    this.requests = []
    this.connections = 0
    this.refuse = false // refuse new connections
    this.onJoin = () => ["ok", {rendered: this.tree}]
    this.onEvent = () => ["ok", {}] // null: no reply; or a promise
  }

  async listen(){
    await new Promise(resolve => this.http.listen(0, "127.0.0.1", resolve))
    this.origin = `http://127.0.0.1:${this.http.address().port}`
  }

  close(){
    this.drop()
    this.http.closeAllConnections()
    return new Promise(resolve => this.http.close(resolve))
  }

  serve(request, response){
    this.requests.push(request.url)
    const file = {"/phoenix.js": "phoenix.min.js", "/live.js": "live.js"}[request.url]
    const script = file ? fs.readFileSync(path.join(ASSETS, file)) : request.url === "/page.js" ? this.script : null
    response.setHeader("Content-Type", script === null ? "text/html; charset=utf-8" : "text/javascript")
    response.setHeader("Content-Security-Policy", POLICY)
    response.end(script ?? `<!doctype html><title>${request.url}</title>` +
      "<script defer src=\"/phoenix.js\"></script><script defer src=\"/live.js\" data-socket=\"/live\"></script>" +
      "<script defer src=\"/page.js\"></script>" +
      `<div data-live="page1" data-session="token1">${render(this.tree)}</div>`)
  }

  accept(request, socket){
    const key = request.headers["sec-websocket-key"]
    const accept = crypto.createHash("sha1").update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64")
    if(this.refuse || !request.url.startsWith("/live/websocket?")){ return socket.destroy() }
    socket.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`)
    this.connections++
    this.sockets.add(socket)
    socket.on("close", () => this.sockets.delete(socket))
    socket.on("error", () => {})
    let buffer = Buffer.alloc(0)
    socket.on("data", data => {
      buffer = Buffer.concat([buffer, data])
      for(;;){
        if(buffer.length < 6){ return }
        const short = buffer[1] & 0x7f
        const start = short === 126 ? 4 : 2
        const length = short === 126 ? buffer.readUInt16BE(2) : short
        if(buffer.length < start + 4 + length){ return }
        const mask = buffer.subarray(start, start + 4)
        const body = Buffer.from(buffer.subarray(start + 4, start + 4 + length)).map((b, i) => b ^ mask[i % 4])
        const opcode = buffer[0] & 0xf
        buffer = buffer.subarray(start + 4 + length)
        if(opcode === 8){ return socket.end(frame(8, body)) }
        if(opcode === 1){ this.receive(socket, JSON.parse(body.toString())) }
      }
    })
  }

  receive(socket, [joinRef, ref, topic, event, payload]){
    const reply = answer => answer instanceof Promise ? answer.then(reply) : answer &&
      this.send(socket, [joinRef, ref, topic, "phx_reply", {status: answer[0], response: answer[1]}])
    if(event === "phx_join"){
      socket.joinRef = joinRef
      this.joins.push({topic, payload})
      reply(this.onJoin(payload))
    } else if(event === "event"){
      this.events.push(payload)
      reply(this.onEvent(payload))
    } else {
      reply(["ok", {}])
    }
  }

  send(socket, message){ socket.write(frame(1, JSON.stringify(message))) }

  // Sends a channel event to every joined page.
  push(event, payload){
    for(const socket of this.sockets){ this.send(socket, [socket.joinRef, null, "lv:page1", event, payload]) }
  }

  // Loses every connection without a closing handshake.
  drop(){ this.sockets.forEach(socket => socket.destroy()) }
}

module.exports = {FakeServer}

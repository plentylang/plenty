// The vendored phoenix.js in a real browser, against std.actor.webapp. Opt-in:
// PLENTY_BROWSER_TESTS=1 node --test tests/webapp/channels.browser.js
"use strict"
const assert = require("node:assert/strict")
const crypto = require("node:crypto")
const fs = require("node:fs")
const path = require("node:path")
const {after, afterEach, before, beforeEach, describe, test} = require("node:test")
const {Browser, skipReason} = require("./browser.js")
const {Program} = require("./program.js")

const PHOENIX = fs.readFileSync(path.join(__dirname, "../../stdlib/std/actor/webapp/assets/phoenix.min.js"), "utf8")
const SECRET = "0123456789abcdef0123456789abcdef" // the fixture's

// A std.actor.webapp.token, by its documented layout.
function token(payload, {purpose = "socket", seconds = 60} = {}){
  const content = Buffer.concat([Buffer.alloc(9), Buffer.from(payload)])
  content[0] = 1
  content.writeBigInt64BE(BigInt(Math.floor(Date.now() / 1000) + seconds), 1)
  const tag = crypto.createHmac("sha256", SECRET).update("std.actor.webapp.token\0")
    .update(Buffer.from([purpose.length])).update(purpose).update(content).digest()
  return Buffer.concat([content, tag]).toString("base64url")
}

describe("phoenix.js and the channel server", {skip: skipReason()}, () => {
  let program, server, browser, page

  before(async () => {
    program = new Program("tests/fixtures/actor_webapp/channels.plenty",
      source => source.replace("# SETTINGS", 'settings.allow_anonymous("room:open").unwrap()'))
    server = await program.start()
    browser = await Browser.launch()
  })
  after(async () => {
    await browser?.close()
    await server?.stop()
    program?.remove()
  })
  beforeEach(async () => {
    page = await browser.page()
    await page.open(`${server.origin}/`)
    await page.until("document.readyState === 'complete' && location.protocol === 'http:'")
    await page.run(`${PHOENIX};
      window.log = []
      window.open = options => {
        window.socket = new Phoenix.Socket("/socket", {reconnectAfterMs: () => 50, rejoinAfterMs: () => 50, ...options})
        socket.onOpen(() => log.push("open"))
        socket.connect()
      }
      window.join = topic => {
        const channel = socket.channel(topic, {})
        channel.on("welcome", () => log.push(topic + " welcome"))
        channel.onClose(() => log.push(topic + " closed"))
        channel.join().receive("ok", () => log.push(topic + " ok"))
          .receive("error", ({reason}) => { log.push(topic + " " + reason); channel.leave() })
        return channel
      }
      window.ask = (channel, payload) => new Promise((resolve, reject) => channel.push("echo", payload)
        .receive("ok", resolve).receive("error", reject).receive("timeout", () => reject(new Error("timeout"))));
      0`)
  })
  afterEach(() => page.close())

  const logged = entry => page.until(`log.includes(${JSON.stringify(entry)})`)

  test("a channel joins, gets a push, replies and leaves", async () => {
    await page.run("open(); window.room = join('room:open'); 0")
    await logged("room:open ok")
    await logged("room:open welcome")
    assert.deepEqual(await page.run("ask(room, {text: 'h\\u00e9 \\u{1f600}', n: [1, null]})"),
      {text: "h\u00e9 \u{1f600}", n: [1, null]})
    assert.equal(await page.run("ask(room, {text: 'x'.repeat(60000)}).then(r => r.text.length)"), 60000)
    await page.run("room.leave().receive('ok', () => log.push('left')); 0")
    await logged("left")
    await logged("room:open closed")
    // The connection stays, and the topic can be joined again.
    await page.run("log.length = 0; window.room = join('room:open'); 0")
    await logged("room:open ok")
    assert.deepEqual(await page.run("ask(room, {n: 2})"), {n: 2})
    assert.equal(await page.run("log.includes('open')"), false)
  })

  test("heartbeats are answered", async () => {
    await page.run(`window.beats = 0
      open({heartbeatIntervalMs: 100})
      socket.onMessage(m => { if(m.topic === "phoenix" && m.payload.status === "ok") beats++; return m })
      join("room:open"); 0`)
    await page.until("beats >= 3")
    assert.equal(await page.run("log.filter(e => e === 'open').length"), 1)
  })

  test("a refused topic leaves the others working", async () => {
    await page.run("open(); window.room = join('room:open'); join('room:private'); join('elsewhere'); 0")
    await logged("room:open ok")
    await logged("room:private unauthorized")
    await logged("elsewhere unauthorized")
    assert.deepEqual(await page.run("ask(room, {n: 1})"), {n: 1})
  })

  test("authToken identifies the client", async () => {
    await page.run(`open({authToken: ${JSON.stringify(token("ada"))}}); window.room = join("room:private"); join("elsewhere"); 0`)
    await logged("room:private ok")
    assert.deepEqual(await page.run("ask(room, {n: 1})"), {n: 1})
    await page.until("log.some(e => e.startsWith('elsewhere '))")
    assert.equal(await page.run("log.includes('elsewhere ok')"), false)
  })

  test("an expired authToken connects but cannot join", async () => {
    await page.run(`open({authToken: ${JSON.stringify(token("ada", {seconds: -5}))}}); join("room:private"); 0`)
    await page.until("log.some(e => e.startsWith('room:private '))")
    assert.equal(await page.run("log.includes('room:private ok')"), false)
    assert.equal(await page.run("log.includes('open')"), true)
  })

  test("a token for another purpose cannot connect", async () => {
    await page.run(`window.failures = 0
      open({authToken: ${JSON.stringify(token("ada", {purpose: "page"}))}})
      socket.onError(() => failures++); 0`)
    await page.until("failures >= 2")
    assert.equal(await page.run("log.includes('open')"), false)
    await page.run("socket.disconnect(); 0")
  })

  test("a dropped connection is replaced and its channels rejoined", async () => {
    await page.run("open(); window.room = join('room:open'); 0")
    await logged("room:open ok")
    await page.run("log.length = 0; socket.conn.close(3000, 'dropped'); 0")
    await logged("open")
    await logged("room:open welcome")
    assert.deepEqual(await page.run("ask(room, {n: 1})"), {n: 1})
  })
})

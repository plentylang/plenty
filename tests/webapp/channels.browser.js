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
    await prepare(page)
  })
  afterEach(() => page.close())

  async function prepare(page){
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
      window.ask = (channel, payload, event = "echo") => new Promise((resolve, reject) => channel.push(event, payload)
        .receive("ok", resolve).receive("error", reject).receive("timeout", () => reject(new Error("timeout"))));
      0`)
  }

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
    assert.equal(await page.run("ask(room, {}, 'who')"), "ada")
    await page.until("log.some(e => e.startsWith('elsewhere '))")
    assert.equal(await page.run("log.includes('elsewhere ok')"), false)
  })

  test("an expired authToken connects but cannot join", async () => {
    await page.run(`open({authToken: ${JSON.stringify(token("ada", {seconds: -5}))}}); join("room:private"); 0`)
    await page.until("log.some(e => e.startsWith('room:private '))")
    assert.equal(await page.run("log.includes('room:private ok')"), false)
    assert.equal(await page.run("log.includes('open')"), true)
  })

  test("an authToken that expires ends no connection but admits no new one", async () => {
    const seconds = 3
    await page.run(`window.expiry = Date.now() + ${(seconds + 1) * 1000}
      open({authToken: ${JSON.stringify(token("ada", {seconds}))}}); window.room = join("room:private"); 0`)
    await logged("room:private ok")
    await page.until("Date.now() > expiry")
    assert.deepEqual(await page.run("ask(room, {n: 1})"), {n: 1})
    await page.run("log.length = 0; socket.conn.close(3000, 'dropped'); 0")
    await logged("open")
    await page.until("log.some(e => e.startsWith('room:private '))")
    assert.equal(await page.run("log.includes('room:private ok')"), false)
  })

  test("topics and payloads carry any text, up to 255 bytes of topic", async () => {
    const accents = "room:open/caf\u00e9 \u65e5\u672c \u{1f600} \"quoted\\"
    const longest = "room:open/" + "\u00e9".repeat(122) + "x" // 255 bytes
    assert.equal(Buffer.byteLength(longest), 255)
    await page.run(`open(); window.rooms = [${JSON.stringify(accents)}, ${JSON.stringify(longest)}].map(join); 0`)
    for(const [index, topic] of [accents, longest].entries()){
      await logged(`${topic} ok`)
      await logged(`${topic} welcome`)
      const payload = {"cl\u00e9 \u{1f600}": "\u2028\u0000\u007f<\/script>\ud83d\ude00", deep: [[["\u05d0"]]]}
      assert.deepEqual(await page.run(`ask(rooms[${index}], ${JSON.stringify(payload)})`), payload)
    }
  })

  test("a topic over 255 bytes is refused and the connection stays", async () => {
    await page.run(`open(); window.room = join("room:open")
      window.refused = null
      const long = socket.channel("room:open" + "x".repeat(247), {}) // 256 bytes
      long.join().receive("error", reply => { refused = reply; long.leave() }); 0`)
    await logged("room:open ok")
    await page.until("refused !== null")
    assert.equal(await page.run("typeof refused.reason"), "string")
    assert.deepEqual(await page.run("ask(room, {n: 1})"), {n: 1})
    assert.equal(await page.run("log.filter(e => e === 'open').length"), 1)
  })

  test("binary payloads go both ways", async () => {
    await page.run("open(); window.room = join('room:open'); 0")
    await logged("room:open ok")
    assert.deepEqual(await page.run("ask(room, new Uint8Array([0, 255, 10, 34]).buffer).then(r => [...new Uint8Array(r)])"),
      [0, 255, 10, 34])
  })

  test("a broadcast reaches both users of a topic", async () => {
    const other = await browser.page()
    try {
      await prepare(other)
      for(const p of [page, other]){
        await p.run(`open(); window.room = join("room:open"); window.heard = []
          room.on("shout", m => heard.push(m)); 0`)
        await p.until("log.includes('room:open ok')")
      }
      await page.run("room.push('shout', {text: '\u00e9'}); 0")
      for(const p of [page, other]){
        await p.until("heard.length === 1")
        assert.deepEqual(await p.run("heard"), [{text: "\u00e9"}])
      }
    } finally {
      await other.close()
    }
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

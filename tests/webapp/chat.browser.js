// examples/actor_chat.plenty with real browser pages. Opt-in:
// PLENTY_BROWSER_TESTS=1 node --test tests/webapp/chat.browser.js
"use strict"
const assert = require("node:assert/strict")
const {after, afterEach, before, beforeEach, describe, test} = require("node:test")
const {Browser, skipReason, until} = require("./browser.js")
const {Program, withDocumentedPolicy} = require("./program.js")

const SECRET = "the browser tests' own secret, 32 bytes or more"
// The same program on several workers, so that visitors land on different ones.
function onFourThreads(source){
  const changed = source.replace(/webapp\.serve\((.*), Nothing\)\?/, "webapp.serve_parallel($1, 4, Nothing)?")
  assert.notEqual(changed, source)
  return changed
}

const connected = "document.getElementById('status')?.textContent === 'Connected'"
const messages = "[...document.querySelectorAll('#messages li')].map(e => `${e.querySelector('b').textContent}: ${e.lastChild.textContent}`)"

for(const [name, edit] of [["one thread"], ["four threads and the documented policy", source => withDocumentedPolicy(onFourThreads(source))]]){
describe(`the chat example on ${name}`, {skip: skipReason()}, () => {
  let program, server, browsers, pages, expected

  before(async () => {
    program = new Program("examples/actor_chat.plenty", edit)
    server = await program.start({PORT: "0", SECRET})
    // Cookies are per browser, so each visitor needs one.
    browsers = [await Browser.launch(), await Browser.launch()]
  })
  after(async () => {
    for(const browser of browsers || []){ await browser.close() }
    await server?.stop("SIGTERM")
    program?.remove()
  })
  beforeEach(() => { pages = []; expected = [] })
  afterEach(async () => {
    const surprises = pages.flatMap(page => page.errors)
      .filter(e => !e.includes("favicon") && !expected.some(x => e.includes(x)))
    for(const page of pages){
      await page.send("Network.clearBrowserCookies")
      await page.close()
    }
    assert.deepEqual(surprises, [])
  })

  async function visit(browser, path = "/"){
    const page = await browser.page()
    pages.push(page)
    await page.open(server.origin + path)
    await page.until("document.readyState === 'complete' && location.protocol === 'http:'")
    return page
  }

  async function login(browser, name){
    const page = await visit(browser)
    await page.click("input[name=name]")
    await page.type(name)
    await page.click("button")
    await page.until(connected)
    return page
  }

  async function say(page, text){
    await page.click("#send input")
    await page.type(text)
    await page.click("#send button")
  }

  const people = "[...document.querySelectorAll('#people li')].map(e => e.textContent).join()"
  const here = names => `${people} === ${JSON.stringify(names)}`
  async function leave(page){
    pages.splice(pages.indexOf(page), 1)
    await page.close()
  }

  test("everybody sees who is here, with one entry for each person", async () => {
    const ann = await login(browsers[0], "Ann")
    await ann.until(here("Ann"))
    const bob = await login(browsers[1], "Bob <b>")
    for(const page of [ann, bob]){ await page.until(here("Ann,Bob <b>")) }

    const second = await visit(browsers[0], "/chat")
    for(const page of [ann, bob, second]){ await page.until(here("Ann (2 tabs),Bob <b>")) }
    await leave(second)
    for(const page of [ann, bob]){ await page.until(here("Ann,Bob <b>")) }
    await ann.click("form[action='/logout'] button")
    await bob.until(here("Bob <b>"))
  })

  test("after a restart everybody is here again", async () => {
    expected = ["WebSocket"]
    const all = [await login(browsers[0], "Ann"), await visit(browsers[0], "/chat"), await login(browsers[1], "Bob")]
    for(const page of all){
      await page.until(here("Ann (2 tabs),Bob"))
      await page.run("window.same = true; 0")
    }
    const port = String(server.port)
    assert.equal(await server.stop("SIGTERM"), 0)
    for(const page of all){
      await page.until("document.getElementById('status').textContent === 'Reconnecting'")
      // Only the new server's answer can fill it again.
      await page.run("document.getElementById('people').replaceChildren(); 0")
    }
    server = await program.start({PORT: port, SECRET})
    // phoenix.js reconnects a hidden tab only once it is shown.
    for(const page of all.slice(1)){ await page.until(`${connected} && ${here("Ann,Bob")}`, 30000) }
    await all[0].send("Page.bringToFront")
    for(const page of all){
      await page.until(`${connected} && ${here("Ann (2 tabs),Bob")}`)
      assert.equal(await page.run("window.same"), true)
    }
    await leave(all[2])
    for(const page of all.slice(0, 2)){ await page.until(here("Ann (2 tabs)")) }
  })

  test("the page without a session goes to the login form", async () => {
    const page = await visit(browsers[0], "/chat")
    assert.equal(await page.run("location.pathname"), "/")
    assert.equal(await page.run("document.querySelectorAll('input[name=name]').length"), 1)
  })

  test("the form logs in and its cookie identifies the socket", async () => {
    const page = await login(browsers[0], "Zo\u00eb <b>")
    assert.equal(await page.run("location.pathname"), "/chat")
    assert.equal(await page.run("document.getElementById('name').textContent"), "Zo\u00eb <b>")
    assert.equal(await page.run("document.cookie"), "", "scripts cannot read the session")
  })

  test("the policy blocks inline scripts and lets the page's own files load", async () => {
    const page = await login(browsers[0], "Ada")
    expected = ["Content Security Policy"]
    await page.run(`(() => {
      const script = document.createElement("script")
      script.textContent = "window.injected = true"
      document.body.append(script)
    })()`)
    assert.equal(await page.run("window.injected === undefined"), true)
    assert.equal(await page.run("[...document.styleSheets].some(s => s.href.endsWith('/chat.css') && s.cssRules.length > 0)"), true)
    assert.equal(page.errors.some(e => e.includes("Content Security Policy")), true)
  })

  test("messages and typing reach the other visitor as text", async () => {
    const ada = await login(browsers[0], "Ada")
    const bob = await login(browsers[1], "Bob")
    await say(ada, "<img src=x onerror=alert(1)>")
    for(const page of [ada, bob]){
      await page.until("document.querySelectorAll('#messages li').length === 1")
      assert.deepEqual(await page.run(messages), ["Ada: <img src=x onerror=alert(1)>"])
    }
    await ada.until("document.querySelector('#send input').value === ''")
    await bob.click("#send input")
    await bob.type("h")
    await ada.until("document.getElementById('typing').textContent === 'Bob is typing'")
    assert.equal(await bob.run("document.getElementById('typing').textContent"), "")
  })

  test("a name cannot pass for a message", async () => {
    const page = await login(browsers[0], "Ada: hi")
    await say(page, "Ada: hi")
    await page.until("document.querySelectorAll('#messages li').length === 1")
    assert.deepEqual(await page.run(`(({firstChild, lastChild}) => [firstChild.localName, firstChild.textContent, lastChild.data])(
      document.querySelector("#messages li"))`), ["b", "Ada: hi", "Ada: hi"])
  })

  test("a name must be there and visible", async () => {
    const page = await visit(browsers[0])
    const refused = ["", "  ", "x".repeat(21), "a\nb", "a\0b", "a\u007fb", "a\u0085b", "a\u00adb", "\u200b", "\u202eabc", "\u2800", "\u3164", "\ufeffa"]
    const accepted = [" Ada ", "Zo\u00eb", "x".repeat(20), "O'Neil-Smith Jr."]
    expected = ["422"]
    const statuses = names => page.run(`Promise.all(${JSON.stringify(names)}.map(name =>
      fetch("/login", {method: "POST", body: new URLSearchParams({name}), redirect: "manual"})
        .then(({type, status}) => type === "opaqueredirect" ? "accepted" : status)))`)
    assert.deepEqual(await statuses(refused), refused.map(() => 422))
    assert.deepEqual(await statuses(accepted), accepted.map(() => "accepted"))
  })

  test("a refused message stays in the field with the reason", async () => {
    const page = await login(browsers[0], "Ada")
    await say(page, "x".repeat(501))
    await page.until("document.getElementById('status').textContent === 'a message has 1 to 500 bytes'")
    assert.equal(await page.run("document.querySelector('#send input').value.length"), 501)
    assert.deepEqual(await page.run(messages), [])
  })

  test("logging out ends the session", async () => {
    const page = await login(browsers[0], "Ada")
    await page.click("form[action='/logout'] button")
    await page.until("location.pathname === '/' && document.readyState === 'complete'")
    await page.open(`${server.origin}/chat`)
    await page.until("document.querySelector('input[name=name]') !== null")
    assert.equal(await page.run("location.pathname"), "/")
  })

  test("a user's two tabs both get what either sends", async () => {
    const first = await login(browsers[0], "Ada")
    const second = await visit(browsers[0], "/chat")
    await second.until(connected)
    assert.equal(await second.run("document.getElementById('name').textContent"), "Ada")
    await say(first, "one")
    await second.until("document.querySelectorAll('#messages li').length === 1")
    await say(second, "two")
    for(const page of [first, second]){
      await page.until("document.querySelectorAll('#messages li').length === 2")
      assert.deepEqual(await page.run(messages), ["Ada: one", "Ada: two"])
    }
    // Closing one tab leaves the other in the room.
    await leave(second)
    await say(first, "three")
    await first.until("document.querySelectorAll('#messages li').length === 3")
  })

  test("logging out in one tab logs out the other, and nobody else", async () => {
    const watched = async browser => {
      const page = await visit(browser, "/chat")
      await page.send("Network.enable")
      await page.open(`${server.origin}/chat`)
      await page.until(connected)
      await until("its socket", () => page.opened === 1)
      return page
    }
    const first = await login(browsers[0], "Ada")
    await login(browsers[1], "Bob")
    const second = await watched(browsers[0])
    const bob = await watched(browsers[1])
    await bob.until(here("Ada (2 tabs),Bob (2 tabs)"))

    // phoenix.js does not connect again in a hidden tab.
    await second.send("Page.bringToFront")
    await first.run("document.querySelector(\"form[action='/logout']\").requestSubmit()")
    for(const page of [first, second]){
      await page.until("location.pathname === '/' && document.readyState === 'complete'")
    }
    await bob.until(here("Bob (2 tabs)"))
    assert.equal(second.opened, 2, "one new connection, refused")

    // The cookie is gone from the browser, so no script can join either.
    assert.equal(await second.run(`new Promise(resolve => {
      const socket = new Phoenix.Socket("/socket")
      socket.connect()
      const done = answer => { socket.disconnect(); resolve(answer) }
      socket.channel("room:lobby").join()
        .receive("ok", () => done("joined")).receive("error", ({reason}) => done(reason))
    })`), "unauthorized")

    await say(bob, "anyone?")
    await bob.until("document.querySelectorAll('#messages li').length === 1")
    assert.deepEqual([bob.opened, bob.closed], [1, 0], "the same connection throughout")

    await second.click("input[name=name]")
    await second.type("Ada")
    await second.click("button")
    await second.until(`${connected} && ${here("Ada,Bob (2 tabs)")}`)
    await say(second, "back")
    await bob.until("document.querySelectorAll('#messages li').length === 2")
    assert.deepEqual(await bob.run(messages), ["Bob: anyone?", "Ada: back"])
    await say(bob, "hello")
    await second.until("document.querySelectorAll('#messages li').length === 2")
    assert.deepEqual(await second.run(messages), ["Ada: back", "Bob: hello"])
  })

  test("a logout that the server is too busy for can be tried again", async () => {
    expected = ["503", "WebSocket"]
    const port = String(server.port)
    assert.equal(await server.stop("SIGTERM"), 0)
    // What a server sends that found no room for the disconnect for a second.
    // Mailboxes that are full for that long cannot be arranged reliably here;
    // tests/test_std_actor_webapp_channels.rs does so without a browser.
    const crowded = new Program("examples/actor_chat.plenty", source => {
      const changed = (edit ? edit(source) : source).replace("if post and path == \"/logout\":",
        "$&\n            return Ok(std.actor.webapp.reply.text(503, \"Service Unavailable\\n\")?)\n        $&")
      assert.match(changed, /text\(503/)
      return changed
    })
    try {
      server = await crowded.start({PORT: port, SECRET})
      const ada = await login(browsers[0], "Ada")
      const status = "document.getElementById('status')?.textContent"
      await ada.click("#leave button")
      await ada.until(`${status} === 'Still logged in. Try again.'`)
      // It is true: the page works, and the cookie opens another.
      await say(ada, "still here")
      await ada.until("document.querySelectorAll('#messages li').length === 1")
      const second = await visit(browsers[0], "/chat")
      await second.until(`${connected} && ${here("Ada (2 tabs)")}`)
      await leave(second)

      // The same when no server answers at all.
      assert.equal(await server.stop("SIGTERM"), 0)
      await ada.until(`${status} === 'Reconnecting'`)
      expected.push("ERR_CONNECTION_REFUSED")
      await ada.click("#leave button")
      await ada.until(`${status} === 'Still logged in. Try again.'`)

      server = await program.start({PORT: port, SECRET})
      await ada.until(connected, 30000)
      await ada.click("#leave button")
      await ada.until("location.pathname === '/' && document.readyState === 'complete'")
      await ada.open(`${server.origin}/chat`)
      await ada.until("document.querySelector('input[name=name]') !== null")
    } finally {
      if(server.child.exitCode !== null){ server = await program.start({PORT: port, SECRET}) }
      crowded.remove()
    }
  })

  test("the form stays in place when the notices above it fill", async () => {
    const ada = await login(browsers[0], "Ada")
    await ada.until(here("Ada"))
    const moved = await ada.run(`(() => {
      const top = () => document.getElementById("send").getBoundingClientRect().top
      const [people, typing] = ["people", "typing"].map(id => document.getElementById(id))
      typing.textContent = "Bob is typing"
      const full = top()
      typing.textContent = ""
      people.replaceChildren()
      return full - top()
    })()`)
    assert.equal(moved, 0)
  })

  test("open pages rejoin after the server restarts", async () => {
    const ada = await login(browsers[0], "Ada")
    const bob = await login(browsers[1], "Bob")
    expected = ["WebSocket"]
    const port = String(server.port)
    assert.equal(await server.stop("SIGTERM"), 0)
    for(const page of [ada, bob]){ await page.until("document.getElementById('status').textContent === 'Reconnecting'") }
    server = await program.start({PORT: port, SECRET})
    for(const page of [ada, bob]){ await page.until(connected, 30000) }
    await say(bob, "back")
    await ada.until("document.querySelectorAll('#messages li').length === 1")
    assert.deepEqual(await ada.run(messages), ["Bob: back"])
  })
})
}

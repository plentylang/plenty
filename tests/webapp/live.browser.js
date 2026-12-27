// The live page client in a real browser, against a scripted server. Opt-in:
// PLENTY_BROWSER_TESTS=1 node --test tests/webapp/live.browser.js
"use strict"
const assert = require("node:assert/strict")
const {after, afterEach, before, beforeEach, describe, test} = require("node:test")
const {setTimeout: sleep} = require("node:timers/promises")
const {Browser, skipReason, until} = require("./browser.js")
const {FakeServer} = require("./fake_server.js")

const ROOT = "document.querySelector('[data-live]')"
const $ = selector => `document.querySelector(${JSON.stringify(selector)})`
const node = (s, ...d) => ({s, d})
const html = text => node([text])

describe("live page client", {skip: skipReason()}, () => {
  let browser, server, page, expected

  before(async () => {
    server = new FakeServer()
    await server.listen()
    browser = await Browser.launch()
  })
  after(async () => {
    await browser?.close()
    await server?.close()
  })
  beforeEach(async () => {
    server.reset()
    server.script = ""
    expected = [] // console errors the test provokes on purpose
    page = await browser.page()
  })
  afterEach(async () => {
    await page.close()
    server.drop()
    const surprises = page.errors.filter(e => !expected.some(x => e.includes(x)) && !e.includes("favicon"))
    assert.deepEqual(surprises, [])
  })

  const connected = `${ROOT}?.classList.contains('live-connected')`
  async function open(tree){
    server.tree = tree
    await page.open(`${server.origin}/path?q=1`)
    await page.until(connected)
  }
  // Pushes a difference and waits until the page shows it.
  async function diff(change, shown){
    server.push("diff", {diff: change})
    await page.until(shown)
  }
  const event = index => until(`event ${index}`, () => server.events[index])

  test("the fragment of the address stays in the browser", async () => {
    server.tree = html("<p>x</p>")
    await page.open(`${server.origin}/path?q=1#secret`)
    await page.until(connected)
    assert.equal(server.joins[0].payload.url, "/path?q=1")
  })

  test("joins under a strict content security policy", async () => {
    await open(html("<p>hello</p>"))
    assert.deepEqual(server.joins, [{topic: "lv:page1",
      payload: {session: "token1", url: "/path?q=1"}}])
    assert.equal(await page.run(`${ROOT}.className`), "live-connected")
  })

  test("shows the joined page if it differs from the first render", async () => {
    server.onJoin = () => ["ok", {rendered: html("<p>newer</p>")}]
    await open(html("<p>first</p>"))
    assert.equal(await page.run(`${ROOT}.innerHTML`), "<p>newer</p>")
  })

  test("a click sends its values and applies the reply", async () => {
    await open(node(["<button data-live-click=add data-value-by=2 data-value-item-id=x><i>+</i></button><b>", "</b>"], "1"))
    server.onEvent = () => ["ok", {diff: {p: {0: "3"}}}]
    await page.run(`window.kept = ${$("b")}; 0`)
    await page.click("i")
    assert.deepEqual(await event(0), {type: "click", event: "add", value: {by: "2", "item-id": "x"}})
    await page.until(`${$("b")}.textContent === '3' && ${$("b")} === kept`)
  })

  test("the root is marked as loading until the reply", async () => {
    server.onEvent = () => null
    await open(html("<button data-live-click=slow>x</button>"))
    await page.click("button")
    await page.until(`${ROOT}.className === 'live-connected live-loading'`)
  })

  test("a link's click does not navigate", async () => {
    await open(html("<a href='/other' data-live-click=go>x</a>"))
    await page.click("a")
    await event(0)
    assert.equal(await page.run("location.pathname"), "/path")
  })

  test("typing is debounced and survives the server's answer", async () => {
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.q.toUpperCase(), 1: "seen"}}}]
    await open(node(["<form data-live-change=find><input name=q value=\"", "\" data-live-debounce=80></form><p>", "</p>"], "", "-"))
    await page.run(`${$("input")}.focus()`)
    for(const letter of "abc"){ await page.type(letter) }
    assert.deepEqual(await event(0), {type: "change", event: "find", value: {q: "abc"}})
    await page.until(`${$("p")}.textContent === 'seen'`)
    assert.deepEqual(await page.run(`(({value, selectionStart}) => [value, selectionStart])(${$("input")})`), ["abc", 3])
    assert.equal(server.events.length, 1)
  })

  test("a server value replaces an unfocused field and not a focused one", async () => {
    await open(node(["<input id=a value=\"", "\"><input id=b value=\"", "\"><textarea>", "</textarea><p>", "</p>"], "", "", "t", "0"))
    await page.run(`for(const e of document.querySelectorAll('input, textarea')) e.value = 'mine'; ${$("#a")}.focus()`)
    const values = "[...document.querySelectorAll('input, textarea')].map(e => e.value).join()"
    await diff({p: {3: "1"}}, `${$("p")}.textContent === '1'`)
    assert.equal(await page.run(values), "mine,mine,mine")
    await diff({p: {0: "s", 1: "s", 2: "s", 3: "2"}}, `${$("p")}.textContent === '2'`)
    assert.equal(await page.run(values), "mine,s,s")
  })

  test("a value is held back while a later edit is on its way", async () => {
    server.onEvent = () => null
    await open(node(["<form data-live-change=c><input name=x value=\"", "\"></form><button>b</button><p>", "</p>"], "", "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("new")
    await event(0)
    await page.run(`${$("input")}.blur()`)
    await diff({p: {0: "old", 1: "1"}}, `${$("p")}.textContent === '1'`)
    assert.equal(await page.run(`${$("input")}.value`), "new")
  })

  test("checkboxes, selects and details follow the server's changes only", async () => {
    // Attribute names are chosen by the page, so each is a static alternative.
    const shape = values => html(`<input type=checkbox ${values[0]}><select><option value=a ${values[1]}>a</option>` +
      `<option value=b ${values[2]}>b</option><option value=c>c</option></select><details ${values[3]}><summary>s</summary>d</details><p>${values[4]}</p>`)
    const state = `[${$("input")}.checked, ${$("select")}.value, ${$("details")}.open]`
    await open(shape(["", "selected", "", "", "0"]))
    await page.run(`${$("input")}.checked = true; ${$("select")}.value = 'c'; ${$("details")}.open = true`)
    await diff(shape(["", "selected", "", "", "1"]), `${$("p")}.textContent === '1'`)
    assert.deepEqual(await page.run(state), [true, "c", true])
    await diff(shape(["checked", "", "selected", "open", "2"]), `${$("p")}.textContent === '2'`)
    assert.deepEqual(await page.run(state), [true, "b", true])
    await diff(shape(["", "selected", "", "", "3"]), `${$("p")}.textContent === '3'`)
    assert.deepEqual(await page.run(state), [false, "a", false])
  })

  test("submit sends the fields, and resets only an unchanged form that asks", async () => {
    server.onEvent = () => ["ok", {diff: {p: {0: "1"}}}]
    await open(node(["<form data-live-submit=save data-live-reset><input name=t><input type=checkbox name=c value=1 checked>" +
      "<input type=checkbox name=c value=2 checked><button name=how value=fast>go</button></form><p>", "</p>"], "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("hi")
    await page.click("button")
    assert.deepEqual(await event(0), {type: "submit", event: "save", value: {t: "hi", c: ["1", "2"], how: "fast"}})
    await page.until(`${$("p")}.textContent === '1' && ${$("input")}.value === ''`)
    assert.equal(await page.run("location.pathname"), "/path")

    server.onEvent = () => null
    await page.run(`${$("input")}.focus()`)
    await page.type("one")
    await page.key("Enter", "Enter", "\r")
    await event(1)
    await page.type(" two")
    server.push("diff", {diff: {p: {0: "2"}}})
    await page.until(`${$("p")}.textContent === '2'`)
    assert.equal(await page.run(`${$("input")}.value`), "one two")
  })

  test("a refused event keeps the form, and the page goes on", async () => {
    expected = ["live event save failed"]
    await open(node(["<form data-live-submit=save data-live-reset><input name=t></form><p>", "</p>"], "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("hi")
    await page.run(`window.refused = []; document.addEventListener("live-refused",
      ({target, detail}) => refused.push([target.tagName, detail])); 0`)
    server.onEvent = () => ["error", {reason: "too many values"}]
    await page.key("Enter", "Enter", "\r")
    await until("the error", () => page.errors.some(e => e.includes("live event save failed")))
    await page.until(`${ROOT}.className === 'live-connected' && ${$("input")}.value === 'hi'`)
    server.onEvent = () => ["ok", {diff: {p: {0: "1"}}}]
    await page.key("Enter", "Enter", "\r")
    await page.until(`${$("p")}.textContent === '1' && ${$("input")}.value === ''`)
    assert.deepEqual(await page.run("refused"), [["FORM", {name: "save", reason: "too many values"}]])
    assert.deepEqual([server.joins.length, server.connections], [1, 1])
  })

  test("a refusal is announced on the page if its element is gone", async () => {
    expected = ["live event go failed"]
    await open(node(["", ""], html("<button data-live-click=go>x</button>")))
    await page.run(`window.refused = []; document.addEventListener("live-refused",
      ({target, detail}) => refused.push([target.dataset.live, detail])); 0`)
    server.onEvent = () => {
      server.push("diff", {diff: {p: {0: html("<p>gone</p>")}}})
      return ["error", {reason: "rate"}]
    }
    await page.click("button")
    await page.until("refused.length === 1")
    assert.equal(await page.run(`${$("button")} === null`), true)
    assert.deepEqual(await page.run("refused"), [["page1", {name: "go", reason: "rate"}]])
  })

  test("the reply decides whether the form is reset", async () => {
    await open(node(["<form data-live-submit=save data-live-reset='", "'><input name=t></form>"], "true"))
    await page.run(`${$("input")}.focus()`)
    await page.type("hi")
    for(const [index, reset] of ["false", "true"].entries()){
      server.onEvent = () => ["ok", {diff: {p: {0: reset}}}]
      await page.key("Enter", "Enter", "\r")
      await event(index)
      await page.until(`${$("form")}.dataset.liveReset === '${reset}' && ${ROOT}.className === 'live-connected'`)
      assert.equal(await page.run(`${$("input")}.value`), reset === "true" ? "" : "hi")
    }
  })

  // `<input name="matches">` hides form.matches, and `<form name="activeElement">`
  // document.activeElement.
  for(const native of [true, false]){
    test(`names of controls and forms cannot hide the DOM ${native ? "with" : "without"} moveBefore`, async () => {
      // Brave's own script in the page falls over a control named classList.
      expected = ["live event save failed", "WebSocket", "(<anonymous>:1:"]
      await page.open(server.origin)
      const names = await page.run(`(() => {
        const names = new Set(["__proto__"])
        for(let p = HTMLFormElement.prototype; p; p = Object.getPrototypeOf(p)){
          Object.getOwnPropertyNames(p).forEach(name => names.add(name))
        }
        return [...names]
      })()`)
      for(const name of ["attributes", "childNodes", "matches", "hasAttribute", "elements"]){
        assert(names.includes(name), name)
      }
      const controls = names.map(name => `<input type=hidden name="${name}">`).join("")
      // Not addEventListener, which phoenix.js needs as well.
      const outside = ["activeElement", "createElement", "querySelectorAll", "currentScript", "readyState"]
        .map(name => `<form name=${name}></form>`).join("")
      const forms = (...rows) => ({s: ["<form data-key=\"", "\" class=\"",
        `" data-live-submit=save data-live-change=find data-live-reset>${controls}<input name=t data-live-debounce=0><b>`,
        "</b></form>"], e: rows})
      const field = $("[data-key=a] [name=t]")
      const last = () => server.events.at(-1)
      await open(node([outside, ""], forms(["a", "x", "0"], ["b", "x", "0"])))
      await page.run(`if(!${native}){ delete Element.prototype.moveBefore }
        window.kept = ${$("[data-key=a]")}; window.refused = []
        document.addEventListener("live-refused", event => refused.push(event.target === kept)); ${field}.focus()`)

      server.onEvent = () => ["ok", {diff: {p: {0: forms(["b", "y", "1"], ["a", "y", "1"])}}}]
      await page.type("h")
      await page.until(`${$("[data-key=b] + [data-key=a].y b")}?.textContent === '1'`)
      assert.deepEqual([last().type, last().value.t, last().value.matches], ["change", "h", ""])
      assert.equal(await page.run(`${$("[data-key=a]")} === kept && ${field}.matches(":focus") && ${field}.value`), "h")

      server.onEvent = () => ["error", {reason: "rate"}]
      await page.key("Enter", "Enter", "\r")
      await page.until("refused.length === 1")
      assert.deepEqual(await page.run("refused"), [true])
      assert.deepEqual([last().type, last().value.t], ["submit", "h"])
      server.onEvent = () => ["ok", {}]
      await page.key("Enter", "Enter", "\r")
      await page.until(`${field}.value === ''`)

      await page.type("k")
      await until("the change", () => last().type === "change" && last().value.t === "k")
      const [sent, joins] = [server.events.length, server.joins.length]
      server.drop()
      await until("the text after joining again", () => server.events.length > sent)
      assert.deepEqual([last().type, last().value.t, server.joins.length], ["change", "k", joins + 1])
      await diff({p: {0: forms(["b", "z", "2"])}}, `${$("[data-key=b].z b")}?.textContent === '2'`)
      assert.equal(await page.run(`${field} === null`), true)
    })
  }

  test("an event the server refuses leaves the page running and the form filled", async () => {
    expected = ["failed"]
    await open(node(["<form data-live-submit=save data-live-reset><input name=t></form><p>", "</p>"], "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("hi")
    for(const [index, reason] of ["invalid", "unknown", "rate"].entries()){
      server.onEvent = () => ["error", {reason}]
      await page.key("Enter", "Enter", "\r")
      await event(index)
      await page.until(`${ROOT}.className === 'live-connected'`)
      assert.equal(await page.run(`${$("input")}.value`), "hi")
    }
    server.onEvent = () => ["ok", {diff: {p: {0: "1"}}}]
    await page.key("Enter", "Enter", "\r")
    await page.until(`${$("p")}.textContent === '1' && ${$("input")}.value === ''`)
    assert.equal(server.joins.length, 1)
  })

  test("a difference between an event and its reply is applied first", async () => {
    await open(node(["<button data-live-click=add>+</button><p>", "</p><b>", "</b>"], "0", "0"))
    server.onEvent = () => {
      server.push("diff", {diff: {p: {0: {s: ["", ""], d: ["1"]}, 1: "1"}}})
      return ["ok", {diff: {p: {0: {p: {0: "2"}}}}}] // only fits after the first
    }
    await page.click("button")
    await page.until(`${$("p")}.textContent === '2' && ${$("b")}.textContent === '1'`)
    assert.equal(server.joins.length, 1)
  })

  test("a waiting change is sent before a click", async () => {
    await open(html("<form data-live-change=c><input name=x data-live-debounce=60000></form><button data-live-click=k>k</button>"))
    await page.run(`${$("input")}.focus()`)
    await page.type("v")
    await page.click("button")
    await event(1)
    assert.deepEqual(server.events.map(e => [e.event, e.value]), [["c", {x: "v"}], ["k", {}]])
  })

  test("key events can be limited to some keys", async () => {
    await open(html("<input data-live-key=k data-live-keys='Escape Enter' data-value-a=1>"))
    await page.run(`${$("input")}.focus()`)
    await page.key("a", "KeyA", "a")
    await page.key("Escape")
    assert.deepEqual(await event(0), {type: "key", event: "k", value: {a: "1", key: "Escape"}})
    assert.equal(server.events.length, 1)
  })

  for(const native of [true, false]){
    test(`keyed rows keep their elements, focus and scroll ${native ? "with" : "without"} moveBefore`, async () => {
      const list = keys => ({s: ["<li data-key=\"", "\"><input value=\"", "\"><pre>", "</pre></li>"],
        e: keys.map(k => [k, k, `${k}\n`.repeat(40)])})
      await open(node(["<ul>", "</ul>"], list(["a", "b", "c", "d"])))
      await page.run(`(() => {
        if(!${native}){ delete Element.prototype.moveBefore }
        const style = new CSSStyleSheet()
        style.replaceSync("pre { height: 40px; overflow: auto }")
        document.adoptedStyleSheets = [style]
        window.items = Object.fromEntries([...document.querySelectorAll("li")].map(e => [e.dataset.key, e]))
        items.b.querySelector("pre").scrollTop = 60
        items.c.querySelector("pre").scrollTop = 70
        items.b.querySelector("input").focus()
        items.b.querySelector("input").setSelectionRange(0, 1)
      })()`)
      const keys = "[...document.querySelectorAll('li')].map(e => e.dataset.key).join('')"
      for(const order of ["cbad", "xdcyb", "bc"]){
        await diff({p: {0: list([...order])}}, `${keys} === '${order}'`)
        assert.deepEqual(await page.run(`[
          [...document.querySelectorAll("li")].every(e => !(e.dataset.key in items) || items[e.dataset.key] === e),
          document.activeElement === items.b.querySelector("input"), document.activeElement.selectionEnd,
          items.b.querySelector("pre").scrollTop, items.c.querySelector("pre").scrollTop
        ]`), [true, true, 1, 60, 70], order)
      }
    })
  }

  test("elements that come and go around a form leave it alone", async () => {
    const shape = (before, after) => html(`${before}<form><input></form>${after}<p>${before.length}-${after.length}</p>`)
    await open(shape("", ""))
    await page.run(`window.field = ${$("input")}; field.focus()`)
    await page.type("text")
    for(const [before, after] of [["<p>flash</p> ", ""], [" ", "<p>x</p>"], ["<p>a</p><p>b</p>", ""], ["<b>1</b>", "<b>2</b>"], ["", ""]]){
      await diff(shape(before, after), `${ROOT}.textContent.endsWith('${before.length}-${after.length}')`)
      assert.deepEqual(await page.run(`[field === ${$("input")}, field === document.activeElement, field.value]`),
        [true, true, "text"], before + after)
    }
    assert.equal(await page.run(`${ROOT}.innerHTML`), "<form><input></form><p>0-0</p>")
  })

  test("repeated keys are shown rather than lost", async () => {
    await open(html("<i id=a>1</i><i id=a>2</i>"))
    await diff(html("<i id=a>3</i><i id=a>4</i><i id=a>5</i>"), `${ROOT}.textContent === '345'`)
    await diff(html("<b id=a>6</b><i>7</i>"), `${ROOT}.innerHTML === '<b id="a">6</b><i>7</i>'`)
  })

  test("random pages always patch to the server's markup", async () => {
    let seed = 7
    const random = n => (seed = seed * 48271 % 0x7fffffff) % n
    const markup = depth => Array.from({length: random(6)}, () => {
      if(random(3) === 0){ return ["x", " ", "<!--c-->"][random(3)] }
      const tag = ["b", "i", "div"][random(3)]
      const name = [` id="k${random(5)}"`, ` data-key="${random(5)}"`, ` title="${random(3)}"`, ""][random(4)]
      return `<${tag}${name}>${depth ? markup(depth - 1) : ""}</${tag}>`
    }).join("")
    await open(html(""))
    for(let i = 0; i < 150; i++){
      const wanted = `${markup(2)}<hr title="${i}">`
      await diff(html(wanted), `${ROOT}.querySelector(":scope > hr")?.title === "${i}"`)
      assert.equal(await page.run(`${ROOT}.innerHTML`), wanted)
    }
  })

  test("ignored elements are left alone", async () => {
    const shape = n => html(`<div data-live-ignore title="${n}">${n}</div><p>${n}</p>`)
    await open(shape(1))
    await page.run(`${$("div div")}.textContent = 'widget'`)
    await diff(shape(2), `${$("p")}.textContent === '2'`)
    assert.equal(await page.run(`${$("div div")}.outerHTML`), "<div data-live-ignore=\"\" title=\"1\">widget</div>")
  })

  test("hooks see their elements come, change and go", async () => {
    server.script = `window.seen = []
      const note = name => element => seen.push(name + element.id)
      PlentyLive.hooks.Note = {mounted: note("+"), updated: note("~"), destroyed: note("-")}`
    const row = (id, text) => `<div id=${id} data-live-hook=Note><b>${text}</b></div>`
    await open(html(row("a", 1)))
    await diff(html(row("a", 1) + row("b", 1)), "seen.includes('+b')")
    await diff(html(row("a", 2) + row("b", 1)), "seen.includes('~a')")
    await diff(html(row("b", 1)), "seen.includes('-a')")
    assert.deepEqual(await page.run("seen"), ["+a", "+b", "~a", "-a"])
  })

  test("reconnects, takes the new page and sends edited forms again", async () => {
    expected = ["WebSocket"]
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.x}}}]
    const form = value => node(["<form data-live-change=c><input name=x value=\"", "\" data-live-debounce=0></form>" +
      "<form data-live-change=other><input name=y></form><p>", "</p>"], value, "before")
    await open(form(""))
    await page.run(`${$("input")}.focus()`)
    await page.type("draft")
    await page.until(`${$("input")}.defaultValue === 'draft'`)
    server.events = []
    server.onJoin = () => ["ok", {rendered: {...form(""), d: ["", "after"]}}]
    await page.run(`${$("input")}.blur(); window.states = []; new MutationObserver(() => states.push(${ROOT}.className))
      .observe(${ROOT}, {attributes: true})`)
    server.drop()
    await page.until(`${$("p")}.textContent === 'after'`)
    assert.equal(server.joins.length, 2)
    assert.deepEqual(await event(0), {type: "change", event: "c", value: {x: "draft"}})
    await page.until(`${$("input")}.defaultValue === 'draft'`)
    assert.equal(await page.run(`${$("input")}.value`), "draft")
    assert.equal(server.events.length, 1)
    assert.ok((await page.run("states")).includes("live-loading"))
  })

  // A select, a checkbox and a text field, drawn from the server's state.
  const settings = (choice, on, text, seen = "0") => node(["<form data-live-change=c><select name=s>" +
    ["a", "b", "c"].map(o => `<option ${o === choice ? "selected" : ""}>${o}</option>`).join("") +
    `</select><input type=checkbox name=k ${on ? "checked" : ""}>` +
    "<input name=x data-live-debounce=0 value=\"", "\"></form><p>", "</p>"], text, seen)
  const shown = `[${$("select")}.value, ${$("[name=k]")}.checked, ${$("[name=x]")}.value]`
  // As the browser does when the user picks an option.
  const pick = value => page.run(`${$("select")}.focus(); ${$("select")}.value = '${value}';
    ${$("select")}.dispatchEvent(new Event("input", {bubbles: true}))`)
  const rejoin = async tree => {
    const joins = server.joins.length
    server.onJoin = () => ["ok", {rendered: tree}]
    server.drop()
    await until("another join", () => server.joins.length > joins)
  }

  test("a reconnect shows the server's values where the user entered nothing", async () => {
    expected = ["WebSocket"]
    await open(settings("a", false, "one"))
    await rejoin(settings("b", true, "two", "1"))
    await page.until(`${$("p")}.textContent === '1'`)
    assert.deepEqual(await page.run(shown), ["b", true, "two"])
    // Also where an update has assigned the values before.
    await diff(settings("c", false, "three", "2"), `${$("p")}.textContent === '2'`)
    await rejoin(settings("a", true, "four", "3"))
    await page.until(`${$("p")}.textContent === '3'`)
    assert.deepEqual(await page.run(shown), ["a", true, "four"])
    await sleep(200)
    assert.deepEqual(server.events, [])
  })

  test("a reconnect keeps only what the user entered", async () => {
    expected = ["WebSocket"]
    await open(settings("a", false, "one"))
    await pick("c")
    await event(0)
    await rejoin(settings("b", true, "two", "1"))
    assert.deepEqual((await event(1)).value, {s: "c", k: "on", x: "two"})
    // A value the server assigns since is no longer the user's.
    await page.run(`${$("select")}.blur()`)
    await diff(settings("a", true, "two", "2"), `${$("p")}.textContent === '2' && ${$("select")}.value === 'a'`)
    await rejoin(settings("b", true, "two", "3"))
    await page.until(`${$("p")}.textContent === '3'`)
    assert.deepEqual(await page.run(shown), ["b", true, "two"])
    await sleep(200)
    assert.equal(server.events.length, 2)
  })

  test("a reconnect keeps the chosen radio button", async () => {
    expected = ["WebSocket"]
    const radios = on => html("<form data-live-change=c>" + ["a", "b", "c"].map(v =>
      `<input type=radio name=r value=${v} ${v === on ? "checked" : ""}>`).join("") + "</form>")
    await open(radios("a"))
    await page.click("[value=b]")
    await event(0)
    await rejoin(radios("c"))
    assert.deepEqual((await event(1)).value, {r: "b"})
    assert.equal(await page.run(`${$(":checked")}.value`), "b")
    // Until the server chooses another; then the whole group is its own.
    await diff(radios("a"), `${$(":checked")}?.value === 'a'`)
    for(const value of ["b", "c", "a"]){
      await rejoin(radios(value))
      await page.until(`${$(":checked")}?.value === '${value}'`)
    }
    assert.equal(server.events.length, 2)
  })

  for(const [name, reply] of [["no difference", ["ok", {}]], ["a refusal", ["error", {reason: "rate"}]]]){
    test(`a value held back during an event is shown after ${name}`, async () => {
      expected = ["live event c failed"]
      await open(settings("a", false, "one"))
      await page.run(`${$("[name=x]")}.focus()`)
      server.onEvent = () => {
        server.push("diff", {diff: settings("b", true, "one", "1")})
        return reply
      }
      await page.type("!")
      await event(0)
      await page.until(`${$("p")}.textContent === '1' && ${ROOT}.className === 'live-connected'`)
      assert.deepEqual(await page.run(shown), ["b", true, "!one"])
      assert.equal(server.joins.length, 1)
    })
  }

  test("a focused field takes the server's value when it loses the focus", async () => {
    await open(node(["<form data-live-change=c><input name=x data-live-debounce=0 value=\"", "\"></form>" +
      "<input id=free value=\"", "\"><p>", "</p>"], "", "", "0"))
    const [bound, free] = [$("[name=x]"), $("#free")]
    // Assigned by a script, not typed in.
    await page.run(`${free}.value = ""; ${free}.focus()`)
    await diff({p: {1: "s", 2: "1"}}, `${$("p")}.textContent === '1'`)
    assert.equal(await page.run(`${free}.value`), "")
    await page.run(`${free}.blur()`)
    await page.until(`${free}.value === 's'`)
    // Typed in, and the server has answered it.
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.x.toUpperCase()}}}]
    await page.run(`${bound}.focus()`)
    await page.type("q")
    await page.until(`${bound}.defaultValue === 'Q'`)
    assert.equal(await page.run(`${bound}.value`), "q")
    await page.run(`${bound}.blur()`)
    await page.until(`${bound}.value === 'Q'`)
    // Typed in, and the server does not know of it.
    await page.run(`${free}.focus()`)
    await page.type("mine")
    await diff({p: {1: "t", 2: "2"}}, `${$("p")}.textContent === '2'`)
    await page.run(`${free}.blur()`)
    await sleep(50)
    assert.match(await page.run(`${free}.value`), /mine/)
  })

  test("a form that ends every connection is sent again more and more slowly", async () => {
    expected = ["WebSocket"]
    server.onEvent = () => { server.drop(); return null }
    await open(html("<form data-live-change=c><input name=x data-live-debounce=0></form>"))
    await page.run(`${$("input")}.focus()`)
    await page.type("v")
    await event(1)
    await sleep(2500)
    // The first, its repeat, and one more after a second.
    assert.equal(server.events.length, 3)
    server.onEvent = () => ["ok", {}]
    await event(3)
    await page.until(`${ROOT}.className === 'live-connected'`)
    assert.equal(await page.run(`${$("input")}.value`), "v")
  })

  const vals = () => server.events.map(e => [e.event, e.value])
  const radios = on => html("<form data-live-change=c>" + ["a", "b", "c"].map(v =>
    `<input type=radio name=r value=${v} ${v === on ? "checked" : ""}>`).join("") + "</form><p>" + on + "</p>")

  test("a chosen radio button survives a reconnect that checks an earlier one", async () => {
    expected = ["WebSocket"]
    await open(radios("c"))
    await page.click("[value=b]"); await event(0)
    await rejoin(radios("a")); await sleep(500)
    assert.equal(await page.run(`${$(":checked")}?.value`), "b")
  })
  test("a chosen radio button survives a difference while it is unanswered", async () => {
    server.onEvent = () => null
    await open(radios("c"))
    await page.click("[value=b]"); await event(0)
    await diff(radios("a"), `${$("p")}.textContent==='a'`)
    assert.equal(await page.run(`${$(":checked")}?.value`), "b")
  })
  test("typing over a value that was held back wins", async () => {
    await open(node(["<form data-live-change=validate data-live-submit=save><input name=x data-live-debounce=0 value=\"", "\"><button>Save</button></form><p>", "</p>"], "old", "0"))
    await page.run(`${$("input")}.focus()`)
    await diff({p: {0: "other", 1: "1"}}, `${$("p")}.textContent==='1'`)
    await page.run(`${$("input")}.select()`)
    await page.type("mine"); await event(0); await sleep(200)
    await page.click("button"); await event(1)
    assert.equal(server.events[1].value.x, "mine")
  })
  test("typing after a value was held back wins", async () => {
    await open(node(["<form data-live-change=validate data-live-submit=save><input name=x data-live-debounce=0 value=\"", "\"><button>Save</button></form><p>", "</p>"], "", "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("mi"); await event(0); await sleep(100)
    await diff({p: {0: "other", 1: "1"}}, `${$("p")}.textContent==='1'`)
    await page.type("ne"); await event(1); await sleep(200)
    await page.click("button"); await event(2)
    assert.equal(server.events[2].value.x, "mine")
  })
  test("an answered form does not shorten the wait of one that ends the connection", async () => {
    expected = ["WebSocket"]
    const times = []
    server.onEvent = ({event}) => { if(event === "bad"){ times.push(Date.now()); server.drop(); return null } return ["ok", {}] }
    await open(html("<form data-live-change=good><input id=g name=x data-live-debounce=0></form><form data-live-change=bad><input id=b name=y data-live-debounce=0></form>"))
    await page.run(`${$("#g")}.focus()`); await page.type("v"); await event(0)
    await page.run(`${$("#b")}.focus()`); await page.type("v")
    await sleep(5500)
    // The first, at once, after 1 second, and 2 seconds later.
    assert.equal(times.length, 4)
  })
  test("a saved value gives way to a newer one after a reconnect", async () => {
    expected = ["WebSocket"]
    const form = (v, n) => node(["<form data-live-submit=save><input name=x value=\"", "\"><button>s</button></form><p>", "</p>"], v, n)
    await open(form("old", "0"))
    await page.run(`${$("input")}.focus(); ${$("input")}.select()`); await page.type("mine")
    server.onEvent = () => ["ok", {diff: {p: {0: "mine", 1: "1"}}}]
    await page.click("button"); await page.until(`${$("p")}.textContent==='1'`)
    await rejoin(form("newer", "2")); await page.until(`${$("p")}.textContent==='2'`)
    const shown = await page.run(`${$("input")}.value`)
    server.onEvent = () => ["ok", {}]
    await page.click("button"); await event(1)
    assert.equal(shown, "newer")
  })
  test("the chosen button of a group is sent again alone", async () => {
    expected = ["WebSocket"]
    const r = on => html(["a", "b"].map(v => `<input type=radio name=r value=${v} data-live-change=c ${v === on ? "checked" : ""}>`).join(""))
    await open(r("b")); await page.click("[value=a]"); await event(0)
    await rejoin(r("b")); await sleep(500)
    assert.deepEqual(vals().slice(1), [["c", {r: "a"}]])
  })
  test("a multiple select outside a form sends all choices", async () => {
    await open(html("<select multiple name=s data-live-change=c><option>a<option>b<option>c</select>"))
    await page.run(`(() => { const s = ${$("select")}; s.options[0].selected = s.options[2].selected = true; s.dispatchEvent(new Event("input", {bubbles: true})) })()`)
    await event(0)
    assert.deepEqual(server.events[0].value, {s: ["a", "c"]})
  })
  test("text typed before the first join is sent", async () => {
    server.tree = html("<form data-live-change=c><input name=x data-live-debounce=0></form>")
    let n = 0
    expected = ["refused"]
    server.onJoin = () => n++ ? ["ok", {rendered: server.tree}] : ["error", {reason: "busy"}]
    await page.open(`${server.origin}/path`); await page.until(`${ROOT}?.className==='live-error'`)
    await page.run(`${$("input")}.focus()`); await page.type("abc")
    await page.until(connected); await sleep(500)
    assert.deepEqual(vals(), [["c", {x: "abc"}]])
  })
  test("a control outside its form belongs to it", async () => {
    server.onEvent = ({type}) => type === "submit" ? null : ["ok", {}]
    await open(node(["<form id=f data-live-change=c data-live-submit=s><button>go</button></form><input form=f name=x data-live-debounce=0 value=\"", "\"><p>", "</p>"], "", "0"))
    await page.run(`${$("input")}.focus()`); await page.type("abc"); await event(0)
    assert.deepEqual(server.events[0].value, {x: "abc"})
    await page.click("button"); await event(1)
    await diff({p: {0: "srv", 1: "1"}}, `${$("p")}.textContent==='1'`)
    assert.equal(await page.run(`${$("input")}.value`), "abc")
  })
  test("input is kept while its form waits to be sent again", async () => {
    expected = ["WebSocket"]
    const f = (v, n) => node(["<form data-live-change=c><input name=x data-live-debounce=0 value=\"", "\"></form><p>", "</p>"], v, n)
    let drops = 2
    server.onEvent = () => { if(drops-- > 0){ server.drop(); return null } return ["ok", {}] }
    await open(f("", "0"))
    await page.run(`${$("input")}.focus()`); await page.type("draft"); await page.run(`${$("input")}.blur()`)
    await until("third join", () => server.joins.length === 3); await page.until(connected)
    await diff({p: {0: "srv", 1: "1"}}, `${$("p")}.textContent==='1'`)
    const v = await page.run(`${$("input")}.value`); await sleep(1500)
    assert.equal(v, "draft")
  })
  test("a focused field takes the answer to its submit", async () => {
    await open(node(["<form data-live-submit=s><input name=x value=\"", "\"></form><p>", "</p>"], "", "0"))
    server.onEvent = () => ["ok", {diff: {p: {0: "Bob", 1: "1"}}}]
    await page.run(`${$("input")}.focus()`); await page.type("bob"); await page.key("Enter", "Enter", "\r")
    await page.until(`${$("p")}.textContent==='1'`); await page.run(`${$("input")}.blur()`); await sleep(100)
    assert.equal(await page.run(`${$("input")}.value`), "Bob")
  })
  test("the next step's field does not get the text of the last", async () => {
    const step = (event, field) => html(`<form data-live-submit=${event}><input ${field}><button>go</button></form>`)
    await open(node(["", ""], step("one", "type=password name=secret")))
    await page.run(`${$("input")}.focus()`)
    await page.type("hunter2")
    server.onEvent = () => ["ok", {diff: {p: {0: step("two", "name=city")}}}]
    await page.click("button")
    await page.until(`${$("input")}.name === 'city'`)
    assert.equal(await page.run(`${$("input")}.value`), "")
  })
  test("a password that is made visible keeps its text", async () => {
    await open(node(["<input name=p type=", ">"], "password"))
    await page.run(`${$("input")}.focus()`)
    await page.type("abc")
    await diff({p: {0: "text"}}, `${$("input")}.type === 'text'`)
    assert.equal(await page.run(`${$("input")}.value`), "abc")
  })
  test("text entered after a submit outlives the answer", async () => {
    server.onEvent = () => null
    await open(node(["<form data-live-submit=s><input name=x value=\"", "\"></form><p>", "</p>"], "", "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("bob")
    server.onEvent = async () => { await sleep(300); return ["ok", {diff: {p: {0: "Bob", 1: "1"}}}] }
    await page.key("Enter", "Enter", "\r")
    await event(0)
    await page.type("by")
    await page.until(`${$("p")}.textContent === '1'`)
    await page.run(`${$("input")}.blur()`)
    assert.equal(await page.run(`${$("input")}.value`), "bobby")
  })
  test("a refused submit leaves the input to the user", async () => {
    expected = ["WebSocket", "live event s failed"]
    const form = (v, n) => node(["<form data-live-submit=s><input name=x value=\"", "\"></form><p>", "</p>"], v, n)
    server.onEvent = () => ["error", {reason: "rate"}]
    await open(form("", "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("bob")
    await page.key("Enter", "Enter", "\r")
    await event(0)
    await page.until(`${ROOT}.className === 'live-connected'`)
    await diff({p: {0: "srv", 1: "1"}}, `${$("p")}.textContent === '1'`)
    await page.run(`${$("input")}.blur()`)
    assert.equal(await page.run(`${$("input")}.value`), "bob")
    await rejoin(form("new", "2"))
    await page.until(`${$("p")}.textContent === '2'`)
    assert.equal(await page.run(`${$("input")}.value`), "bob")
  })
  test("a reset form takes the server's values after a reconnect", async () => {
    expected = ["WebSocket"]
    const form = on => html(`<form><select name=s>${["a", "b", "c"].map(v =>
      `<option ${v === on ? "selected" : ""}>${v}`).join("")}</select></form><p>${on}</p>`)
    await open(form("a"))
    await page.run(`${$("select")}.value = "b"; ${$("select")}.dispatchEvent(new Event("input", {bubbles: true}))`)
    await page.run(`${$("form")}.reset()`)
    await rejoin(form("c"))
    await page.until(`${$("p")}.textContent === 'c'`)
    assert.equal(await page.run(`${$("select")}.value`), "c")
  })
  test("a value is held back while a change waits to be sent", async () => {
    await open(node(["<form data-live-change=c><input name=x data-live-debounce=1500 value=\"", "\"></form><p>", "</p>"], "", "0"))
    await page.run(`${$("input")}.focus()`)
    await page.type("mine")
    await page.run(`${$("input")}.blur()`)
    await diff({p: {0: "srv", 1: "1"}}, `${$("p")}.textContent === '1'`)
    assert.equal(await page.run(`${$("input")}.value`), "mine")
    assert.deepEqual((await event(0)).value, {x: "mine"})
  })
  test("the wait before sending again starts over after an answer", async () => {
    expected = ["WebSocket"]
    let drops = 3
    server.onEvent = () => { if(drops-- > 0){ server.drop(); return null } return ["ok", {}] }
    await open(html("<form data-live-change=c><input name=x data-live-debounce=0></form>"))
    await page.run(`${$("input")}.focus()`)
    await page.type("v")
    await event(3)
    await page.until(`${ROOT}.className === 'live-connected'`)
    const start = Date.now()
    server.drop()
    await event(4)
    // Otherwise 4 seconds.
    assert(Date.now() - start < 3000)
  })

  const X = `${$("[name=x]")}`

  const saveForm = (v, n, extra="") => node([`<form ${extra} data-live-submit=save><input name=x data-live-debounce=0 value="`, "\"><input name=y><button>s</button></form><p>", "</p>"], v, n)
  const shows = t => `${$("p")}.textContent==='${t}'`
  const settled = () => page.until(`${ROOT}.className === 'live-connected'`)
  const tab = async () => { for(const type of ["keyDown", "keyUp"]) await page.send("Input.dispatchKeyEvent", {type, key: "Tab", code: "Tab", windowsVirtualKeyCode: 9}) }
  async function other(type = ""){
    await open(node(["<form data-live-change=validate data-live-submit=save><input name=x data-live-debounce=0 value=\"", "\"><button>s</button></form><p>", "</p>"], "old", "0"))
    await page.run(`${X}.focus(); ${X}.select()`); await page.type("mine"); await event(0); await settled()
    await diff({p: {0: "other", 1: "1"}}, shows("1"))
    assert.equal(await page.run(`${X}.value`), "mine")
  }

  test("a save rendered by a later difference gives way after a reconnect", async () => {
    expected = ["WebSocket"]
    await open(saveForm("old", "0"))
    await page.run(`${X}.focus(); ${X}.select()`); await page.type("mine")
    await page.click("button"); await event(0); await sleep(100)
    await diff({p: {0: "mine", 1: "1"}}, shows("1"))
    await rejoin(saveForm("newer", "2")); await page.until(shows("2"))
    const shown = await page.run(`${X}.value`)
    await page.click("button"); await event(1)
    assert.equal(shown, "newer")
  })
  test("a waiting answer to a save gives way after a reconnect", async () => {
    expected = ["WebSocket"]
    await open(saveForm("old", "0"))
    server.onEvent = () => ["ok", {diff: {p: {0: "Bob", 1: "1"}}}]
    await page.run(`${X}.focus(); ${X}.select()`); await page.type("bob"); await page.key("Enter", "Enter", "\r")
    await page.until(shows("1"))
    await rejoin(saveForm("newer", "2")); await page.until(shows("2"))
    await page.run(`${X}.blur()`); await sleep(100)
    const shown = await page.run(`${X}.value`)
    assert.equal(shown, "newer")
  })
  test("a click on the submit button sends what the user saw", async () => {
    await open(saveForm("old", "0", "data-live-change=validate"))
    await page.run(`${X}.focus(); ${X}.select()`); await page.type("mine"); await event(0); await sleep(200)
    await diff({p: {0: "other", 1: "1"}}, shows("1"))
    const before = await page.run(`${X}.value`)
    await page.click("button"); await event(1)
    assert.equal(server.events[1].value.x, "mine")
  })
  for(const extra of ["", "data-live-change=validate"]){
    test(`text entered after a submit outlives the answer in another field; ${extra}`, async () => {
      await open(saveForm("", "0", extra))
      await page.run(`${X}.focus()`); await page.type("bob"); await sleep(200)
      server.onEvent = async ({type}) => { if(type !== "submit"){ return ["ok", {}] } await sleep(500); return ["ok", {diff: {p: {0: "Bob", 1: "1"}}}] }
      await page.key("Enter", "Enter", "\r"); await until("submit", () => server.events.some(e => e.type === "submit"))
      await page.type("by"); await page.run(`${$("[name=y]")}.focus()`)
      await page.until(shows("1")); await sleep(200)
      const v = await page.run(`${X}.value`)
      assert.equal(v, "bobby")
    })
  }
  for(const type of ["radio", "checkbox"]) for(const wrap of [false, true]){
    test(`a chosen ${type} does not become its neighbour${wrap ? " in a list" : ""}`, async () => {
      const list = (vs, n) => html("<form data-live-submit=del>" + vs.map(v => (wrap ? "<li>" : "") + `<input type=${type} name=id value=${v}>${v}` + (wrap ? "</li>" : "")).join("") + `<button>x</button></form><p>${n}</p>`)
      await open(node(["", ""], list(["a", "b", "c"], 0)))
      await page.click("[value=b]")
      await diff({p: {0: list(["b", "c"], 1)}}, shows("1"))
      await page.click("button"); await event(0)
      assert.notEqual(server.events[0].value.id, "c")
    })
  }
  test("a custom element reports its edits", async () => {
    server.script = `customElements.define("x-in", class extends HTMLElement { static formAssociated = true
      constructor(){ super(); this.i = this.attachInternals(); const s = this.attachShadow({mode: "open"}); const e = document.createElement("input"); s.append(e); e.addEventListener("input", () => this.i.setFormValue(e.value)); this.e = e } })`
    await open(html("<form data-live-change=c><x-in name=q data-live-ignore></x-in></form>"))
    await page.run(`${$("x-in")}.e.focus()`); await page.type("hi"); await sleep(700)
    assert.deepEqual(vals(), [["c", {q: "hi"}]])
  })
  test("an input event of the form itself is sent", async () => {
    await open(html("<form data-live-change=c><input type=hidden name=q></form>"))
    await page.run(`${$("input")}.value = "z"; ${$("form")}.dispatchEvent(new Event("input", {bubbles: true}))`); await sleep(500)
    assert.equal(server.events.length, 1)
  })
  test("an editable element reports its edits", async () => {
    await open(html("<form data-live-change=c><input type=hidden name=q value=1><div contenteditable data-live-ignore id=e>a</div></form>"))
    await page.run(`${$("#e")}.focus()`); await page.type("z"); await sleep(500)
    assert.equal(server.events.length, 1)
  })
  test("a fieldset is not sent again", async () => {
    expected = ["WebSocket"]
    const t = html("<fieldset data-live-change=c><input name=x data-live-debounce=0></fieldset>")
    await open(t); await page.run(`${X}.focus()`); await page.type("v"); await event(0)
    await rejoin(t); await sleep(400)
    assert(!server.events.slice(1).some(e => "value" in e.value))
  })
  test("a click sends what the user saw if the button takes no focus", async () => {
    await open(saveForm("old", "0", "data-live-change=validate"))
    // As in Safari.
    await page.run(`addEventListener("pointerdown", () => document.activeElement.blur());
      addEventListener("mousedown", event => event.preventDefault())`)
    await page.run(`${X}.focus(); ${X}.select()`)
    await page.type("mine")
    await event(0)
    await page.until(`${ROOT}.className === 'live-connected'`)
    await diff({p: {0: "other", 1: "1"}}, shows("1"))
    await page.click("button")
    assert.equal((await event(1)).value.x, "mine")
    await page.until(`${X}.value === 'other'`)
  })
  test("text entered after an accepted submit survives a reconnect", async () => {
    expected = ["WebSocket"]
    await open(saveForm("old", "0"))
    await page.run(`${X}.focus(); ${X}.select()`)
    await page.type("1")
    await page.key("Enter", "Enter", "\r")
    await event(0)
    await page.until(`${ROOT}.className === 'live-connected'`)
    await page.type("2")
    await rejoin(saveForm("newer", "2"))
    await page.until(shows("2"))
    await page.run(`${X}.blur()`)
    await sleep(100)
    assert.equal(await page.run(`${X}.value`), "12")
  })
  test("a submitted choice gives way to a newer one after a reconnect", async () => {
    expected = ["WebSocket"]
    const form = on => html("<form data-live-submit=s>" + ["a", "b", "c"].map(v =>
      `<input type=radio name=r value=${v} ${v === on ? "checked" : ""}>`).join("") + `<button>x</button></form><p>${on}</p>`)
    await open(form("a"))
    await page.click("[value=b]")
    await page.click("button")
    await event(0)
    await page.until(`${ROOT}.className === 'live-connected'`)
    await rejoin(form("c"))
    await page.until(shows("c"))
    assert.equal(await page.run(`${$("input:checked")}.value`), "c")
  })
  test("a connection that ends while a form waits does not send it twice", async () => {
    expected = ["WebSocket"]
    let drops = 2
    server.onEvent = () => { if(drops-- > 0){ server.drop(); return null } return ["ok", {}] }
    await open(html("<form data-live-change=c><input name=x data-live-debounce=0></form>"))
    await page.run(`${$("input")}.focus()`)
    await page.type("v")
    await event(1)
    await until("the third join", () => server.joins.length >= 3)
    server.drop()
    await event(2)
    await sleep(1500)
    assert.equal(server.events.length, 3)
  })
  test("the wait starts over once there is nothing to send again", async () => {
    expected = ["WebSocket"]
    let drops = 3
    server.onEvent = () => { if(drops-- > 0){ server.drop(); return null } return ["ok", {}] }
    await open(html("<form data-live-change=c><input name=x data-live-debounce=0></form>"))
    await page.run(`${$("input")}.focus()`)
    await page.type("v")
    await event(2)
    await page.run(`${$("form")}.reset()`)
    // The wait after the third loss is 2 seconds.
    await sleep(3000)
    assert.equal(server.events.length, 3)
    await page.type("w")
    await event(3)
    await page.until(`${ROOT}.className === 'live-connected'`)
    const start = Date.now()
    server.drop()
    await event(4)
    assert(Date.now() - start < 1700)
  })

  test("the submit button by keyboard sends what the user saw", async () => {
    await other()
    await tab()
    await sleep(50) // what the move of the focus sets off
    assert.equal(await page.run("document.activeElement.localName"), "button")
    const shown = await page.run(`${X}.value`)
    await page.key("Enter", "Enter", "\r"); await event(1)
    assert.deepEqual([shown, server.events[1].type, server.events[1].value.x], ["mine", "submit", "mine"])
  })
  for(const attr of ["", "type=button"]) test(`a clear button in a form empties its field; ${attr}`, async () => {
    await open(node([`<form data-live-change=c><input name=x data-live-debounce=0 value="`, `"><button ${attr} data-live-click=clear>Clear</button></form><p>`, "</p>"], "", "0"))
    server.onEvent = ({event, value}) => ["ok", {diff: {p: event === "clear" ? {0: "", 1: "cleared"} : {0: value.x, 1: "typed"}}}]
    await page.run(`${X}.focus()`); await page.type("abc"); await page.until(shows("typed")); await settled()
    await page.click("button"); await page.until(shows("cleared")); await settled(); await sleep(500)
    assert.equal(await page.run(`${X}.value`), "")
  })
  test("a button in a form changes its checkboxes", async () => {
    const f = (all, n) => html("<form data-live-change=c>" + ["a", "b"].map(v => `<input type=checkbox name=i value=${v} ${all.includes(v) ? "checked" : ""}>`).join("") + `<button data-live-click=none>None</button></form><p>${n}</p>`)
    await open(node(["", ""], f([], 0)))
    server.onEvent = ({event}) => ["ok", {diff: {p: {0: event === "none" ? f([], "none") : f(["a"], "one")}}}]
    await page.click("[value=a]"); await page.until(shows("one")); await settled()
    await page.click("button"); await page.until(shows("none")); await settled(); await sleep(500)
    assert.equal(await page.run(`${$("[value=a]")}.checked`), false)
  })
  test("a form is cleared if the answer changes one of its fields", async () => {
    await open(node(["<form data-live-change=v data-live-submit=save data-live-reset><input name=x data-live-debounce=0 value=\"", "\"><input name=y data-live-debounce=0><button>s</button></form><p>", "</p>"], "", "0"))
    server.onEvent = ({type, value}) => ["ok", {diff: {p: type === "submit" ? {0: "", 1: "saved"} : {0: value.x}}}]
    await page.run(`${X}.focus()`); await page.type("abc"); await event(0); await settled()
    await page.run(`${$("[name=y]")}.focus()`); await page.type("note"); await event(1); await settled()
    await page.click("button"); await page.until(shows("saved")); await settled(); await sleep(100)
    assert.deepEqual(await page.run(`[${X}.value, ${$("[name=y]")}.value]`), ["", ""])
  })
  for(const submit of [false, true]) test(`a form survives a reconnect ${submit ? "after its submit was rejected" : "before its submit"}`, async () => {
    expected = ["WebSocket"]
    const f = (x, y, n) => node(["<form data-live-change=v data-live-submit=save data-live-reset=\"", "\"><input name=x data-live-debounce=0 value=\"", "\"><input name=y data-live-debounce=0 value=\"", "\"><button>s</button></form><p>", "</p>"], "false", x, y, n)
    await open(f("", "", "0"))
    server.onEvent = ({type, value}) => ["ok", {diff: {p: {1: value.x, 2: value.y, 3: type === "submit" ? "too short" : "typed"}}}]
    await page.run(`${X}.focus()`); await page.type("long text"); await event(0); await settled()
    await page.run(`${$("[name=y]")}.focus()`); await page.type("z"); await event(1); await settled()
    if(submit){ await page.click("button"); await page.until(shows("too short")); await settled() }
    await rejoin(f("", "", "new")); await settled(); await sleep(400)
    assert.deepEqual(await page.run(`[${X}.value, ${$("[name=y]")}.value]`), ["long text", "z"])
  })
  for(const change of ["", "data-live-change=v"]) test(`saved input is not sent again after a reconnect; ${change}`, async () => {
    expected = ["WebSocket"]
    const f = (v, n) => saveForm(v, n, change)
    await open(f("old", "0"))
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.x}}}]
    await page.run(`${X}.focus(); ${X}.select()`); await page.type("mine"); await sleep(150); await settled()
    await page.key("Enter", "Enter", "\r"); await until("submit", () => server.events.some(e => e.type === "submit")); await settled()
    const n = server.events.length
    await rejoin(f("newer", "2")); await page.until(shows("2")); await sleep(300)
    await page.run(`${X}.blur()`); await sleep(100)
    assert.deepEqual([await page.run(`${X}.value`), server.events.slice(n)], ["newer", []])
  })
  test("a clear button by keyboard empties a field", async () => {
    await open(node(["<form data-live-change=c><input name=x data-live-debounce=0 value=\"", "\"><button data-live-click=clear>c</button></form><p>", "</p>"], "", "0"))
    server.onEvent = ({event, value}) => ["ok", {diff: {p: event === "clear" ? {0: "", 1: "cleared"} : {0: value.x, 1: "typed"}}}]
    await page.run(`${X}.focus()`); await page.type("abc"); await page.until(shows("typed")); await settled()
    await tab(); await page.key("Enter", "Enter", "\r"); await page.until(shows("cleared")); await settled(); await sleep(300)
    const now = await page.run(`${X}.value`); await tab(); await sleep(100)
    assert.deepEqual([now, await page.run(`${X}.value`)], ["", ""])
  })
  test("a save after a clear button sends the cleared field", async () => {
    await open(node(["<form data-live-change=c data-live-submit=save><input name=x data-live-debounce=0 value=\"", "\"><button data-live-click=clear id=c>c</button><button id=s>s</button></form><p>", "</p>"], "", "0"))
    server.onEvent = ({event, value}) => ["ok", {diff: {p: event === "clear" ? {0: "", 1: "cleared"} : {0: value.x, 1: event}}}]
    await page.run(`${X}.focus()`); await page.type("abc"); await page.until(shows("c")); await settled()
    await page.click("#c"); await page.until(shows("cleared")); await settled(); await sleep(300)
    await page.click("#s"); await page.until(shows("save"))
    assert.equal(server.events.at(-1).value.x, "")
  })
  test("text of a custom element after a submit outlives the answer", async () => {
    server.script = `customElements.define("x-in", class extends HTMLElement { static formAssociated = true
      constructor(){ super(); this.i = this.attachInternals() }
      set value(v){ this.v = v; this.i.setFormValue(v) }
      formResetCallback(){ this.v = "" } })`
    await open(node(["<form data-live-submit=save data-live-reset><x-in name=q data-live-ignore></x-in><button>s</button></form><p>", "</p>"], "0"))
    const enter = v => page.run(`(e => { e.value = "${v}"; e.dispatchEvent(new Event("input", {bubbles: true})) })(${$("x-in")})`)
    server.onEvent = async () => { await sleep(200); return ["ok", {diff: {p: {0: "1"}}}] }
    await enter("a")
    await page.click("button")
    await event(0)
    await enter("ab")
    await page.until(shows("1"))
    await settled()
    assert.equal(await page.run(`${$("x-in")}.v`), "ab")
  })
  test("another form's submit button holds nothing back", async () => {
    await open(node(["<form data-live-change=c><input name=x data-live-debounce=0 value=\"", "\"></form><form><button>s</button></form><p>", "</p>"], "", "0"))
    await page.run(`${X}.focus()`)
    await page.type("mine")
    await event(0)
    await settled()
    await page.run(`${$("button")}.focus()`)
    await diff({p: {0: "other", 1: "1"}}, shows("1"))
    assert.equal(await page.run(`${X}.value`), "other")
  })
  for(const end of ["pointerup", "pointercancel"]){
    test(`a press that submits nothing holds a value only until ${end}`, async () => {
      await open(saveForm("old", "0", "data-live-change=validate"))
      await page.run(`${X}.focus(); ${X}.select()`)
      await page.type("mine")
      await event(0)
      await settled()
      await page.run(`${X}.blur()`)
      const send = type => page.run(`${$("button")}.dispatchEvent(new PointerEvent("${type}", {bubbles: true}))`)
      await send("pointerdown")
      await diff({p: {0: "other", 1: "1"}}, shows("1"))
      assert.equal(await page.run(`${X}.value`), "mine")
      await send(end)
      await page.until(`${X}.value === "other"`)
    })
  }
  test("text entered after a submit gives way once it is reported", async () => {
    await open(saveForm("", "0", "data-live-change=validate"))
    await page.run(`${X}.focus()`)
    await page.type("bob")
    await event(0)
    await settled()
    server.onEvent = async ({type}) => { if(type === "submit"){ await sleep(200) } return ["ok", {}] }
    await page.key("Enter", "Enter", "\r")
    await until("submit", () => server.events.some(e => e.type === "submit"))
    await page.type("by")
    await sleep(300)
    await settled()
    await page.run(`${$("[name=y]")}.focus()`)
    await diff({p: {0: "other", 1: "1"}}, shows("1"))
    assert.equal(await page.run(`${X}.value`), "other")
  })
  for(const how of ["typed only", "typed and Enter"]) test(`a search is sent again after a reconnect; ${how}`, async () => {
    expected = ["WebSocket"]
    const t = r => node(["<form data-live-change=search data-live-submit=search><input name=x data-live-debounce=0></form><p>", "</p>"], r)
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.x ? "results for " + value.x : "all"}}}]
    await open(t("all"))
    await page.run(`${X}.focus()`); await page.type("foo"); await page.until(shows("results for foo")); await settled()
    if(how !== "typed only"){ await page.key("Enter", "Enter", "\r"); await until("submit", () => server.events.some(e => e.type === "submit")); await settled() }
    await rejoin(t("all")); await sleep(600); await settled()
    assert.deepEqual(await page.run(`[${X}.value, ${$("p")}.textContent]`), ["foo", "results for foo"])
  })
  test("a search that is not a save keeps its text after a reconnect", async () => {
    expected = ["WebSocket"]
    const t = (v, r) => node([`<form data-live-reset=false data-live-change=search data-live-submit=search><input name=x data-live-debounce=0 value="`, "\"></form><p>", "</p>"], v, r)
    server.onEvent = ({value}) => ["ok", {diff: {p: {0: value.x, 1: value.x ? "results for " + value.x : "all"}}}]
    await open(t("", "all"))
    await page.run(`${X}.focus()`); await page.type("foo"); await page.until(shows("results for foo")); await settled()
    await page.key("Enter", "Enter", "\r"); await until("submit", () => server.events.some(e => e.type === "submit")); await settled()
    await rejoin(t("", "all")); await sleep(600); await settled()
    await page.run(`${X}.blur()`); await sleep(200)
    assert.deepEqual(await page.run(`[${X}.value, ${$("p")}.textContent]`), ["foo", "results for foo"])
  })
  test("events are dropped while there is no connection", async () => {
    expected = ["WebSocket"]
    await open(html("<button data-live-click=k>x</button>"))
    server.refuse = true
    server.drop()
    await page.until(`${ROOT}.className === 'live-loading'`)
    await page.click("button")
    await page.run("document.querySelector('button').textContent = 'clicked'")
    server.refuse = false
    await page.until(connected)
    await page.click("button")
    await event(0)
    assert.equal(server.events.length, 1)
  })

  test("a malformed difference changes nothing and fetches the page again", async () => {
    expected = ["live page out of step"]
    await open(node(["<p>", "</p><i>", "</i>"], "one", "two"))
    server.onJoin = () => ["ok", {rendered: node(["<p>", "</p><i>", "</i>"], "fresh", "two")}]
    await page.run(`window.changes = 0; new MutationObserver(() => changes++)
      .observe(${ROOT}, {childList: true, characterData: true, subtree: true})`)
    await diff({p: {0: "half", 1: {n: 3}}}, `${ROOT}.className === 'live-error'`)
    assert.deepEqual(await page.run(`[${ROOT}.textContent, changes]`), ["onetwo", 0])
    await page.until(`${$("p")}.textContent === 'fresh' && ${connected}`)
    assert.equal(server.joins.length, 2)
  })

  test("a refused join leaves the page readable and is tried again", async () => {
    expected = ["live page refused"]
    server.onJoin = () => ["error", {reason: "busy"}]
    server.tree = html("<p>static</p>")
    await page.open(server.origin)
    await page.until(`${ROOT}?.className === 'live-error'`)
    assert.equal(await page.run(`${ROOT}.textContent`), "static")
    server.onJoin = () => ["ok", {rendered: html("<p>live</p>")}]
    await page.until(`${connected} && ${ROOT}.textContent === 'live'`)
  })

  test("a page whose token expired is loaded again after a reconnect", async () => {
    expected = ["WebSocket", "live page refused"]
    await open(html("<p>x</p>"))
    server.onJoin = () => ["error", {reason: "expired"}]
    server.requests = []
    server.drop()
    await until("the page to be requested", () => server.requests.includes("/path?q=1"))
    server.onJoin = () => ["ok", {rendered: html("<p>y</p>")}]
  })

  // Phoenix's client first retries a refused join after one second.
  const PAST_FIRST_RETRY_MS = 1500

  test("a page that is still expired after one reload stops", async () => {
    expected = ["live page refused"]
    server.onJoin = () => ["error", {reason: "expired"}]
    await page.open(`${server.origin}/path`)
    await until("both joins", () => server.joins.length === 2)
    await page.until(`${ROOT}?.className === 'live-error'`)
    await sleep(PAST_FIRST_RETRY_MS)
    assert.equal(server.joins.length, 2)
    assert.equal(server.requests.filter(url => url === "/path").length, 2)
  })

  for(const reason of ["unauthorized", "too_large", "too_many"]){
    test(`a page refused as ${reason} neither joins again nor reloads`, async () => {
      expected = ["live page refused"]
      server.onJoin = () => ["error", {reason}]
      await page.open(`${server.origin}/path`)
      await page.until(`${ROOT}?.className === 'live-error'`)
      await sleep(PAST_FIRST_RETRY_MS)
      assert.equal(server.joins.length, 1)
      assert.equal(server.requests.filter(url => url === "/path").length, 1)
      // Nor does it hold a connection, which the server would have to close.
      await until("the socket to close", () => server.sockets.size === 0)
      assert.equal(server.connections, 1)
    })
  }

  test("a page whose visitor logged out is loaded again after a reconnect", async () => {
    expected = ["WebSocket", "live page refused"]
    await open(html("<p>x</p>"))
    server.onJoin = () => ["error", {reason: "unauthorized"}]
    server.requests = []
    server.drop()
    // The new page is refused too, and then stops.
    await until("the page to be requested", () => server.requests.includes("/path?q=1"))
    await until("its join", () => server.joins.length === 3)
    await page.until(`${ROOT}?.className === 'live-error'`)
    await sleep(PAST_FIRST_RETRY_MS)
    assert.equal(server.joins.length, 3)
    assert.equal(server.requests.filter(url => url === "/path?q=1").length, 1)
  })

  test("a page too large to update is marked until it fits again", async () => {
    expected = ["live page too large"]
    await open(node(["<p>", "</p>"], "one"))
    const marked = `${ROOT}.classList.contains('live-error')`
    for(const [diff, text] of [[{p: {}}, "one"], [node(["<b>", "</b>"], "all"), "all"]]){
      server.push("too_large", {})
      await page.until(marked)
      assert.equal(await page.run(`${ROOT}.classList.contains('live-connected')`), true)
      server.push("diff", {diff})
      await page.until(`!${marked}`)
      assert.equal(await page.run(`${ROOT}.textContent`), text)
    }
    assert.equal(server.joins.length, 1)
  })

  test("a page that fails on the server is joined again", async () => {
    await open(html("<p>one</p>"))
    server.onJoin = () => ["ok", {rendered: html("<p>two</p>")}]
    server.push("phx_error", {})
    await page.until(`${connected} && ${ROOT}.textContent === 'two'`)
    assert.equal(server.joins.length, 2)
  })

  test("follows redirects on this site and refuses others", async () => {
    expected = ["live redirect refused"]
    await open(html("<p>x</p>"))
    for(const to of ["//example.com/", "/\\example.com", "/\t/example.com", "https://example.com/", "javascript:alert(1)", "x", "//", 5]){
      const refused = page.errors.length
      server.push("redirect", {to})
      await until(`${to} to be refused`, () => page.errors.length > refused)
    }
    assert.equal(await page.run("location.pathname"), "/path")
    server.push("redirect", {to: "/next?a=b"})
    await page.until(`location.href === '${server.origin}/next?a=b' && ${connected}`)
  })

  test("an event without a reply makes the page join again", {timeout: 30000}, async () => {
    expected = ["live page out of step"]
    server.onEvent = () => null
    await open(html("<button data-live-click=k>x</button>"))
    await page.click("button")
    await until("a second join", () => server.joins.length === 2, 20000)
  })
})

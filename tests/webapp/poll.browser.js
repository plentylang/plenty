// examples/actor_live.plenty, a live page, with real browser pages. Opt-in:
// PLENTY_BROWSER_TESTS=1 node --test tests/webapp/poll.browser.js
"use strict"
const assert = require("node:assert/strict")
const {after, afterEach, before, beforeEach, describe, test} = require("node:test")
const {Browser, skipReason} = require("./browser.js")
const {Program, withDocumentedPolicy} = require("./program.js")

const SECRET = "the browser tests' own secret, 32 bytes or more"

function replaced(source, from, to){
  const changed = source.replace(from, to)
  assert.notEqual(changed, source)
  return changed
}
const onFourThreads = source =>
  replaced(source, /serve_with_services\((.*), Nothing\)\?/, "serve_with_services_parallel($1, 4, Nothing)?")
const LIFETIME_MS = 3000
const withShortTokens = source =>
  replaced(source, /( +)(pages\.add\()/, `$1pages.lifetime = std.time.milliseconds(${LIFETIME_MS}u32)\n$1$2`)

// A context may have max_tree / 16 values. Names this short reach that limit
// first, while the page itself still fits in max_tree bytes.
const withSmallPages = source =>
  replaced(replaced(source, /( +)(pages\.add\()/, "$1pages.max_tree = 2000\n$1$2"),
    "most_choices: i64 = 20", "most_choices: i64 = 60")

const connected = "document.querySelector('[data-live]')?.className === 'live-connected' && !!document.querySelector('#choices .name')"
const names = "[...document.querySelectorAll('#choices .name')].map(e => e.textContent)"
const votes = "[...document.querySelectorAll('#choices .votes')].map(e => Number(e.textContent))"
const showing = list => `JSON.stringify(${names}) === ${JSON.stringify(JSON.stringify(list))}`
const problem = "document.getElementById('problem')?.textContent ?? ''"

for(const [name, edit] of [["one thread"], ["four threads and the documented policy", source => withDocumentedPolicy(onFourThreads(source))]]){
describe(`the live poll example on ${name}`, {skip: skipReason()}, () => {
  let program, server, browser, pages, expected

  before(async () => {
    program = new Program("examples/actor_live.plenty", edit)
    browser = await Browser.launch()
  })
  after(async () => {
    await browser?.close()
    program?.remove()
  })
  beforeEach(async () => {
    pages = []
    expected = []
    server = await program.start({PORT: "0", SECRET})
  })
  afterEach(async () => {
    const surprises = pages.flatMap(page => page.errors)
      .filter(e => !e.includes("favicon") && !expected.some(x => e.includes(x)))
    for(const page of pages){ await page.close() }
    assert.equal(await server.stop("SIGTERM"), 0)
    assert.deepEqual(surprises, [])
  })

  async function visit(){
    const page = await browser.page()
    pages.push(page)
    await page.open(server.origin)
    await page.until(connected)
    return page
  }

  const act = (page, action, place) => page.click(`button[aria-label="${action} ${place}"]`)

  async function restart(page){
    expected = ["WebSocket"]
    const port = String(server.port)
    assert.equal(await server.stop("SIGTERM"), 0)
    await page.until("document.querySelector('[data-live]').className !== 'live-connected'")
    server = await program.start({PORT: port, SECRET})
  }

  test("without JavaScript the page is readable", async () => {
    const page = await browser.page()
    pages.push(page)
    await page.send("Emulation.setScriptExecutionDisabled", {value: true})
    await page.open(server.origin)
    await page.until("document.querySelector('main') !== null")
    assert.equal(await page.run("document.querySelector('h1').textContent"), "Where shall we eat?")
    assert.equal(await page.run("document.querySelector('[role=status]').textContent"), "Counting the votes")
    assert.equal(await page.run("document.querySelectorAll('form input[name=name]').length"), 1)
  })

  test("a vote moves the row without replacing it", async () => {
    const page = await visit()
    assert.deepEqual(await page.run(names), ["Noodles", "Pizza", "Curry"])
    await page.run("window.row = document.querySelectorAll('#choices li')[2]; 0")
    await act(page, "Vote for", "Curry")
    await page.until(showing(["Curry", "Noodles", "Pizza"]))
    assert.deepEqual(await page.run(votes), [1, 0, 0])
    assert.equal(await page.run("document.querySelector('#choices li') === row"), true)
  })

  test("a vote sends numbers, not the page", async () => {
    const page = await visit()
    await act(page, "Vote for", "Noodles")
    await page.until(`${votes}[0] === 1`)
    await page.send("Network.enable")
    await act(page, "Vote for", "Noodles")
    await page.until(`${votes}[0] === 2`)
    assert.equal(page.frames.length > 0, true)
    for(const frame of page.frames){
      assert.equal(/Noodles|<button|<li/.test(frame), false, frame)
    }
  })

  test("a removed place leaves every page", async () => {
    const [first, second] = [await visit(), await visit()]
    await act(first, "Remove", "Pizza")
    for(const page of [first, second]){ await page.until(showing(["Noodles", "Curry"])) }
    await act(second, "Remove", "Noodles")
    await act(second, "Remove", "Curry")
    for(const page of [first, second]){
      await page.until("document.querySelector('#choices').textContent.trim() === 'Nothing to vote for yet'")
    }
  })

  test("the form explains a mistake while typing and clears once it is accepted", async () => {
    const page = await visit()
    await page.click("form button")
    await page.until(`${problem} === "Write a name first"`)
    await page.click("input[name=name]")
    await page.type("Pizza")
    await page.until(`${problem} === "That is on the list already"`)
    await page.key("Enter", "Enter", "\r")
    await page.until("document.querySelector('[data-live]').className === 'live-connected'")
    assert.equal(await page.run("document.querySelector('input[name=name]').value"), "Pizza", "a refused name can be corrected")
    await page.type(" <b>\u00e9</b>")
    await page.until(`${problem} === ""`)
    await page.key("Enter", "Enter", "\r")
    await page.until(showing(["Noodles", "Pizza", "Curry", "Pizza <b>\u00e9</b>"]))
    await page.until("document.querySelector('input[name=name]').value === ''")
    await page.type("x".repeat(41))
    await page.until(`${problem} === "A name has at most 40 characters"`)
  })

  test("another visitor's vote leaves focus and typed text alone", async () => {
    const [writer, voter] = [await visit(), await visit()]
    await writer.click("input[name=name]")
    await writer.type("Sushi")
    await writer.run("document.querySelector('input[name=name]').setSelectionRange(1, 3)")
    await act(voter, "Vote for", "Pizza")
    await writer.until(showing(["Pizza", "Noodles", "Curry"]))
    assert.deepEqual(await writer.run(`(() => {
      const field = document.activeElement
      return [field.name, field.value, field.selectionStart, field.selectionEnd]
    })()`), ["name", "Sushi", 1, 3])
  })

  test("votes from two pages at once are all counted", async () => {
    const both = [await visit(), await visit()]
    await Promise.all(both.map(page => page.run(`(async () => {
      for(let i = 0; i < 10; i++){
        document.querySelector('button[aria-label="Vote for Curry"]').click()
        await new Promise(resolve => setTimeout(resolve, 5))
      }
    })()`)))
    for(const page of both){
      await page.until(`${votes}[0] === 20`)
      assert.deepEqual(await page.run(names), ["Curry", "Noodles", "Pizza"])
    }
  })

  test("a value the page never offered is ignored", async () => {
    const page = await visit()
    for(const id of ["x", "-1", "99", "9".repeat(30)]){
      await page.run(`document.querySelector('button[aria-label="Vote for Pizza"]').setAttribute("data-value-id", "${id}")`)
      await act(page, "Vote for", "Pizza")
    }
    await act(page, "Vote for", "Curry")
    await page.until(showing(["Curry", "Noodles", "Pizza"]))
    assert.deepEqual(await page.run(votes), [1, 0, 0])
  })

  test("after a restart the page continues with its typed text", async () => {
    const page = await visit()
    await act(page, "Vote for", "Curry")
    await page.until(showing(["Curry", "Noodles", "Pizza"]))
    await page.run("window.same = true; 0")
    await page.click("input[name=name]")
    await page.type("Pizza")
    await restart(page)
    // The votes were in memory; the edited form is checked again.
    await page.until(showing(["Noodles", "Pizza", "Curry"]), 30000)
    await page.until(`${problem} === "That is on the list already"`)
    assert.equal(await page.run("document.querySelector('input[name=name]').value"), "Pizza")
    assert.equal(await page.run("window.same"), true, "the page was not loaded again")
    await act(page, "Vote for", "Pizza")
    await page.until(showing(["Pizza", "Noodles", "Curry"]))
  })
})
}

describe("the live poll example with short-lived tokens", {skip: skipReason()}, () => {
  test("a page whose token has expired is loaded again", async () => {
    const program = new Program("examples/actor_live.plenty", withShortTokens)
    let browser, server
    try {
      server = await program.start({PORT: "0", SECRET})
      browser = await Browser.launch()
      const page = await browser.page()
      await page.open(server.origin)
      await page.until(connected)
      await page.run("window.same = true; 0")
      // The token matters only when joining, so the page lives on without it.
      await page.until(`performance.now() > ${LIFETIME_MS + 1000}`)
      await act(page, "Vote for", "Curry")
      await page.until(showing(["Curry", "Noodles", "Pizza"]))
      const port = String(server.port)
      await server.stop("SIGTERM")
      server = await program.start({PORT: port, SECRET})
      await page.until(`window.same === undefined && ${connected}`, 30000)
      assert.deepEqual(await page.run(names), ["Noodles", "Pizza", "Curry"])
    } finally {
      await browser?.close()
      await server?.stop("SIGTERM")
      program.remove()
    }
  })
  const act = (page, action, place) => page.click(`button[aria-label="${action} ${place}"]`)
})

describe("the live poll example with a small page limit", {skip: skipReason()}, () => {
  test("a page that outgrows the limit says so, and goes on once it fits", async () => {
    const program = new Program("examples/actor_live.plenty", withSmallPages)
    let browser, server
    try {
      server = await program.start({PORT: "0", SECRET})
      browser = await Browser.launch()
      const [first, second] = [await browser.page(), await browser.page()]
      for(const page of [first, second]){
        await page.open(server.origin)
        await page.until(connected)
        await page.run("window.same = true; 0")
      }
      const failed = "document.querySelector('[data-live]').classList.contains('live-error')"
      const shown = ["Noodles", "Pizza", "Curry"]
      while(!await first.run(failed)){
        assert.ok(shown.length < 60, "the limit was never reached")
        const place = `p${shown.length}`
        await first.click("input[name=name]")
        await first.run("document.querySelector('input[name=name]').select()")
        await first.type(place)
        await first.key("Enter", "Enter", "\r")
        await first.until(`${failed} || ${showing([...shown, place])}`)
        if(!await first.run(failed)){ shown.push(place) }
      }
      assert.ok(shown.length > 3, "the first page fits")
      await second.until(failed)
      for(const page of [first, second]){
        assert.deepEqual(await page.run(names), shown, "the last list that fits stays")
      }

      // The ballot holds the place that did not fit, so it appears now.
      await second.click('button[aria-label="Remove Noodles"]')
      for(const page of [first, second]){
        await page.until(`!${failed} && !(${showing(shown)})`)
        const list = await page.run(names)
        assert.deepEqual(list.slice(0, -1), shown.slice(1))
        assert.equal(await page.run("window.same"), true, "the page was not loaded again")
        assert.equal(await page.run("document.querySelector('[data-live]').classList.contains('live-connected')"), true)
      }
    } finally {
      await browser?.close()
      await server?.stop("SIGTERM")
      program.remove()
    }
  })
})

// Live pages of visitors with a session, tests/webapp/members.plenty. Opt-in:
// PLENTY_BROWSER_TESTS=1 node --test tests/webapp/members.browser.js
"use strict"
const assert = require("node:assert/strict")
const {after, before, describe, test} = require("node:test")
const {Browser, skipReason} = require("./browser.js")
const {Program} = require("./program.js")

const connected = "document.querySelector('[data-live]')?.className === 'live-connected'"
const count = n => `document.querySelector('[data-live-click]')?.textContent === '${n}'`

describe("live pages with sessions", {skip: skipReason()}, () => {
  let program, server, browsers

  before(async () => {
    program = new Program("tests/webapp/members.plenty")
    server = await program.start()
    browsers = [await Browser.launch(), await Browser.launch()] // one for each visitor
  })
  after(async () => {
    for(const browser of browsers || []){ await browser.close() }
    await server?.stop("SIGTERM")
    program?.remove()
  })

  async function visit(browser, path){
    const page = await browser.page()
    await page.send("Network.enable")
    await page.open(server.origin + path)
    await page.until(connected)
    return page
  }

  test("logging out in one tab logs out the other, and nobody else", async () => {
    const first = await visit(browsers[0], "/login?ada")
    const second = await visit(browsers[0], "/")
    const bob = await visit(browsers[1], "/login?bob")
    await first.click("[data-live-click]")
    for(const page of [first, second, bob]){ await page.until(count(1)) }

    await second.send("Page.bringToFront")
    await first.open(`${server.origin}/logout`)
    for(const page of [first, second]){
      await page.until("document.body?.innerText.includes('Log in first')")
    }
    assert.equal(second.opened, 2, "one new connection, refused")
    assert.deepEqual(second.errors.filter(e => !e.includes("favicon") && !e.includes("live page refused")), [])

    await bob.click("[data-live-click]")
    await bob.until(count(2))
    assert.deepEqual([bob.opened, bob.closed], [1, 0], "the same connection throughout")

    await second.open(`${server.origin}/login?ada`)
    await second.until(connected)
    // A new page counts from 0 and tells the others.
    await second.click("[data-live-click]")
    for(const page of [second, bob]){ await page.until(count(1)) }
  })

  test("a page belongs to its visitor, whoever has its HTML", async () => {
    const ada = await visit(browsers[0], "/login?ada")
    const page = await ada.run("({...document.querySelector('[data-live]').dataset})")
    const joins = async visitor => visitor.run(`new Promise(resolve => {
      const socket = new Phoenix.Socket("/socket")
      socket.connect()
      const settle = answer => { socket.disconnect(); resolve(answer) }
      socket.channel("lv:${page.live}", {session: ${JSON.stringify(page.session)}, url: "/"}).join()
        .receive("ok", () => settle("ok")).receive("error", ({reason}) => settle(reason))
    })`)
    const bob = await visit(browsers[1], "/login?bob")
    assert.equal(await joins(bob), "unauthorized")
    assert.equal(await joins(ada), "ok", "the same join from its own visitor")
    await bob.open(`${server.origin}/logout`)
    await bob.until("document.body?.innerText.includes('Log in first') && document.readyState === 'complete'")
    assert.equal(await joins(bob), "unauthorized", "without a session")
  })
})

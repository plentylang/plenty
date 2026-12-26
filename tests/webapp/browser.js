// Drives a headless Chromium-family browser over its DevTools protocol, with a
// profile and a debugging port of its own.
"use strict"
const {spawn} = require("node:child_process")
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const {setTimeout: sleep} = require("node:timers/promises")

const DEADLINE_MS = 15000
const CANDIDATES = ["brave-browser", "google-chrome", "chromium", "chromium-browser"]

// Why browser tests cannot run here, or false.
function skipReason(){
  if(process.env.PLENTY_BROWSER_TESTS !== "1"){ return "set PLENTY_BROWSER_TESTS=1 to run browser tests" }
  const file = findBrowser()
  if(!file){ return "no Chromium-family browser found; set PLENTY_BROWSER to one" }
  return fs.existsSync(file) ? false : `PLENTY_BROWSER names no file: ${file}`
}

function findBrowser(){
  if(process.env.PLENTY_BROWSER){ return process.env.PLENTY_BROWSER }
  const directories = (process.env.PATH || "").split(path.delimiter)
  return directories.flatMap(d => CANDIDATES.map(name => path.join(d, name))).find(file => fs.existsSync(file))
}

async function until(what, condition, ms = DEADLINE_MS){
  const deadline = Date.now() + ms
  for(;;){
    const value = await condition()
    if(value){ return value }
    if(Date.now() > deadline){ throw new Error(`timed out waiting for ${what}`) }
    await sleep(15)
  }
}

class Browser {
  static async launch(){
    const browser = new Browser()
    browser.profile = fs.mkdtempSync(path.join(os.tmpdir(), "plenty-browser-"))
    // Port 0 picks a free port, so a browser already being debugged is safe.
    // The resolver rule keeps the browser's own traffic off the network.
    browser.child = spawn(findBrowser(), [
      "--headless=new", `--user-data-dir=${browser.profile}`, "--remote-debugging-port=0",
      "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
      "--disable-component-update", "--disable-sync", "--disable-extensions", "--disable-gpu",
      // Pages behind another one keep their timers on time.
      "--disable-background-timer-throttling",
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1", "about:blank"
    ], {stdio: "ignore", detached: true})
    browser.exited = new Promise(resolve => {
      browser.child.on("exit", resolve)
      browser.child.on("error", resolve)
    })
    try {
      const file = path.join(browser.profile, "DevToolsActivePort")
      const [port, route] = await until("the browser to start", () => {
        const lines = fs.existsSync(file) ? fs.readFileSync(file, "utf8").split("\n") : []
        return lines.length >= 2 && lines
      })
      await browser.connect(`ws://127.0.0.1:${port}${route}`)
    } catch(error){
      await browser.close()
      throw error
    }
    return browser
  }

  async connect(url){
    this.calls = new Map()
    this.sessions = new Map()
    this.nextId = 0
    this.socket = new WebSocket(url)
    await new Promise((resolve, reject) => {
      this.socket.onopen = resolve
      this.socket.onerror = () => reject(new Error("cannot reach the browser"))
    })
    this.socket.onmessage = ({data}) => {
      const message = JSON.parse(data)
      if(!message.id){ return this.sessions.get(message.sessionId)?.notice(message) }
      const {resolve, reject} = this.calls.get(message.id)
      this.calls.delete(message.id)
      message.error ? reject(new Error(message.error.message)) : resolve(message.result)
    }
  }

  send(method, params = {}, sessionId){
    const id = ++this.nextId
    return new Promise((resolve, reject) => {
      this.calls.set(id, {resolve, reject})
      this.socket.send(JSON.stringify({id, method, params, sessionId}))
    })
  }

  async page(){
    const {targetId} = await this.send("Target.createTarget", {url: "about:blank"})
    const {sessionId} = await this.send("Target.attachToTarget", {targetId, flatten: true})
    const page = new Page(this, targetId, sessionId)
    this.sessions.set(sessionId, page)
    for(const domain of ["Page", "Runtime", "Log"]){ await page.send(`${domain}.enable`) }
    return page
  }

  async close(){
    // Asked to close, the browser also ends its crash handler, which has left
    // the process group. The group is stopped in case it does not answer; the
    // command may be a wrapper script.
    if(this.socket?.readyState === WebSocket.OPEN){
      this.send("Browser.close").catch(() => {})
      await Promise.race([this.exited, sleep(5000, null, {ref: false})])
      this.socket.close()
    }
    try { process.kill(-this.child.pid, "SIGTERM") } catch {}
    await this.exited
    fs.rmSync(this.profile, {recursive: true, force: true, maxRetries: 10, retryDelay: 100})
  }
}

class Page {
  constructor(browser, targetId, sessionId){
    // `frames` are the texts received on WebSockets, `opened` and `closed` count
    // WebSockets, all once Network is enabled.
    Object.assign(this, {browser, targetId, sessionId, errors: [], frames: [], opened: 0, closed: 0})
  }

  send(method, params){ return this.browser.send(method, params, this.sessionId) }

  notice({method, params}){
    if(method === "Runtime.exceptionThrown"){
      this.errors.push(params.exceptionDetails.exception?.description || params.exceptionDetails.text)
    } else if(method === "Runtime.consoleAPICalled" && params.type === "error"){
      this.errors.push(params.args.map(a => a.value ?? a.description).join(" "))
    } else if(method === "Log.entryAdded" && params.entry.level === "error"){
      this.errors.push(`${params.entry.text} ${params.entry.url || ""}`.trim())
    } else if(method === "Network.webSocketFrameReceived"){
      this.frames.push(params.response.payloadData)
    } else if(method === "Network.webSocketCreated"){
      this.opened++
    } else if(method === "Network.webSocketClosed"){
      this.closed++
    }
  }

  async open(url){ await this.send("Page.navigate", {url}) }

  // The JSON value of an expression or promise evaluated in the page.
  async run(expression){
    const {result, exceptionDetails} = await this.send("Runtime.evaluate",
      {expression, awaitPromise: true, returnByValue: true, userGesture: true})
    if(exceptionDetails){ throw new Error(exceptionDetails.exception?.description || exceptionDetails.text) }
    return result.value
  }

  async until(expression, ms){
    try {
      // An evaluation fails while the page is being replaced.
      return await until(expression, () => this.run(expression).catch(() => false), ms)
    } catch(error){
      const state = await this.run(`JSON.stringify({url: location.href, hidden: document.hidden,
        focus: document.activeElement?.outerHTML.slice(0, 200), value: document.activeElement?.value,
        text: document.body?.innerText.slice(0, 1000)})`).catch(String)
      throw new Error(`${error.message}\nthe page: ${state}\nits errors: ${JSON.stringify(this.errors)}`)
    }
  }

  // Types as a user would, into whatever has the focus.
  type(text){ return this.send("Input.insertText", {text}) }

  async key(key, code = key, text){
    await this.send("Input.dispatchKeyEvent", {type: "keyDown", key, code, text})
    await this.send("Input.dispatchKeyEvent", {type: "keyUp", key, code})
  }

  // A real mouse click in the middle of an element.
  async click(selector){
    const [x, y] = await this.run(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)})
      element.scrollIntoView({block: "nearest"})
      const box = element.getBoundingClientRect()
      return [box.x + box.width / 2, box.y + box.height / 2]
    })()`)
    for(const type of ["mousePressed", "mouseReleased"]){
      await this.send("Input.dispatchMouseEvent", {type, x, y, button: "left", clickCount: 1})
    }
  }

  close(){ return this.browser.send("Target.closeTarget", {targetId: this.targetId}) }
}

module.exports = {Browser, skipReason, until}

// Compiles Plenty programs and runs them as servers for browser tests.
"use strict"
const {execFileSync, spawn} = require("node:child_process")
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const {until} = require("./browser.js")

const ROOT = path.join(__dirname, "..", "..")
const COMPILER = process.env.PLENTY || path.join(ROOT, "target", "debug", "plenty")

// A compiled program; `edit` changes the source first.
class Program {
  constructor(file, edit){
    this.directory = fs.mkdtempSync(path.join(os.tmpdir(), "plenty-program-"))
    this.binary = path.join(this.directory, "server")
    let source = path.join(ROOT, file)
    if(edit){
      const changed = edit(fs.readFileSync(source, "utf8"))
      // include_bytes reads from the source's directory.
      for(const [, name] of changed.matchAll(/include_bytes\("([^"]+)"\)/g)){
        fs.copyFileSync(path.join(path.dirname(source), name), path.join(this.directory, name))
      }
      source = path.join(this.directory, "server.plenty")
      fs.writeFileSync(source, changed)
    }
    try {
      execFileSync(COMPILER, ["--compile", source, "-o", this.binary], {stdio: ["ignore", "ignore", "inherit"]})
    } catch(error){
      this.remove()
      throw error
    }
  }

  // Resolves once the program has printed its port, alone or in a URL.
  async start(env = {}){
    const child = spawn(this.binary, {env: {...process.env, ...env}, stdio: ["pipe", "pipe", "inherit"]})
    const server = {output: "", child}
    child.stdout.on("data", data => { server.output += data })
    server.exited = new Promise(resolve => child.on("exit", (code, signal) => resolve(signal || code)))
    server.stop = signal => { signal ? child.kill(signal) : child.stdin.end("x"); return server.exited }
    try {
      const [, port] = await until("the server to start", () => {
        if(child.exitCode !== null){ throw new Error(`the server exited with ${child.exitCode}`) }
        return server.output.match(/^(?:http:\/\/127\.0\.0\.1:)?(\d+)\/?\n/)
      })
      server.port = Number(port)
      server.origin = `http://127.0.0.1:${port}`
    } catch(error){
      child.kill()
      throw error
    }
    return server
  }

  remove(){ fs.rmSync(this.directory, {recursive: true, force: true}) }
}

module.exports = {Program}

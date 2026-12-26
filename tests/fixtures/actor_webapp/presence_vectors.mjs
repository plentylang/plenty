// Recomputes the states in presence_vectors.txt with the real Presence class:
//
//   node presence_vectors.mjs phoenix.min.js < presence_vectors.txt
//
// Input lines are `join`, or an event and its payload. After each one, the
// output has the state that phoenix.js then holds. Old states are dropped.
import {readFileSync} from "node:fs"
import {runInThisContext} from "node:vm"

runInThisContext(readFileSync(process.argv[2], "utf8"))
const {Presence} = globalThis.Phoenix
let handlers, joinRef, presence
const out = []
for(const line of readFileSync(0, "utf8").split("\n")){
  if(line === "" || line.startsWith("state\t")){ continue }
  out.push(line)
  const [event, payload] = line.split("\t")
  if(event === "client"){
    handlers = {}
    joinRef = 0
    presence = new Presence({on: (name, call) => { handlers[name] = call }, joinRef: () => joinRef})
  } else if(event === "join"){
    joinRef += 1
  } else {
    handlers[event](JSON.parse(payload))
  }
  out.push("state\t" + JSON.stringify(presence.state))
}
console.log(out.join("\n"))

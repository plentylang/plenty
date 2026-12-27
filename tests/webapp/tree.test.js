// The live page client's tree rules, from the "Live pages" section of the
// std.actor.webapp contract. No browser or package is needed.
"use strict"
const assert = require("node:assert/strict")
const path = require("node:path")
const test = require("node:test")

require(path.join(__dirname, "../../stdlib/std/actor/webapp/assets/live.js"))
const {check, apply, render} = globalThis.PlentyLive.tree

const page = () => check({s: ["<p>", "</p><ul>", "</ul>"], d: ["one", {s: ["<li>", ":", "</li>"], e: [["a", "1"], ["b", "2"], ["c", "3"]]}]})
const list = change => ({p: {1: change}})
const rows = tree => render(tree.d[1])

test("renders text, nodes and lists", () => {
  assert.equal(render("a &amp; b"), "a &amp; b")
  assert.equal(render(page()), "<p>one</p><ul><li>a:1</li><li>b:2</li><li>c:3</li></ul>")
  assert.equal(render(check({s: ["<hr>"], d: []})), "<hr>")
  assert.equal(render(check({s: ["<li>", "</li>"], e: []})), "")
  assert.equal(render(check({s: ["static"], e: [[], []]})), "staticstatic")
})

test("a change of values replaces only those values", () => {
  assert.equal(render(apply(page(), {p: {0: "two"}})), "<p>two</p><ul><li>a:1</li><li>b:2</li><li>c:3</li></ul>")
  assert.deepEqual(apply(page(), {p: {}}), page())
})

test("a value of any form replaces another", () => {
  const node = {s: ["<b>", "</b>"], d: ["x"]}
  assert.equal(render(apply(page(), {p: {0: node}})).slice(0, 15), "<p><b>x</b></p>")
  assert.equal(rows(apply(page(), list("none"))), "none")
  assert.equal(render(apply(page(), node)), "<b>x</b>")
  assert.equal(rows(apply(page(), list({s: ["<i>", "</i>"], e: [["z"]]}))), "<i>z</i>")
})

test("changes nest through nodes, rows and lists", () => {
  const inner = {s: ["[", "]"], e: [["1"]]}
  const old = check({s: ["", ""], d: [{s: ["(", ")"], e: [[{s: ["<", ">"], d: [inner]}]]}]})
  const change = {p: {0: {n: 1, r: {0: {0: {p: {0: {n: 2, r: {0: {0: "9"}}, a: [["2"]]}}}}}}}}
  assert.equal(render(apply(old, change)), "(<[9][2]>)")
})

test("a list changes rows, grows and shrinks", () => {
  assert.equal(rows(apply(page(), list({n: 3, r: {1: {1: "20"}}}))), "<li>a:1</li><li>b:20</li><li>c:3</li>")
  assert.equal(rows(apply(page(), list({n: 4, a: [["d", "4"]]}))), "<li>a:1</li><li>b:2</li><li>c:3</li><li>d:4</li>")
  assert.equal(rows(apply(page(), list({n: 1}))), "<li>a:1</li>")
  assert.equal(rows(apply(page(), list({n: 1, r: {0: {0: "z"}}}))), "<li>z:1</li>")
  assert.equal(rows(apply(page(), list({n: 0}))), "")
})

test("the old tree is never modified", () => {
  const old = page()
  const before = structuredClone(old)
  apply(old, {p: {0: "x", 1: {n: 4, r: {0: {0: "z"}}, a: [["d", "4"]]}}})
  assert.deepEqual(old, before)
  // A change whose second half is malformed must not leave its first half.
  assert.throws(() => apply(old, {p: {0: "x", 1: {n: 99}}}))
  assert.deepEqual(old, before)
})

test("malformed trees are refused", () => {
  for(const tree of [
    undefined, null, 1, true, [], {}, {s: ["a"]}, {d: []}, {s: "a", d: []}, {s: [1], d: []},
    {s: ["a"], d: ["x"]}, {s: ["a", "b"], d: []}, {s: ["a", "b"], d: [1]}, {s: ["a", "b"], d: [null]},
    {s: ["a", "b"], d: {0: "x"}}, {s: ["a"], d: [], e: []}, {s: ["a"], d: [], x: 1},
    {s: ["a", "b"], e: {}}, {s: ["a", "b"], e: ["x"]}, {s: ["a", "b"], e: [["x", "y"]]},
    {s: ["a", "b"], e: [["x"], []]}, {p: {}}, {n: 0}
  ]){ assert.throws(() => check(tree), TypeError, JSON.stringify(tree)) }
})

test("changes that do not fit the tree are refused", () => {
  for(const change of [
    {p: {2: "x"}}, {p: {"-1": "x"}}, {p: {"01": "x"}}, {p: {length: "x"}}, {p: {__proto__x: "x"}}, {p: ["x"]}, {p: null},
    {p: {0: null}}, {p: {0: {p: {0: "x"}}}}, {p: {0: {n: 0}}}, {p: {}, s: []}, {n: 0},
    list({p: {}}), list({n: -1}), list({n: 1.5}), list({n: "3"}), list({n: 4}), list({n: 2 ** 40}),
    list({n: 3, r: {3: {0: "x"}}}), list({n: 1, r: {1: {0: "x"}}}), list({n: 3, r: {0: {2: "x"}}}), list({n: 3, r: null}),
    list({n: 4, a: [["d"]]}), list({n: 4, a: "d"}), list({n: 0, a: [["d", "4"]]}), list({n: 5, a: [["d", "4"]]}),
    list({n: 3, x: 1})
  ]){ assert.throws(() => apply(page(), change), TypeError, JSON.stringify(change)) }
  assert.throws(() => apply("text", {p: {}}), TypeError)
})

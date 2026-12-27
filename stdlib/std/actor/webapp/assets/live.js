// Live pages for std.actor.webapp.
//
// Joins the channel `lv:<id>` of every `<div data-live="<id>">`, keeps the
// rendered tree the server sends, and patches the page when it changes. Load
// with `defer` after phoenix.min.js:
//
//   <script defer src="/phoenix.js"></script>
//   <script defer src="/live.js" data-socket="/live"></script>
//
// Trust boundary: every string in a tree is HTML from the server's checked
// template engine, which has already escaped dynamic text for its position.
// This file inserts it as markup and does not sanitize it, so the socket must
// lead to the origin that served the page. Text typed by the user reaches the
// page only through the server. A tree of the wrong shape is refused whole.
//
// No eval, inline script or inline style, so a strict Content-Security-Policy
// works. With `require-trusted-types-for 'script'`, allow the policy
// `plenty-live`.
(() => {
  "use strict"

  const DEBOUNCE_MS = 250
  const MAX_RETRY_MS = 30000

  // --- Trees: plain data, no DOM -------------------------------------------

  const has = Object.hasOwn
  const isObject = v => v !== null && typeof v === "object" && !Array.isArray(v)
  const isNode = v => isObject(v) && has(v, "d")
  const isList = v => isObject(v) && has(v, "e")

  function check(ok, why){
    if(!ok){ throw new TypeError(`malformed live tree: ${why}`) }
  }

  function only(object, ...names){
    check(Object.keys(object).every(name => names.includes(name)), "unknown field")
  }

  function checkValues(statics, values){
    check(Array.isArray(values) && statics.length === values.length + 1, "wrong number of values")
    values.forEach(checkValue)
  }

  // Returns `value` after checking its shape all the way down.
  function checkValue(value){
    if(typeof value === "string"){ return value }
    check(isObject(value), "expected text, a node or a list")
    check(Array.isArray(value.s) && value.s.every(s => typeof s === "string"), "bad static text")
    if(has(value, "d")){
      only(value, "s", "d")
      checkValues(value.s, value.d)
    } else {
      only(value, "s", "e")
      check(Array.isArray(value.e), "expected values or rows")
      value.e.forEach(row => checkValues(value.s, row))
    }
    return value
  }

  // A copy of `values` with the changes in `{"<index>": change}` applied.
  function changeValues(values, changes){
    const result = values.slice()
    for(const [index, change] of indexed(changes, values.length)){
      result[index] = apply(values[index], change)
    }
    return result
  }

  function indexed(changes, length){
    check(isObject(changes), "expected changes by index")
    return Object.entries(changes).map(([key, change]) => {
      check(/^(0|[1-9]\d*)$/.test(key) && Number(key) < length, "index out of range")
      return [Number(key), change]
    })
  }

  // The tree after `change`. Never modifies `old`, and throws if the change is
  // malformed or does not fit it.
  function apply(old, change){
    if(isObject(change) && has(change, "p")){
      only(change, "p")
      check(isNode(old), "changed values of something other than a node")
      return {s: old.s, d: changeValues(old.d, change.p)}
    }
    if(isObject(change) && has(change, "n")){
      only(change, "n", "r", "a")
      check(isList(old), "changed rows of something other than a list")
      const added = has(change, "a") ? change.a : []
      check(Array.isArray(added), "expected appended rows")
      const kept = change.n - added.length
      check(Number.isInteger(change.n) && kept >= 0 && kept <= old.e.length, "wrong list length")
      const rows = old.e.slice(0, kept)
      for(const [index, changes] of indexed(has(change, "r") ? change.r : {}, kept)){
        rows[index] = changeValues(rows[index], changes)
      }
      added.forEach(row => checkValues(old.s, row))
      return {s: old.s, e: rows.concat(added)}
    }
    return checkValue(change)
  }

  // The HTML of a checked tree.
  function render(value){
    if(typeof value === "string"){ return value }
    const join = values => value.s.reduce((html, text, i) => html + render(values[i - 1]) + text)
    return isNode(value) ? join(value.d) : value.e.map(join).join("")
  }

  // --- Patching the page ---------------------------------------------------

  // `<input name="matches">` hides the `matches` of its form, and
  // `<form name="activeElement">` that of the document. So whatever may be a
  // form, or is the document, is read through its prototype.
  const get = (node, name) => Reflect.get(Object.getPrototypeOf(node), name, node)
  const set = (node, name, value) => Reflect.set(Object.getPrototypeOf(node), name, value, node)
  const call = (node, name, ...args) => Reflect.apply(get(node, name), node, args)
  const attribute = (element, name) => call(element, "getAttribute", name)
  const hasAttribute = (element, name) => call(element, "hasAttribute", name)

  const policy = globalThis.trustedTypes?.createPolicy("plenty-live", {createHTML: html => html})
  // `open` as the server last rendered it; the user may have toggled it since.
  const serverOpen = new WeakMap()
  // Controls that do not show the server's newest value yet.
  const stale = new WeakSet()
  // Controls that show what the user entered, not what the server assigned,
  // with the number of that input.
  const touched = new WeakMap()
  let inputs = 0
  // Controls with nothing newer than a submit that the server has accepted:
  // from then on its values count.
  const submitted = new WeakSet()
  // The form whose submit button a mouse button or finger is on.
  let pressed = null

  const CONTROLS = "input, textarea, select"
  const isElement = node => get(node, "nodeType") === Node.ELEMENT_NODE
  const opens = element => call(element, "matches", "details, dialog")
  const checks = element => call(element, "matches", "input[type=checkbox], input[type=radio]")
  const hasControls = element =>
    call(element, "matches", CONTROLS) || call(element, "querySelector", CONTROLS) !== null
  // A control with another name is another field, and must not get the text.
  // Nor may the choice of one option become that of another.
  const kind = node => !isElement(node) || !call(node, "matches", CONTROLS) ? get(node, "nodeName") :
    `${get(node, "nodeName")} ${get(node, "name")}${checks(node) ? ` ${get(node, "value")}` : ""}`
  const next = node => get(node, "nextSibling")
  const noteOpen = scope => scope.querySelectorAll("details, dialog").forEach(element =>
    serverOpen.set(element, element.hasAttribute("open")))

  function keyOf(node){
    if(!isElement(node)){ return null }
    const id = get(node, "id")
    if(id){ return `#${id}` }
    return hasAttribute(node, "data-key") ? `=${attribute(node, "data-key")}` : null
  }

  // Moves `node` within its parent, keeping focus and scroll positions.
  function move(parent, node, before){
    if(get(parent, "moveBefore")){ return call(parent, "moveBefore", node, before) }
    const scrolled = (isElement(node) ? [node, ...call(node, "querySelectorAll", "*")] : [])
      .map(e => [e, get(e, "scrollLeft"), get(e, "scrollTop")]).filter(([, left, top]) => left || top)
    call(parent, "insertBefore", node, before)
    for(const [element, left, top] of scrolled){
      set(element, "scrollLeft", left)
      set(element, "scrollTop", top)
    }
  }

  // Makes the children of `root` match `html`, reusing the nodes that match.
  // `held(control)` is "keep" for a control whose input must stay as it is,
  // and "later" if the server's value may replace it afterwards.
  function patch(root, html, {held = () => null, updated = () => {}} = {}){
    const template = call(document, "createElement", "template")
    template.innerHTML = policy ? policy.createHTML(html) : html
    noteOpen(template.content)
    const focused = get(document, "activeElement")
    const selection = root.contains(focused) && typeof focused.selectionStart === "number" &&
      [focused.selectionStart, focused.selectionEnd, focused.selectionDirection]
    // Markup that checks a button unchecks the others of its group, which may
    // not have been reached yet.
    const chosen = new Set(call(root, "querySelectorAll", "input[type=radio]:checked"))
    const radios = [] // chosen before, and not given up to the server
    const assigned = [] // checked by the server
    patchChildren(root, template.content)
    for(const radio of radios){
      if(!assigned.some(other => sameGroup(radio, other))){ radio.checked = true }
    }
    if(root.contains(focused) && focused !== get(document, "activeElement")){
      call(focused, "focus", {preventScroll: true})
      if(selection){ focused.setSelectionRange(...selection) }
    }

    // Both functions return whether they changed anything.
    function patchChildren(parent, source){
      const wanted = [...get(source, "childNodes")]
      const keys = new Map() // old node -> its key, null if another has it
      const keyed = new Map()
      const surplus = new Map() // unkeyed elements left, old minus wanted
      const count = (node, by) => surplus.set(kind(node), (surplus.get(kind(node)) || 0) + by)
      for(const node of get(parent, "childNodes")){
        const key = keyOf(node)
        const first = key !== null && !keyed.has(key)
        keys.set(node, first ? key : null)
        if(first){ keyed.set(key, node) } else if(isElement(node)){ count(node, 1) }
      }
      // How each wanted node finds its old one: by key, or by kind if it has
      // no key or repeats one.
      const seen = new Set()
      const plans = wanted.map(node => {
        const key = keyOf(node)
        const unkeyed = key === null || seen.has(key)
        seen.add(key)
        if(unkeyed && isElement(node)){ count(node, -1) }
        const old = unkeyed ? null : keyed.get(key)
        return {node, unkeyed, old: old && kind(old) === kind(node) ? old : null}
      })
      let changed = false
      // Everything before `cursor` is finished; the rest is not matched yet.
      let cursor = get(parent, "firstChild")
      const drop = node => {
        if(node === cursor){ cursor = next(node) }
        if(isElement(node) && keys.get(node) === null){ count(node, -1) }
        call(node, "remove")
        changed = true
      }
      const gone = old => keys.get(old) && !seen.has(keys.get(old))
      for(const {node, unkeyed, old} of plans){
        while(cursor && gone(cursor)){ drop(cursor) }
        const match = unkeyed ? unkeyedMatch(node) : old
        if(match){
          if(match === cursor){
            cursor = next(cursor)
          } else {
            move(parent, match, cursor)
            changed = true
          }
          if(patchNode(match, node)){ changed = true }
        } else {
          call(parent, "insertBefore", node, cursor)
          changed = true
        }
        if(unkeyed && !match && isElement(node)){ count(node, 1) }
      }
      while(cursor){ drop(cursor) }
      return changed

      // The next old unkeyed node of the same kind. Another element in between
      // is dropped if there are more of its kind than wanted, or to reach a
      // form control. Otherwise there is no match and `node` is new.
      function unkeyedMatch(node){
        let old = cursor
        while(old){
          const after = next(old)
          if(gone(old)){
            drop(old)
          } else if(!keys.get(old)){
            if(kind(old) === kind(node)){ return old }
            if(!isElement(node)){ return null }
            if(isElement(old) && surplus.get(kind(old)) <= 0 && !worthReaching(node, old)){ return null }
            drop(old)
          }
          old = after
        }
        return null
      }
    }

    function worthReaching(node, over){
      let found = over
      while(found && (keyOf(found) !== null || kind(found) !== kind(node))){ found = next(found) }
      return found && hasControls(found) && !hasControls(over)
    }

    function patchNode(element, wanted){
      if(!isElement(element)){
        if(element.data === wanted.data){ return false }
        element.data = wanted.data
        return true
      }
      if(hasAttribute(element, "data-live-ignore") && hasAttribute(wanted, "data-live-ignore")){ return false }
      const control = call(element, "matches", CONTROLS) ? controlBefore(element) : null
      let changed = patchAttributes(element, wanted)
      if(get(element, "localName") === "textarea"){
        if(element.defaultValue !== wanted.defaultValue){
          element.defaultValue = wanted.defaultValue
          changed = true
        }
      } else if(patchChildren(element, wanted)){
        changed = true
      }
      if(control){ patchControl(element, wanted, control) }
      if(changed){ updated(element) }
      return changed
    }

    function patchAttributes(element, wanted){
      let changed = false
      const own = opens(element)
      for(const {name, namespaceURI, localName} of [...get(element, "attributes")]){
        if(!call(wanted, "hasAttributeNS", namespaceURI, localName) && !(own && name === "open")){
          call(element, "removeAttributeNS", namespaceURI, localName)
          changed = true
        }
      }
      for(const source of get(wanted, "attributes")){
        const {name, namespaceURI, localName, value} = source
        if(call(element, "getAttributeNS", namespaceURI, localName) !== value && !(own && name === "open")){
          call(element, "setAttributeNodeNS", source.cloneNode())
          changed = true
        }
      }
      if(own && serverOpen.get(element) !== wanted.hasAttribute("open")){
        element.toggleAttribute("open", wanted.hasAttribute("open"))
        serverOpen.set(element, wanted.hasAttribute("open"))
        changed = true
      }
      return changed
    }

    // Attributes only set a control's default once the user has touched it,
    // so a value the server changed must also be assigned.
    function controlBefore(element){
      return {rendered: renderedValue(element), shown: element.type === "radio" ? chosen.has(element) : shownValue(element)}
    }

    function patchControl(element, wanted, before){
      const late = stale.delete(element)
      let assign = late || renderedValue(element) !== before.rendered
      if(assign){
        const hold = held(element)
        if(hold){ assign = false }
        if(hold === "later"){ stale.add(element) }
      }
      const radio = element.type === "radio"
      if(assign){
        showRendered(element, before.shown)
        if(radio && element.checked){ assigned.push(element) }
      } else if(element.localName === "select"){
        const values = JSON.parse(before.shown)
        choose(element, option => values.includes(option.value))
      } else if(radio && before.shown){
        radios.push(element)
      }
    }
  }

  // What the user sees in a control now.
  function shownValue(control){
    if(control.localName === "select"){
      return JSON.stringify([...control.options].filter(o => o.selected).map(o => o.value))
    }
    return checks(control) ? control.checked : control.value
  }

  function choose(select, wanted){
    for(const option of select.options){
      if(option.selected !== wanted(option)){ option.selected = !option.selected }
    }
  }

  const sameGroup = (radio, other) => radio === other ||
    radio.name !== "" && other.type === "radio" && other.name === radio.name && other.form === radio.form
  // A choice among radio buttons is made for the whole group.
  const together = control => control.type !== "radio" ? [control] :
    [...call(document, "querySelectorAll", "input[type=radio]")].filter(other => sameGroup(control, other))

  // Gives a control the value in its markup, as a new page would. If that
  // replaces what it showed `before`, it no longer has the user's input.
  function showRendered(control, before = shownValue(control)){
    if(control.localName === "select"){
      const options = [...control.options]
      let marked = options.filter(o => o.defaultSelected)
      if(!control.multiple){
        marked = marked.slice(-1)
        if(!marked.length && control.size <= 1){ marked = options.filter(o => !o.matches(":disabled")).slice(0, 1) }
      }
      choose(control, option => marked.includes(option))
    } else if(checks(control)){
      control.checked = control.defaultChecked
    } else if(control.type !== "file" && control.value !== control.defaultValue){
      control.value = control.defaultValue
    }
    if(shownValue(control) !== before){ together(control).forEach(one => touched.delete(one)) }
  }

  // What the server's markup says about a control, whatever the user did.
  function renderedValue(control){
    if(control.localName === "select"){
      return JSON.stringify([...control.options].filter(o => o.defaultSelected).map(o => o.value))
    }
    return checks(control) ? control.defaultChecked : control.defaultValue
  }

  // Whether the user entered something else than the server has. A submitted
  // value for which a newer one waits is about to go.
  function edited(control){
    if(!touched.has(control) || submitted.has(control) && stale.has(control)){ return false }
    if(control.localName === "select"){
      const untouched = !control.multiple && control.selectedIndex <= 0 &&
        ![...control.options].some(o => o.defaultSelected)
      return !untouched && [...control.options].some(o => o.selected !== o.defaultSelected)
    }
    if(!control.matches("input, textarea") || control.type === "file"){ return false }
    return checks(control) ? control.checked !== control.defaultChecked : control.value !== control.defaultValue
  }

  // --- One page root and its channel ---------------------------------------

  const hooks = {}

  class View {
    constructor(socket, root){
      this.socket = socket
      this.root = root
      this.tree = null
      this.status = "loading" // or "connected", "error", "closed"
      this.pending = new Map() // push -> the element that caused it
      this.hooked = new Map() // element -> its hook
      this.failures = 0
      this.resent = new Set() // unanswered events that repeat a form
      this.lost = 0 // connections that ended before such an answer
      this.newer = new Set() // controls changed after the submit being answered
      this.retry = null // the timer to send forms again
      this.stopped = false // the server's page is too large to send
      noteOpen(root)
      this.callHooks(new Set())
      this.join()
    }

    join(){
      const {live: id, session} = this.root.dataset
      const channel = this.socket.channel(`lv:${id}`, () =>
        // Without the fragment, which browsers never send and may be secret.
        ({session, url: location.pathname + location.search}))
      this.channel = channel
      // A channel this view has replaced can still deliver callbacks.
      const current = callback => payload => { if(channel === this.channel){ callback(payload) } }
      channel.on("diff", current(payload => this.change(payload)))
      // The next difference says that the page fits again.
      channel.on("too_large", current(() => {
        this.stopped = true
        this.setStatus(this.status)
        console.error("live page too large to update")
      }))
      channel.on("redirect", current(payload => redirect(payload)))
      channel.onError(current(() => this.setStatus("loading")))
      channel.onClose(current(() => this.setStatus("closed")))
      channel.join()
        .receive("ok", current(reply => this.joined(reply)))
        .receive("error", current(reply => this.refused(reply)))
      this.setStatus("loading")
    }

    setStatus(status){
      this.status = status
      if(status !== "connected"){
        this.pending.clear()
        clearTimeout(this.retry)
        this.retry = null
        if(this.resent.size){ this.lost++ }
        this.resent.clear()
      }
      const classes = this.root.classList
      classes.toggle("live-connected", status === "connected")
      classes.toggle("live-loading", status === "loading" || this.pending.size > 0)
      classes.toggle("live-error", status === "error" || this.stopped)
    }

    // Every join starts a new page on the server. What the user has entered
    // is kept and sent again.
    joined(reply){
      this.stopped = false
      this.setStatus("connected")
      if(!this.attempt(() => {
        const tree = checkValue(reply.rendered)
        check(isNode(tree), "the page is not a node")
        return tree
      }, true)){ return }
      // A form that makes its handler trap would end every new connection.
      if(!this.lost){ return this.resend() }
      this.retry = setTimeout(() => {
        this.retry = null
        this.resend()
      }, retryDelay(this.lost - 1))
    }

    resend(){
      for(const target of this.root.querySelectorAll("[data-live-change]")){
        if(!(target instanceof HTMLFormElement) && !target.matches(CONTROLS)){ continue }
        // The chosen button of a group speaks for it.
        if(get(target, "type") === "radio" && !target.checked){ continue }
        const controls = [...(get(target, "elements") ?? [target])]
        if(controls.some(edited)){ this.resent.add(this.push("change", target, changeValue(target, target))) }
      }
      if(!this.resent.size){ this.lost = 0 }
    }

    // An expired token needs a new page. So does a page that worked until its
    // visitor logged out; the server decides what to show instead. A token
    // that was never valid, a page too large to send, or more pages than one
    // connection holds, ends the matter. Phoenix's client tries again by
    // itself after other reasons.
    refused(reply){
      this.setStatus("error")
      console.error("live page refused", reply)
      const reason = isObject(reply) ? reply.reason : null
      if(!["expired", "unauthorized", "too_large", "too_many"].includes(reason)){ return }
      const worked = this.tree !== null
      this.leave()
      if(reason === "expired" && (worked || !reloaded) || reason === "unauthorized" && worked){
        reload()
      } else if(![...views.values()].some(view => view.channel)){
        // The server closes a socket without topics, and Phoenix's client
        // would open it again, for ever.
        this.socket.disconnect()
      }
    }

    leave(){
      const channel = this.channel
      this.channel = null
      channel.leave()
    }

    change(payload){
      const shown = this.attempt(() => {
        check(isObject(payload) && has(payload, "diff"), "expected a difference")
        return apply(this.tree, payload.diff)
      }, false)
      if(!shown){ return }
      this.failures = 0
      if(this.stopped){
        this.stopped = false
        this.setStatus(this.status)
      }
    }

    // Shows the tree `next` returns. If it throws, the page stays as it is.
    // `keepInput` keeps what the user has entered.
    attempt(next, keepInput){
      try {
        const tree = next()
        const html = render(tree)
        const updated = new Set()
        patch(this.root, html, {
          held: control => this.held(control, keepInput),
          updated: element => updated.add(element)
        })
        this.tree = tree
        this.callHooks(updated)
        return true
      } catch(error){
        this.fail(error)
        return false
      }
    }

    held(control, keepInput){
      const mine = touched.has(control) && !submitted.has(control)
      if(mine && (keepInput || this.retry !== null || this.newer.has(control))){ return "keep" }
      const focused = get(document, "activeElement")
      if(control === focused && !checks(control)){
        // The server cannot answer input that it is never told of.
        return mine && !reporter(control) ? "keep" : "later"
      }
      // What the user is about to submit must be what they saw.
      if(mine && control.form && (pressed === control.form || submits(focused) === control.form)){ return "later" }
      const sources = [...this.pending.values()]
      if(waiting){ sources.push(waiting.target) }
      return sources.some(source => source === control.form || call(source, "contains", control)) ? "later" : null
    }

    // Shows the values that were held back and need not be any more.
    catchUp(){
      if(this.status !== "connected"){ return }
      for(const control of this.root.querySelectorAll(CONTROLS)){
        if(stale.has(control) && !this.held(control, false)){
          stale.delete(control)
          showRendered(control)
        }
      }
    }

    // The page and the server disagree: join again for a complete page.
    fail(error){
      console.error("live page out of step; joining again", error)
      this.leave()
      this.setStatus("error")
      setTimeout(() => this.join(), retryDelay(this.failures++))
    }

    // Sends an event, or drops it if the page is not connected.
    push(type, target, value, done = () => {}){
      if(this.status !== "connected"){ return }
      const event = attribute(target, `data-live-${type}`)
      const push = this.channel.push("event", {type, event, value})
      const sent = inputs
      this.pending.set(push, target)
      this.setStatus("connected")
      const settle = callback => reply => {
        if(!this.pending.delete(push)){ return }
        if(this.resent.delete(push) && !this.resent.size){ this.lost = 0 }
        this.setStatus("connected")
        callback(reply)
        this.catchUp()
      }
      push.receive("ok", settle(reply => {
        const saved = type === "submit" ? [...get(target, "elements")] : []
        saved.forEach(control => (touched.get(control) > sent ? this.newer : submitted).add(control))
        if(isObject(reply) && has(reply, "diff")){ this.change(reply) }
        this.newer.clear()
        // The answer keeps the form, as after a mistake: nothing was saved.
        if(type === "submit" && attribute(target, "data-live-reset") === "false"){
          saved.forEach(control => submitted.delete(control))
        }
        if(this.status === "connected"){ done() }
      }))
      push.receive("error", settle(reply => {
        console.error(`live event ${event} failed`, reply)
        const detail = {name: event, reason: isObject(reply) ? reply.reason : undefined}
        // An update may have removed the element since.
        const source = get(target, "isConnected") ? target : this.root
        call(source, "dispatchEvent", new CustomEvent("live-refused", {bubbles: true, detail}))
      }))
      // The reply may have carried a difference that is now lost.
      push.receive("timeout", settle(() => this.fail(new Error(`no reply to ${event}`))))
      return push
    }

    callHooks(updated){
      const run = (hook, name, element) => {
        try { hook[name]?.(element) } catch(error){ console.error("live hook failed", error) }
      }
      for(const [element, hook] of this.hooked){
        if(!this.root.contains(element)){
          this.hooked.delete(element)
          run(hook, "destroyed", element)
        } else if(updated.has(element)){
          run(hook, "updated", element)
        }
      }
      for(const element of this.root.querySelectorAll("[data-live-hook]")){
        const name = attribute(element, "data-live-hook")
        if(!this.hooked.has(element) && has(hooks, name)){
          this.hooked.set(element, hooks[name])
          run(hooks[name], "mounted", element)
        }
      }
    }
  }

  // Whether this page is itself a reload for an expired token. If its first
  // join is refused as expired too, the clock or a cache is wrong and another
  // reload would not help.
  const RELOADED = "plenty-live-reloaded"
  let reloaded = false

  function takeReloaded(){
    try {
      reloaded = sessionStorage.getItem(RELOADED) !== null
      sessionStorage.removeItem(RELOADED)
    } catch {
      reloaded = true // without storage a repeat could not be noticed
    }
  }

  function reload(){
    try { sessionStorage.setItem(RELOADED, "1") } catch {}
    location.reload()
  }

  // Follows a redirect to a path on this site, and refuses any other.
  function redirect(payload){
    const to = isObject(payload) ? payload.to : null
    const local = typeof to === "string" && to.startsWith("/") && URL.canParse(to, location.origin)
    const url = local && new URL(to, location.origin)
    if(url && url.origin === location.origin){
      location.assign(url.href)
    } else {
      console.error("live redirect refused", payload)
    }
  }

  // --- Events ----------------------------------------------------------------

  const retryDelay = failures => Math.min(1000 * 2 ** failures, MAX_RETRY_MS)
  const views = new Map()
  let waiting = null // the change event being debounced

  // The view and element bound to this kind of event, or null.
  function binding(event, type){
    const target = event.target instanceof Element &&
      (type === "change" ? reporter(event.target) : call(event.target, "closest", `[data-live-${type}]`))
    const view = target && views.get(call(target, "closest", "[data-live]"))
    return view ? {view, target} : null
  }

  function dataValues(element){
    const value = Object.create(null)
    for(const {name, value: text} of get(element, "attributes")){
      if(name.startsWith("data-value-")){ value[name.slice("data-value-".length)] = text }
    }
    return value
  }

  // Fields by name; a repeated name gives a list. Files are left out.
  function formValue(form, submitter){
    const value = Object.create(null)
    for(const [name, text] of new FormData(form, submitter)){
      if(typeof text === "string"){ value[name] = has(value, name) ? [].concat(value[name], text) : text }
    }
    return value
  }

  function changeValue(target, control){
    if(target instanceof HTMLFormElement){ return formValue(target, null) }
    let value = checks(control) && !control.checked ? "" : control.value ?? ""
    if(control.multiple && control.localName === "select"){
      const all = [...control.selectedOptions].map(option => option.value)
      if(all.length > 1){ value = all }
    }
    return {[control.name || "value"]: value}
  }

  // Sends the waiting change now, so that events arrive in the order they
  // happened.
  function flush(){
    if(!waiting){ return }
    const {view, target, control, timer} = waiting
    clearTimeout(timer)
    waiting = null
    if(get(target, "isConnected")){ view.push("change", target, changeValue(target, control)) }
  }

  function onClick(event){
    const bound = !event.defaultPrevented && binding(event, "click")
    if(!bound){ return }
    const {view, target} = bound
    if(get(target, "localName") === "a" && (event.ctrlKey || event.metaKey || event.shiftKey)){ return }
    if(call(target, "matches", "a, button")){ event.preventDefault() }
    flush()
    view.push("click", target, dataValues(target))
  }

  // The element that reports the control's edits, or null. A control with a
  // `form` attribute belongs to that form, wherever it is.
  function reporter(control){
    const near = call(control, "closest", "[data-live-change]")
    // An editable or custom element, or the form itself.
    if(!call(control, "matches", CONTROLS)){ return near }
    const form = get(control, "form") ?? null
    if(near && (near === form || !(near instanceof HTMLFormElement))){ return near }
    return form && hasAttribute(form, "data-live-change") ? form : null
  }

  // The form that a click on the element submits, or null. A button without a
  // type is a submit button, but the page handles `data-live-click` itself.
  const submits = element => element && call(element, "matches", "button, input") &&
    /^(submit|image)$/.test(element.type) && !hasAttribute(element, "data-live-click") ? element.form : null

  function onTouch({target}){
    if(!(target instanceof Element)){ return }
    inputs++
    // A custom element can be a field too.
    if(!call(target, "matches", CONTROLS)){ return touched.set(target, inputs) }
    for(const control of together(target)){
      touched.set(control, inputs)
      submitted.delete(control)
      stale.delete(control) // what the user enters now is newer
    }
  }

  function onReset(event){
    if(event.defaultPrevented){ return }
    for(const control of get(event.target, "elements") ?? []){ touched.delete(control) }
  }

  // In a later task: until the next element has the focus, no element has it.
  const catchUp = () => views.forEach(view => view.catchUp())
  const onLeave = () => setTimeout(catchUp)

  const onPress = ({target}) => {
    pressed = target instanceof Element ? submits(call(target, "closest", "button, input")) : null
  }
  // After the click that follows. Safari does not focus a clicked button, so
  // the focus alone does not tell.
  const onRelease = () => setTimeout(() => {
    pressed = null
    catchUp()
  })

  function onInput(event){
    const bound = binding(event, "change")
    if(!bound){ return }
    if(!waiting || waiting.target !== bound.target){ flush() } else { clearTimeout(waiting.timer) }
    const control = event.target
    waiting = {...bound, control, timer: null}
    if(checks(control) || get(control, "localName") === "select"){ return flush() }
    const source = call(control, "closest", "[data-live-debounce]")
    const asked = source && attribute(source, "data-live-debounce")
    waiting.timer = setTimeout(flush, /^\d{1,5}$/.test(asked) ? Number(asked) : DEBOUNCE_MS)
  }

  function onSubmit(event){
    const bound = !event.defaultPrevented && binding(event, "submit")
    if(!bound){ return }
    event.preventDefault()
    flush()
    const {view, target} = bound
    const sent = inputs
    view.push("submit", target, formValue(target, event.submitter), () => {
      // Read after the patch, so the server decides; keep anything newer.
      if((attribute(target, "data-live-reset") ?? "false") !== "false" &&
          ![...get(target, "elements")].some(control => touched.get(control) > sent)){
        call(target, "reset")
      }
    })
  }

  function onKey(event){
    const bound = !event.isComposing && binding(event, "key")
    if(!bound){ return }
    const {view, target} = bound
    const wanted = attribute(target, "data-live-keys")
    if(wanted && !wanted.split(/\s+/).includes(event.key === " " ? "Space" : event.key)){ return }
    flush()
    view.push("key", target, Object.assign(dataValues(target), {key: event.key}))
  }

  const endpoint = (globalThis.document && get(document, "currentScript"))?.dataset.socket || "/live"

  function start(){
    const roots = [...call(document, "querySelectorAll", "[data-live]")].filter(root =>
      !views.has(root) && !call(root, "matches", "[data-live] *"))
    if(views.size || !roots.length){ return }
    takeReloaded()
    call(document, "addEventListener", "click", onClick)
    call(document, "addEventListener", "input", onTouch, true)
    call(document, "addEventListener", "input", onInput)
    call(document, "addEventListener", "reset", onReset)
    call(document, "addEventListener", "focusout", onLeave)
    call(document, "addEventListener", "pointerdown", onPress, true)
    call(document, "addEventListener", "pointerup", onRelease, true)
    call(document, "addEventListener", "pointercancel", onRelease, true)
    call(document, "addEventListener", "submit", onSubmit)
    call(document, "addEventListener", "keydown", onKey)
    const socket = new globalThis.Phoenix.Socket(endpoint)
    for(const root of roots){ views.set(root, new View(socket, root)) }
    socket.connect()
  }

  // `hooks` maps the names in `data-live-hook` to objects with any of
  // `mounted(element)`, `updated(element)` and `destroyed(element)`. Add them
  // in a deferred script or before.
  globalThis.PlentyLive = {hooks, tree: {check: checkValue, apply, render}}

  if(globalThis.document){
    if(get(document, "readyState") === "complete"){
      start()
    } else {
      call(document, "addEventListener", "DOMContentLoaded", start)
      globalThis.addEventListener("load", start)
    }
  }
})()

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

  const policy = globalThis.trustedTypes?.createPolicy("plenty-live", {createHTML: html => html})
  // `open` as the server last rendered it; the user may have toggled it since.
  const serverOpen = new WeakMap()
  // Controls whose new value was held back while an event was on its way.
  const stale = new WeakSet()

  const CONTROLS = "input, textarea, select"
  const isElement = node => node.nodeType === Node.ELEMENT_NODE
  const opens = element => element.matches("details, dialog")
  const checks = element => element.matches("input[type=checkbox], input[type=radio]")
  const hasControls = element => element.matches(CONTROLS) || element.querySelector(CONTROLS) !== null
  const noteOpen = scope => scope.querySelectorAll("details, dialog").forEach(element =>
    serverOpen.set(element, element.hasAttribute("open")))

  function keyOf(node){
    if(!isElement(node)){ return null }
    if(node.id){ return `#${node.id}` }
    return node.hasAttribute("data-key") ? `=${node.getAttribute("data-key")}` : null
  }

  // Moves `node` within its parent, keeping focus and scroll positions.
  function move(parent, node, before){
    if(parent.moveBefore){ return parent.moveBefore(node, before) }
    const scrolled = [node, ...node.querySelectorAll("*")]
      .filter(e => e.scrollTop || e.scrollLeft).map(e => [e, e.scrollLeft, e.scrollTop])
    parent.insertBefore(node, before)
    for(const [element, left, top] of scrolled){
      element.scrollLeft = left
      element.scrollTop = top
    }
  }

  // Makes the children of `root` match `html`, reusing the nodes that match.
  // `held(control)` is "keep" for a control whose input must stay as it is,
  // and "later" if the server's value may replace it in a later patch.
  function patch(root, html, {held = () => null, updated = () => {}} = {}){
    const template = document.createElement("template")
    template.innerHTML = policy ? policy.createHTML(html) : html
    noteOpen(template.content)
    const focused = document.activeElement
    const selection = root.contains(focused) && typeof focused.selectionStart === "number" &&
      [focused.selectionStart, focused.selectionEnd, focused.selectionDirection]
    patchChildren(root, template.content)
    if(root.contains(focused) && focused !== document.activeElement){
      focused.focus({preventScroll: true})
      if(selection){ focused.setSelectionRange(...selection) }
    }

    // Both functions return whether they changed anything.
    function patchChildren(parent, source){
      const wanted = [...source.childNodes]
      const keys = new Map() // old node -> its key, null if another has it
      const keyed = new Map()
      const surplus = new Map() // unkeyed elements left, old minus wanted
      const count = (node, by) => surplus.set(node.nodeName, (surplus.get(node.nodeName) || 0) + by)
      for(const node of parent.childNodes){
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
        return {node, unkeyed, old: old?.nodeName === node.nodeName ? old : null}
      })
      let changed = false
      // Everything before `cursor` is finished; the rest is not matched yet.
      let cursor = parent.firstChild
      const drop = node => {
        if(node === cursor){ cursor = node.nextSibling }
        if(isElement(node) && keys.get(node) === null){ count(node, -1) }
        node.remove()
        changed = true
      }
      const gone = old => keys.get(old) && !seen.has(keys.get(old))
      for(const {node, unkeyed, old} of plans){
        while(cursor && gone(cursor)){ drop(cursor) }
        const match = unkeyed ? unkeyedMatch(node) : old
        if(match){
          if(match === cursor){
            cursor = cursor.nextSibling
          } else {
            move(parent, match, cursor)
            changed = true
          }
          if(patchNode(match, node)){ changed = true }
        } else {
          parent.insertBefore(node, cursor)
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
        let next = cursor
        while(next){
          const after = next.nextSibling
          if(gone(next)){
            drop(next)
          } else if(!keys.get(next)){
            if(next.nodeName === node.nodeName){ return next }
            if(!isElement(node)){ return null }
            if(isElement(next) && surplus.get(next.nodeName) <= 0 && !worthReaching(node, next)){ return null }
            drop(next)
          }
          next = after
        }
        return null
      }
    }

    function worthReaching(node, over){
      let found = over
      while(found && (keyOf(found) !== null || found.nodeName !== node.nodeName)){ found = found.nextSibling }
      return found && hasControls(found) && !hasControls(over)
    }

    function patchNode(element, wanted){
      if(!isElement(element)){
        if(element.data === wanted.data){ return false }
        element.data = wanted.data
        return true
      }
      if(element.hasAttribute("data-live-ignore") && wanted.hasAttribute("data-live-ignore")){ return false }
      const control = element.matches(CONTROLS) ? controlBefore(element) : null
      let changed = patchAttributes(element, wanted)
      if(element.localName === "textarea"){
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
      for(const {name, namespaceURI, localName} of [...element.attributes]){
        if(!wanted.hasAttributeNS(namespaceURI, localName) && !(own && name === "open")){
          element.removeAttributeNS(namespaceURI, localName)
          changed = true
        }
      }
      for(const attribute of wanted.attributes){
        const {name, namespaceURI, localName, value} = attribute
        if(element.getAttributeNS(namespaceURI, localName) !== value && !(own && name === "open")){
          element.setAttributeNodeNS(attribute.cloneNode())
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
      return {rendered: renderedValue(element), chosen: element.localName === "select" && selected(element)}
    }

    function patchControl(element, wanted, before){
      const late = stale.delete(element)
      let assign = late || renderedValue(element) !== before.rendered
      if(assign){
        const hold = held(element)
        if(hold){ assign = false }
        if(hold === "later"){ stale.add(element) }
      }
      if(before.chosen){
        const chosen = assign ? selected(wanted) : before.chosen
        for(const option of element.options){
          if(option.selected !== chosen.includes(option.value)){ option.selected = !option.selected }
        }
      } else if(assign && checks(element)){
        element.checked = wanted.checked
      } else if(assign && element.type !== "file" && element.value !== wanted.value){
        element.value = wanted.value
      }
    }
  }

  const selected = select => [...select.options].filter(o => o.selected).map(o => o.value)

  // What the server's markup says about a control, whatever the user did.
  function renderedValue(control){
    if(control.localName === "select"){
      return JSON.stringify([...control.options].filter(o => o.defaultSelected).map(o => o.value))
    }
    return checks(control) ? control.defaultChecked : control.defaultValue
  }

  function edited(control){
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
      if(status !== "connected"){ this.pending.clear() }
      const classes = this.root.classList
      classes.toggle("live-connected", status === "connected")
      classes.toggle("live-loading", status === "loading" || this.pending.size > 0)
      classes.toggle("live-error", status === "error" || this.stopped)
    }

    // Every join starts a new page on the server. What the user has typed
    // since the last one is kept and sent again.
    joined(reply){
      const again = this.tree !== null
      this.stopped = false
      this.setStatus("connected")
      if(!this.attempt(() => {
        const tree = checkValue(reply.rendered)
        check(isNode(tree), "the page is not a node")
        return tree
      }, again)){ return }
      if(!again){ return }
      for(const target of this.root.querySelectorAll("[data-live-change]")){
        const controls = target.elements ? [...target.elements] : [target]
        if(controls.some(edited)){ this.push("change", target, changeValue(target, target)) }
      }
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
      if(keepInput || (control === document.activeElement && !checks(control))){ return "keep" }
      const sources = [...this.pending.values()]
      if(waiting){ sources.push(waiting.target) }
      return sources.some(source => source.contains(control)) ? "later" : null
    }

    // The page and the server disagree: join again for a complete page.
    fail(error){
      console.error("live page out of step; joining again", error)
      this.leave()
      this.setStatus("error")
      setTimeout(() => this.join(), Math.min(1000 * 2 ** this.failures++, MAX_RETRY_MS))
    }

    // Sends an event, or drops it if the page is not connected.
    push(type, target, value, done = () => {}){
      if(this.status !== "connected"){ return }
      const event = target.getAttribute(`data-live-${type}`)
      const push = this.channel.push("event", {type, event, value})
      this.pending.set(push, target)
      this.setStatus("connected")
      const settle = callback => reply => {
        if(!this.pending.delete(push)){ return }
        this.setStatus("connected")
        callback(reply)
      }
      push.receive("ok", settle(reply => {
        if(isObject(reply) && has(reply, "diff")){ this.change(reply) }
        if(this.status === "connected"){ done() }
      }))
      push.receive("error", settle(reply => {
        console.error(`live event ${event} failed`, reply)
        const detail = {name: event, reason: isObject(reply) ? reply.reason : undefined}
        // An update may have removed the element since.
        const source = target.isConnected ? target : this.root
        source.dispatchEvent(new CustomEvent("live-refused", {bubbles: true, detail}))
      }))
      // The reply may have carried a difference that is now lost.
      push.receive("timeout", settle(() => this.fail(new Error(`no reply to ${event}`))))
    }

    callHooks(updated){
      const call = (hook, name, element) => {
        try { hook[name]?.(element) } catch(error){ console.error("live hook failed", error) }
      }
      for(const [element, hook] of this.hooked){
        if(!this.root.contains(element)){
          this.hooked.delete(element)
          call(hook, "destroyed", element)
        } else if(updated.has(element)){
          call(hook, "updated", element)
        }
      }
      for(const element of this.root.querySelectorAll("[data-live-hook]")){
        const name = element.getAttribute("data-live-hook")
        if(!this.hooked.has(element) && has(hooks, name)){
          this.hooked.set(element, hooks[name])
          call(hooks[name], "mounted", element)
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

  const views = new Map()
  let waiting = null // the change event being debounced

  // The view and element bound to this kind of event, or null.
  function binding(event, type){
    const target = event.target instanceof Element && event.target.closest(`[data-live-${type}]`)
    const view = target && views.get(target.closest("[data-live]"))
    return view ? {view, target} : null
  }

  function dataValues(element){
    const value = Object.create(null)
    for(const {name, value: text} of element.attributes){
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
    return {[control.name || "value"]: checks(control) && !control.checked ? "" : control.value ?? ""}
  }

  // Sends the waiting change now, so that events arrive in the order they
  // happened.
  function flush(){
    if(!waiting){ return }
    const {view, target, control, timer} = waiting
    clearTimeout(timer)
    waiting = null
    if(target.isConnected){ view.push("change", target, changeValue(target, control)) }
  }

  function onClick(event){
    const bound = !event.defaultPrevented && binding(event, "click")
    if(!bound){ return }
    const {view, target} = bound
    if(target.localName === "a" && (event.ctrlKey || event.metaKey || event.shiftKey)){ return }
    if(target.matches("a, button")){ event.preventDefault() }
    flush()
    view.push("click", target, dataValues(target))
  }

  function onInput(event){
    const bound = binding(event, "change")
    if(!bound){ return }
    if(!waiting || waiting.target !== bound.target){ flush() } else { clearTimeout(waiting.timer) }
    const control = event.target
    waiting = {...bound, control, timer: null}
    if(checks(control) || control.localName === "select"){ return flush() }
    const asked = control.closest("[data-live-debounce]")?.getAttribute("data-live-debounce")
    waiting.timer = setTimeout(flush, /^\d{1,5}$/.test(asked) ? Number(asked) : DEBOUNCE_MS)
  }

  function onSubmit(event){
    const bound = !event.defaultPrevented && binding(event, "submit")
    if(!bound){ return }
    event.preventDefault()
    flush()
    const {view, target} = bound
    const sent = JSON.stringify(formValue(target, null))
    view.push("submit", target, formValue(target, event.submitter), () => {
      // Read after the patch, so the server decides; keep anything newer.
      if((target.getAttribute("data-live-reset") ?? "false") !== "false" && JSON.stringify(formValue(target, null)) === sent){
        target.reset()
      }
    })
  }

  function onKey(event){
    const bound = !event.isComposing && binding(event, "key")
    if(!bound){ return }
    const {view, target} = bound
    const wanted = target.getAttribute("data-live-keys")
    if(wanted && !wanted.split(/\s+/).includes(event.key === " " ? "Space" : event.key)){ return }
    flush()
    view.push("key", target, Object.assign(dataValues(target), {key: event.key}))
  }

  const endpoint = globalThis.document?.currentScript?.dataset.socket || "/live"

  function start(){
    const roots = [...document.querySelectorAll("[data-live]")].filter(root =>
      !views.has(root) && !root.parentElement?.closest("[data-live]"))
    if(views.size || !roots.length){ return }
    takeReloaded()
    document.addEventListener("click", onClick)
    document.addEventListener("input", onInput)
    document.addEventListener("submit", onSubmit)
    document.addEventListener("keydown", onKey)
    const socket = new globalThis.Phoenix.Socket(endpoint)
    for(const root of roots){ views.set(root, new View(socket, root)) }
    socket.connect()
  }

  // `hooks` maps the names in `data-live-hook` to objects with any of
  // `mounted(element)`, `updated(element)` and `destroyed(element)`. Add them
  // in a deferred script or before.
  globalThis.PlentyLive = {hooks, tree: {check: checkValue, apply, render}}

  if(globalThis.document){
    if(document.readyState === "complete"){
      start()
    } else {
      document.addEventListener("DOMContentLoaded", start)
      globalThis.addEventListener("load", start)
    }
  }
})()

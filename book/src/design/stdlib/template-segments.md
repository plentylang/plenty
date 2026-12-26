# Compiled and segmented HTML templates

`Engine.compile_html(name)` turns a registered template into a `Compiled`
value. It renders without its engine, either as text or as a tree that keeps
static text apart from dynamic values. After a first render, it can produce
only what a new context changes, so a server can update an open page with small
messages. [`std.actor.webapp.live`](actor-webapp-live.md) uses it for live
pages; nothing here depends on actors or HTTP.

```plenty
import std.json
import std.template
from std.bytes import BytesError
from std.json import Json, Member
from std.template import TemplateError

def count(value: i64) -> Result[Json, AllocError]:
    Ok(Json.Object([Member("count", Json.Int(value))]?))

def main() -> Result[(), AllocError | IoError | BytesError | TemplateError]:
    mut pages = std.template.engine(&std.template.limits())?
    pages.add("counter", "<p>Count: {{ count }}</p>")?
    page = pages.compile_html("counter")?
    (tree, before) = page.render_tree(&count(1)?)?
    print(tree.to_text()?)?
    (change, after) = page.render_change(&count(2)?, &before)?
    print(change.unwrap().to_text()?)?
    (nothing, _) = page.render_change(&count(2)?, &after)?
    print(nothing.is_none())?
    Ok(())
```

```output
{"s":["<p>Count: ","</p>"],"d":["1"]}
{"p":{"0":"2"}}
True
```

## Operations

| Operation | Result |
|---|---|
| `engine.compile_html(name)` | `Result[Compiled, TemplateError]`, after the checks of [`validate_html`](template-html.md) |
| `compiled.render_html(&context)` | `Result[str, TemplateError]`, the text `engine.render_html` gives |
| `compiled.render_tree(&context)` | `Result[(Bytes, Snapshot), TemplateError]`, the whole tree |
| `compiled.render_change(&context, &previous)` | `Result[(Option[Bytes], Snapshot), TemplateError]`, or `Nothing` when no value differs |
| `compiled.copy()`, `compiled.len()` | An independent copy; its size in bytes |
| `std.template.snapshot()`, `snapshot.len()` | A snapshot of no render; the size in bytes |

The change from `snapshot()`, or from a snapshot of another template, is the
whole tree. A failed render returns no output and leaves the previous snapshot
usable, so a caller that could not send a change keeps the old snapshot and
renders again later: the next change covers both.

## Trees and changes

Output is JSON in UTF-8. A `value` is escaped text, a node or a list:

| Form | Meaning |
|---|---|
| `{"s": [text...], "d": [value...]}` | Node: static text around dynamic values |
| `{"s": [text...], "e": [[value...]...]}` | List: one row of values per item |
| `{"p": {"<index>": change}}` | Change some values of a node |
| `{"n": length, "r": {"<row>": {"<index>": change}}, "a": [[value...]...]}` | Change a list: its new length, changed rows, appended rows |

`s` has one more entry than the values it surrounds. A `change` is a value that
replaces the old one, or a `p` or `n` form; `r` and `a` are absent when empty.
Interleaving the texts and values of a tree gives exactly the bytes of
`render_html`, and applying a change to the previous tree gives the new tree.

| Construct | Value |
|---|---|
| `{{ expression }}` | Text, escaped for its position |
| `if` | The chosen branch as a node; `""` when no branch is chosen |
| `for` | A list; with no rows and an `else`, the `else` body as a node |
| `include` | A node |
| `extends`, `block` | None: they are resolved when compiling |

A conditional that switches branch, and a loop that switches to or from its
`else`, replace the whole value. Rows are compared by position, so inserting a
row at the front changes every row after it.

## Storage and cost

`Compiled` and `Snapshot` hold `Bytes`, so an actor's state can contain them.
A snapshot does not keep the context. Per dynamic value it keeps the escaped
text when that is at most 16 bytes, and otherwise the first 16 bytes of its
SHA-256 digest. It also keeps chosen branches and row counts.

A digest collision would hide a change. Two given values collide with
probability 2<sup>-128</sup>. An attacker who chooses both values, one after
the other in the same place, needs about 2<sup>64</sup> digest computations to
find a pair, and gains only a stale value on the page that displays them.
Static text and page structure never depend on a digest.

`render_change` evaluates and escapes the whole template, compares values as it
goes, and encodes only the differences. Compilation is worth doing once, at
startup; `copy` costs one allocation and a byte copy.

## Limits

A compiled template keeps its engine's [limits](template.md). `max_output`
bounds the compiled size, the escaped text and, separately, the encoded JSON.
For `render_change` it bounds the whole tree as well as the change.
`max_steps`, `max_context_nodes`, `max_context_bytes` and `max_depth` apply to
each render. `limit(max_output, max_context_nodes)` lowers these two for one
`Compiled`, to bound the memory of its renders.

## Acknowledgements

- [Phoenix LiveView](https://hexdocs.pm/phoenix_live_view/) (MIT) is the model
  for separating static text from dynamic values. The encoding is this
  library's own.

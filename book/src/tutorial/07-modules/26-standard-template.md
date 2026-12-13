# Rendering text templates

Use `std.template` when a page or message layout is clearer as a template than
as string concatenation. Register templates once in an engine and render them
repeatedly with [JSON values](10-standard-json.md). Templates cannot call your
functions or read files.

For HTML layouts, prefer `render_html`:

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("layout", "<h1>{% block title %}Report{% endblock %}</h1>{% block body %}{% endblock %}")?
    pages.add("report", "{% extends 'layout' %}{% block title %}{{ title }}{% endblock %}{% block body %}<ul>{% for name in names %}<li>{{ name }}</li>{% else %}<li>No entries</li>{% endfor %}</ul>{% endblock %}")?
    values = Json.Object([
        Member("title", Json.Text("Team & friends")),
        Member("names", Json.Array([Json.Text("Ada"), Json.Text("Grace")]?)),
    ]?)
    print(pages.render_html("report", &values)?)?
    Ok(())
```
```output
<h1>Team &amp; friends</h1><ul><li>Ada</li><li>Grace</li></ul>
```

`{{ person.name }}` looks up an object member and fails on a missing field
rather than producing an empty string. An empty array runs the loop's `else`
branch. Adjust `bounds` (such as `max_output`) before creating the engine.

## Checked HTML versus `render`

`render_html` validates HTML structure before looking up values: it infers text
versus quoted-attribute escaping from the surrounding markup, checks both
branches of `if`, and requires includes, blocks, and loops to keep elements
balanced. Call `validate_html` at startup to check templates without sample
values (`render_html` repeats this preflight within the render budget):

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("button", "<button title=\"{{ label }}\">{{ label }}</button>")?
    values = Json.Object([Member("label", Json.Text("Say \"hello\" & smile"))]?)
    pages.validate_html("button")?
    print(pages.render_html("button", &values)?)?
    Ok(())
```
```output
<button title="Say &quot;hello&quot; &amp; smile">Say "hello" &amp; smile</button>
```

Keep URLs literal in templates: `render_html` rejects dynamic URLs, scripts,
styles, HTML comments, and `safe` (see
[checked HTML templates](../../design/stdlib/template-html.md)).

Use `render` instead for plain text (`html=False`) or trusted HTML outside the
checked subset (such as branching inside a tag or using `safe` for trusted
markup). With `render`, select exact escaping per placeholder using
`escape_text`, `escape_double_quoted`, or `escape_single_quoted`:

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("button", "<button title=\"{{ label | escape_double_quoted }}\">{{ label | escape_text }}</button>")?
    values = Json.Object([Member("label", Json.Text("Say \"hello\" & smile"))]?)
    print(pages.render("button", &values)?)?
    Ok(())
```
```output
<button title="Say &quot;hello&quot; &amp; smile">Say "hello" &amp; smile</button>
```

Keep raw unescaped strings in `Json.Text` so values are escaped once on output.
Put context filters after `upper`/`lower` (which reset escaping to the render
default; `trim` preserves it). Escaping never validates URLs or protects
scripts, styles, or tag names — do not interpolate untrusted values there.

## Checking a declared context

For reusable layouts, declare a `Shape` and call `validate` after registration
to catch misspelled fields across every branch and loop without sample data, or
`render_checked` to verify dynamic JSON as well. Required nullable fields
render `null` as empty text; optional absent fields cannot be read safely. See
[declared context shapes](../../design/stdlib/template-schema.md).

## Comparing raw values

Keep raw IDs and labels in the context and compare them in the template instead
of precomputing active flags. Because these templates branch inside opening
tags, they use `render`:

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("nav", "{% for item in items %}<a class=\"{% if current == item.id %}active{% elif signed_in and item.id == 'profile' %}member{% else %}other{% endif %}\">{{ item.label | escape_text }}</a>{% endfor %}")?
    pages.add("options", "{% for item in items %}<option{% if selected == item.id %} selected{% endif %}>{{ item.label | escape_text }}</option>{% endfor %}")?
    values = Json.Object([
        Member("current", Json.Text("home")),
        Member("selected", Json.Text("profile")),
        Member("signed_in", Json.Bool(True)),
        Member("items", Json.Array([
            Json.Object([Member("id", Json.Text("home")), Member("label", Json.Text("Home & news"))]?),
            Json.Object([Member("id", Json.Text("profile")), Member("label", Json.Text("Profile"))]?),
        ]?)),
    ]?)
    print(pages.render("nav", &values)?)?
    print(pages.render("options", &values)?)?
    Ok(())
```
```output
<a class="active">Home &amp; news</a><a class="member">Profile</a>
<option>Home &amp; news</option><option selected>Profile</option>
```

Scalar equality is strict (`1 == 1.0` is false). `and` and `or` short-circuit
(so `false and absent` skips looking up `absent`). Precedence from tightest to
loosest is filters, `==`/`!=`, `not`, `and`, `or`; see
[expressions and branches](../../design/stdlib/template.md#expressions-and-conditional-branches).

## Controlling literal spacing

Add `-` inside tag, expression, or comment delimiters (`{%-`, `-%}`, `{{-`,
`-#}`) to trim adjacent literal ASCII whitespace without disturbing Unicode
whitespace or rendered values:

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("nav", """<nav>
        {%- for name in names -%}
            <a>{{ name }}</a>
        {%- endfor -%}
    </nav>""")?
    values = Json.Object([Member("names", Json.Array([
        Json.Text("Ada"), Json.Text("Grace"),
    ]?))]?)
    print(pages.render_html("nav", &values)?)?
    Ok(())
```
```output
<nav><a>Ada</a><a>Grace</a></nav>
```

Omit `-` to preserve literal spacing (such as inside `<pre>`). A marker in an
overriding block cannot trim its base layout; see
[whitespace control](../../design/stdlib/template.md#whitespace-control).

## Escaping individual fragments

When assembling a small HTML fragment directly in Plenty, use
`std.template.escape` with an explicit `HtmlContext` and output byte cap:

```plenty
from std.template import escape, HtmlContext, TemplateError

def main() -> Result[(), TemplateError | AllocError | IoError]:
    label = "Say \"hello\" & smile"
    attribute = escape(&label, HtmlContext.DoubleQuotedAttribute, max_bytes=256)?
    child = escape(&label, HtmlContext.Text, max_bytes=256)?
    print(f"<button title=\"{attribute}\">{child}</button>"?)?
    Ok(())
```
```output
<button title="Say &quot;hello&quot; &amp; smile">Say "hello" &amp; smile</button>
```

`escape` returns ordinary `str` (escape each original value once, and do not
pass escaped text back into `render` or `render_html`).

## Reusable fragments

Register repeated markup as its own template and include it with an explicit
object context:

```plenty
import std.template
from std.template import TemplateError
from std.json import Json, Member

def main() -> Result[(), TemplateError | AllocError | IoError]:
    bounds = std.template.limits()
    mut pages = std.template.engine(&bounds)?
    pages.add("action", "<form><button>{{ label }}</button></form>")?
    pages.add("table", "<table>{% for action in actions %}<tr><td>{% include 'action' with action %}</td></tr>{% endfor %}</table>")?
    values = Json.Object([
        Member("actions", Json.Array([
            Json.Object([Member("label", Json.Text("Save & continue"))]?),
            Json.Object([Member("label", Json.Text("Cancel"))]?),
        ]?)),
    ]?)
    print(pages.render_html("table", &values)?)?
    Ok(())
```
```output
<table><tr><td><form><button>Save &amp; continue</button></form></td></tr><tr><td><form><button>Cancel</button></form></td></tr></table>
```

Each include has its own `loop` scope and shares the caller's render limits.
Omit `with action` to pass the current root object. See the
[`std.template` reference](../../design/stdlib/template.md) for all syntax,
filters, inheritance rules, and limits.

# Formatting source

Run `plenty fmt` to format the current directory in place. To preview changes
first, use `plenty fmt --diff`. No package or dependency setup is needed.
Formatting parses each UTF-8 file independently, so unresolved imports and
type errors do not prevent formatting.

| Command | Effect |
|---|---|
| `plenty fmt src tests example.p` | Format selected directories and files |
| `plenty fmt --check` | Print paths that would change |
| `plenty fmt --diff src` | Print unified diffs |
| `plenty fmt -` | Read a module from standard input and write formatted source to standard output |
| `plenty fmt --stdin-filename api.pi -` | Parse standard input as an interface and use the name in diagnostics |

Directory searches visit `.plenty`, `.p`, `.plentyi` and `.pi` files in
sorted order, once per path. They skip hidden directories, `target` and
symlinks. You can name an excluded regular file directly. Explicit symlinks
are errors. Git ignore rules do not apply.

Choose either `--check` or `--diff` for read-only operation. Both exit with
1 if any file would change. Standard input accepts neither flag nor other
paths. Success exits with 0. Errors go to standard error and take precedence
with exit status 2.

A syntax or preservation error leaves the file alone. Other files are
processed independently. The formatter stages each change beside the file,
preserves permissions and checks the original bytes again before replacement.
Avoid simultaneous writes because another edit could land after that check.
Unchanged files keep their timestamps.

## Style

- Suites and continuations use four spaces. Top-level declarations have one
  blank line between them. Consecutive imports stay together.
- The target is 88 Unicode scalar values per line. Comma-separated groups
  can break inside existing delimiters, with the closer at the base indent.
  Long expressions without suitable breaks can exceed the target.
- Names, punctuation, quotes, literal contents (including f-string fields),
  comment order and script headers are preserved. A trailing comma stays in
  place and does not force a break. Ordinary lines use LF and lose trailing
  whitespace. Nonempty ordinary files end in one newline.
- There are no configuration files, style flags or suppression directives.
  A comment such as `# fmt: off` has no special effect. Pin the toolchain
  version in CI for consistent results.

The [language server](language-server.md) applies the same style to the
entire unsaved document. See [formatting in Neovim](neovim.md#formatting).

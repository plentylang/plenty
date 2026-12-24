# Neovim support

The repository includes a runtime plugin in `editors/nvim`. It detects
`*.plenty`, `*.p`, `*.plentyi`, and `*.pi` files, highlights source syntax using the active colorscheme, sets
four-space soft tabs, indents suites and multiline expressions, supplies `#`
comment formatting, and configures the
[language server](language-server.md) for Neovim's built-in LSP client.

Add this to `init.lua`, replacing the path with your Plenty checkout:

```lua
vim.opt.runtimepath:prepend('/absolute/path/to/plenty/editors/nvim')
vim.cmd('filetype plugin indent on')
vim.cmd('syntax enable')
```

Restart Neovim and open `examples/classes.plenty`. Check `:set filetype?` if
highlighting is missing; it should report `plenty`. The plugin directory's
README also describes native package installation and the headless test commands.
Extension detection takes precedence over generic content detection, including
for source beginning with comments. An already-open buffer can be corrected with
`:setlocal filetype=plenty` after the runtime path is available.

Highlighting includes keywords, primitive and collection types, function
declarations, annotations such as `@copy`, numbers and suffixes, strings, byte
literals and escapes, operators, and comments.
Single- and double-quoted strings stay on one line; triple-quoted strings span
lines. See [source syntax](../../language/02-source/index.md). Highlighting
uses regular expressions and does not perform semantic checks. Reserved words
can be colored even when their construct is not implemented.

## Indentation

Neovim indents a new suite body or bracket continuation by one `shiftwidth`.
A closing bracket at the start of a line aligns with the opening bracket's
line. The indent script also aligns `elif`, `else`, and `case`, and ignores
delimiters inside comments and strings. Outside a pending suite or bracket
continuation, a new line after a standalone comment follows the comment's
indentation. A new line after a complete `return`,
`break`, or `continue` starts one level out. Use `Ctrl-T` or `Ctrl-D` in Insert
mode when nested suites make the intended level ambiguous. Reindenting with
`=` preserves the indentation of ordinary statements and the contents of
multiline strings.

## Language server

With Neovim 0.11 or later, `editors/nvim/lsp/plenty.lua` configures the
server. Enable it after the runtime path above:

```lua
vim.lsp.enable('plenty')
-- If `plenty` is not on PATH:
-- vim.lsp.config('plenty', { cmd = { '/path/to/plenty', 'lsp' } })

vim.api.nvim_create_autocmd('LspAttach', {
  callback = function(event)
    local client = vim.lsp.get_client_by_id(event.data.client_id)
    if not client or client.name ~= 'plenty' then
      return
    end
    vim.lsp.inlay_hint.enable(true, { bufnr = event.buf })
    vim.keymap.set('n', 'gd', vim.lsp.buf.definition, { buffer = event.buf })
    vim.lsp.completion.enable(true, client.id, event.buf, { autotrigger = true })
  end,
})
```

`K` shows the hover. `gd` goes to the definition, into a read-only copy of a
`std` module when the definition is there; `CTRL-]` does the same through
Neovim's default LSP tag function. `grr` lists the
[references](language-server.md#finding-references) to the name under the
cursor, and `grn` [renames](language-server.md#renaming) it. Errors appear as diagnostics; `]d` and `[d`
move between them. `gra` lists code actions, including
[moving a declaration to another module](language-server.md#moving-a-declaration-to-another-module). Completion triggers after `.` and with `CTRL-X CTRL-O`.
With nvim-cmp instead of the built-in completion, leave out the
`vim.lsp.completion.enable` line and add the `nvim_lsp` source.

Neovim 0.10 has no `vim.lsp.config`; start the server from a `FileType`
autocommand instead:

```lua
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'plenty',
  callback = function()
    vim.lsp.start({
      name = 'plenty',
      cmd = { 'plenty', 'lsp' },
      root_dir = vim.fs.root(0, { 'plenty.toml', '.git' }),
    })
  end,
})
```

## Formatting

Use `:lua vim.lsp.buf.format({ name = 'plenty' })` for the whole buffer.
[Plenty style](formatting.md) uses four spaces regardless of editor indentation
settings. To format on save, register a synchronous request in `init.lua`.

```lua
vim.api.nvim_create_autocmd('BufWritePre', {
  pattern = { '*.plenty', '*.p', '*.plentyi', '*.pi' },
  callback = function() vim.lsp.buf.format({ name = 'plenty', async = false }) end,
})
```

## Inferred type hints

The `LspAttach` example enables inferred types inline for Plenty buffers.
Neovim **0.10 or later** provides
[`vim.lsp.inlay_hint.enable`](https://neovim.io/doc/user/lsp.html#vim.lsp.inlay_hint.enable()).
With the 0.10 startup example, add the same `LspAttach` callback but omit the
`vim.lsp.completion.enable` line (that completion API requires 0.11).
To enable or disable hints in an already-attached buffer, run:

```vim
:lua vim.lsp.inlay_hint.enable(true, { bufnr = 0 })
:lua vim.lsp.inlay_hint.enable(false, { bufnr = 0 })
```

A binding such as `count = 42` displays an inferred `: i64` after `count`.
These labels do not change the file. An explicit `count: i64 = 42` has no
redundant hint. If hints are missing, check `:checkhealth vim.lsp` for an attached
Plenty server, ensure the server binary includes inlay-hint support, and resolve
check errors. See the [hint coverage and limits](language-server.md#inferred-types-on-code-lines).
No editor-wide setting is changed by the server.

Formatting, automatic block indentation, and Tree-sitter are not provided.

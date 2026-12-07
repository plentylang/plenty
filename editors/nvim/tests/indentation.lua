-- Run from the repository root without user configuration or highlighting.
vim.opt.runtimepath:prepend(vim.fn.getcwd() .. '/editors/nvim')
vim.cmd('filetype plugin indent on')

local function open(lines, extension)
  vim.cmd('bwipeout!')
  vim.cmd('file indentation-test.' .. (extension or 'plenty'))
  vim.cmd('doautocmd BufNewFile')
  assert(vim.bo.filetype == 'plenty' and vim.bo.indentexpr ~= '', 'indent runtime loaded')
  vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
end

local function edit(keys)
  local input = vim.api.nvim_replace_termcodes(keys, true, false, true)
  vim.api.nvim_feedkeys(input, 'nx', false)
end

local function expect(expected, label)
  local actual = vim.api.nvim_buf_get_lines(0, 0, -1, false)
  assert(vim.deep_equal(actual, expected),
    label .. '\nExpected: ' .. vim.inspect(expected) .. '\nActual: ' .. vim.inspect(actual))
end

open({'pub def f() -> ():'}, 'pi')
edit('A<CR>if True: # comment<CR>return ()<CR>else:<CR>pass<Esc>')
expect({
  'pub def f() -> ():',
  '    if True: # comment',
  '        return ()',
  '    else:',
  '        pass',
}, 'suite indent, terminal dedent, and else while typing')

open({'def f() -> ():', '    if True:', '        print("] # (")?'})
edit('Goelif False:<CR>pass<Esc>')
expect({
  'def f() -> ():',
  '    if True:',
  '        print("] # (")?',
  '    elif False:',
  '        pass',
}, 'elif aligns even when the previous line did not terminate the suite')

open({'def f() -> ():', '    result = match value:', '        case 0:', '            use(0)'})
edit('Gocase _:<CR>use(1)<Esc>')
expect({
  'def f() -> ():',
  '    result = match value:',
  '        case 0:',
  '            use(0)',
  '        case _:',
  '            use(1)',
}, 'case aligns under a match expression')

open({'def f() -> ():', '    if outer:', '        if inner:', '            pass', '    else:', '        pass'})
edit('gg=G')
expect({
  'def f() -> ():', '    if outer:', '        if inner:', '            pass', '    else:', '        pass',
}, 'existing outer else stays at its intended level')

open({'def f() -> ():', '    if ready(', 'items, # fake })]', '):', 'work()', '    done()'})
edit('gg=G')
expect({
  'def f() -> ():', '    if ready(', '        items, # fake })]', '    ):', '        work()', '    done()',
}, 'multiline header indents its body and preserves a manual dedent')

open({'def f() -> ():', '    return make('})
edit('Go[<CR>1,<CR>2,<CR>],<CR>)?<CR>outside<Esc>')
expect({
  'def f() -> ():', '    return make(', '        [', '            1,', '            2,', '        ],',
  '    )?', 'outside',
}, 'nested delimiters, trailing punctuation, and multiline return')

open({'def f() -> ():', '    value = f"{{ [ # : }}"', '    # comment ending in (', '    done()'})
edit('Goagain()<Esc>')
expect({
  'def f() -> ():', '    value = f"{{ [ # : }}"', '    # comment ending in (', '    done()', '    again()',
}, 'formatted string and comment delimiters are ignored')
edit('3Goagain()<Esc>')
expect({
  'def f() -> ():', '    value = f"{{ [ # : }}"', '    # comment ending in (',
  '    again()', '    done()', '    again()',
}, 'opening a line after a comment keeps its indent')

open({
  'def f() -> ():', '    for rule in rules:', '        equations.append(rule)?',
  '', '    ############################################################', '    # Solve the equations',
})
edit('GA<CR><Cmd>let g:first_column = col(".")<CR><CR>solve()<Esc>')
assert(vim.g.first_column == 5, 'Enter after an outdented comment should place the cursor at column 5')
expect({
  'def f() -> ():', '    for rule in rules:', '        equations.append(rule)?',
  '', '    ############################################################', '    # Solve the equations',
  '', '    solve()',
}, 'another Enter after a blank line keeps the comment indentation')

open({'def f() -> ():', '    if ready:', '    # comment before the suite body'})
edit('GA<CR>work()<Esc>')
expect({
  'def f() -> ():', '    if ready:', '    # comment before the suite body', '        work()',
}, 'a pending suite body takes precedence over comment indentation')

open({'def f() -> ():', '    text = """[', '  preserve this:', '        )', '  """', '    done()'})
edit('gg=G')
expect({
  'def f() -> ():', '    text = """[', '  preserve this:', '        )', '  """', '    done()',
}, 'reindent preserves multiline literal whitespace')
edit('5Goagain()<Esc>')
expect({
  'def f() -> ():', '    text = """[', '  preserve this:', '        )', '  """', '    again()', '    done()',
}, 'new line after multiline string returns to statement indent')

open({'def f() -> ():', '    saved = [', '        1,', '    ]?', '    done()'})
edit('gg=G')
vim.api.nvim_buf_set_lines(0, 1, 4, false, {'    if True:', '    pass'})
edit('3G==')
expect({'def f() -> ():', '    if True:', '        pass', '    done()'}, 'editing invalidates cached context')
vim.bo.shiftwidth = 2
edit('2Goother()<Esc>')
expect({'def f() -> ():', '    if True:', '      other()', '        pass', '    done()'}, 'local shiftwidth')
vim.cmd('setlocal filetype=text')
assert(vim.bo.indentexpr == vim.go.indentexpr and vim.bo.indentkeys == vim.go.indentkeys,
  'indent settings are restored on filetype change')

print('Plenty Neovim indentation tests passed')

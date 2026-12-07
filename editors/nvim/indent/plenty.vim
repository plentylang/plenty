if exists('b:did_indent')
  finish
endif
let b:did_indent = 1

setlocal autoindent
setlocal indentexpr=v:lua.require'plenty.indent'.get()
setlocal indentkeys=o,O,0),0],0},0=elif,0=else,0=case
let b:undo_indent = 'setlocal autoindent< indentexpr< indentkeys<'

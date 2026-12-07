-- Editing behavior inspired by Caleb Hattingh's yet-another-python-indent.
local M = {}
local buffers = {}
local closing = { ['('] = ')', ['['] = ']', ['{'] = '}' }

-- Keep the delimiters in code and replace each literal with a placeholder.
-- A physical newline ends an unfinished single-quoted or double-quoted string.
local function code_on_line(line, quote)
  local code = {}
  local pos = 1
  while pos <= #line do
    if quote then
      local special = line:find('[\\' .. quote:sub(1, 1) .. ']', pos)
      if not special then
        break
      elseif line:sub(special, special) == '\\' then
        pos = special + 2
      elseif line:sub(special, special + #quote - 1) == quote then
        pos = special + #quote
        quote = nil
        code[#code + 1] = 'x'
      else
        pos = special + 1
      end
    else
      local special = line:find([=[['"#]]=], pos)
      if not special then
        code[#code + 1] = line:sub(pos)
        break
      end
      code[#code + 1] = line:sub(pos, special - 1)
      local char = line:sub(special, special)
      if char == '#' then
        break
      end
      quote = line:sub(special, special + 2) == char:rep(3) and char:rep(3) or char
      pos = special + #quote
      code[#code + 1] = 'x'
    end
  end
  return vim.trim(table.concat(code)), quote and #quote == 3 and quote or nil
end

local function statement_kind(code)
  local first = code:match('^[%a_][%w_]*')
  local value = code:match('^return%s+(.+)') or code:match('^[^=]+=%s*([^=].*)')
  local expression = value and value:match('^[%a_][%w_]*')
  if expression == 'if' or expression == 'match' then
    return expression
  end
  return first
end

-- Keep the context after each line. Bracket and suite stacks share their
-- unchanged tails, so editing near the cursor only invalidates the suffix.
local function advance(previous, line, indent)
  if not previous.quote and not previous.bracket and line:match('^%s*#') then
    -- A comment can mark where the author wants to resume typing.
    return vim.tbl_extend('force', previous, { comment_indent = indent })
  end
  local code, quote = code_on_line(line, previous.quote)
  if code == '' and quote == previous.quote then
    return previous
  end

  local bracket = previous.bracket
  for char in code:gmatch('[%[%]{}()]') do
    if closing[char] then
      bracket = { close = closing[char], indent = indent, parent = bracket }
    elseif bracket and char == bracket.close then
      bracket = bracket.parent
    end
  end

  local statement = previous.statement or { indent = indent, kind = statement_kind(code) }
  local next_context = {
    bracket = bracket,
    quote = quote,
    suite = previous.suite,
    indent = statement.indent,
  }
  if bracket or quote then
    next_context.statement = statement
    return next_context
  end

  while next_context.suite and next_context.suite.indent >= statement.indent do
    next_context.suite = next_context.suite.parent
  end
  if code:sub(-1) == ':' then
    next_context.opens_suite = true
    next_context.suite = { indent = statement.indent, kind = statement.kind, parent = next_context.suite }
  else
    local kind = statement.kind
    next_context.terminal = kind == 'return' or kind == 'break' or kind == 'continue'
  end
  return next_context
end

local function context_before(buf, lnum)
  local cache = buffers[buf]
  if not cache then
    cache = { last = 0, [0] = { indent = 0 } }
    buffers[buf] = cache
    vim.api.nvim_buf_attach(buf, false, {
      on_lines = function(_, _, _, first)
        for index = first + 1, cache.last do
          cache[index] = nil
        end
        cache.last = math.min(cache.last, first)
      end,
      on_detach = function()
        buffers[buf] = nil
      end,
    })
  end
  if cache.last < lnum - 1 then
    local lines = vim.api.nvim_buf_get_lines(buf, cache.last, lnum - 1, true)
    for _, line in ipairs(lines) do
      local index = cache.last + 1
      cache[index] = advance(cache[cache.last], line, vim.fn.indent(index))
      cache.last = index
    end
  end
  return cache[lnum - 1]
end

local function clause_indent(suite, kind, current_indent, width)
  local nearest
  while suite do
    local candidate
    if kind == 'case' and suite.kind == 'match' then
      candidate = suite.indent + width
    elseif kind ~= 'case' and (suite.kind == 'if' or suite.kind == 'elif') then
      candidate = suite.indent
    end
    if candidate then
      nearest = nearest or candidate
      if candidate <= current_indent then
        return candidate
      end
    end
    suite = suite.parent
  end
  return nearest
end

function M.get()
  local lnum = vim.v.lnum
  local context = context_before(vim.api.nvim_get_current_buf(), lnum)
  local line = vim.trim(vim.fn.getline(lnum))
  local width = vim.fn.shiftwidth()

  if context.quote then
    return -1
  end
  if context.bracket then
    local bracket = context.bracket
    if line:sub(1, 1) == bracket.close then
      return bracket.indent
    end
    return bracket.indent + width
  end
  local kind = line:match('^[%a_][%w_]*')
  if kind == 'case' or kind == 'elif' or kind == 'else' then
    return clause_indent(context.suite, kind, vim.fn.indent(lnum), width) or -1
  end
  if line:sub(1, 1) == '#' then
    return -1
  end
  if context.opens_suite then
    return context.indent + width
  end
  if line == '' then
    if context.comment_indent then
      return context.comment_indent
    end
    if context.terminal then
      return math.max(0, context.indent - width)
    end
    return context.indent
  end
  -- In an indentation-sensitive language, an ordinary line can begin at any
  -- enclosing suite level. Keep the author's choice when reindenting code.
  return -1
end

return M

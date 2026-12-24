//! Preserve source slices, using the parser only for syntax and layout roles.
use super::*;
use std::path::Path;

pub(super) struct Span {
    pub range: std::ops::Range<usize>,
    pub line: u32,
    pub column: u32,
    pub depth: usize,
    pub operand: bool,
}

#[derive(Default)]
pub(super) struct Roles {
    tight: HashSet<(u32, u32)>,
    pub assertions: HashSet<(u32, u32)>,
    pub items: HashSet<(u32, u32)>,
}

impl Parser {
    pub(super) fn tight(&mut self, at: &Token) {
        if let Some(layout) = &mut self.layout {
            layout.tight.insert((at.line, at.column));
        }
    }

    pub(super) fn tight_previous(&mut self) {
        if let Some(layout) = &mut self.layout {
            let at = &self.tokens[self.pos - 1];
            layout.tight.insert((at.line, at.column));
        }
    }
}

#[derive(Default)]
struct Piece<'a> {
    raw: &'a str,
    depth: usize,
    operand: bool,
    logical_start: bool,
    trailing: bool,
    blank: bool,
    tight: bool,
    item: bool,
    space: bool,
    // Flat width to the closer or logical line end. Zero without commas.
    width: usize,
    forced: bool,
}

impl Piece<'_> {
    fn comment(&self) -> bool {
        self.raw.starts_with('#')
    }
    fn opens(&self) -> bool {
        matches!(self.raw, "(" | "[" | "{")
    }
    fn closes(&self) -> bool {
        matches!(self.raw, ")" | "]" | "}")
    }
    fn follows(&self, prev: &Self) -> bool {
        // Joining a decimal integer and a dot would consume the dot
        // into the number before the lexer reaches the method name.
        if self.raw == "."
            && prev.raw.starts_with(|c: char| c.is_ascii_digit())
            && prev.raw.bytes().all(|b| b.is_ascii_digit() || b == b'_')
        {
            return true;
        }
        if prev.opens()
            || prev.tight
            || matches!(prev.raw, "." | "@")
            || self.closes()
            || matches!(self.raw, "," | ":" | "?" | ".")
        {
            return false;
        }
        !(prev.operand && matches!(self.raw, "(" | "["))
    }

    // Ordered equality also fixes each comment's preceding and following tokens.
    fn anchor(&self) -> (&str, usize, bool, bool, bool, bool) {
        (
            self.raw,
            self.depth,
            self.logical_start,
            self.trailing,
            self.tight,
            self.operand,
        )
    }
}

struct Parsed<'a> {
    pieces: Vec<Piece<'a>>,
    // Includes Indent, Dedent and logical Newline at their exact token offsets.
    kinds: Vec<std::mem::Discriminant<Kind>>,
}

fn parse<'a>(path: &Path, source: &'a str, first_line: u32) -> Result<Parsed<'a>> {
    let mut lexer = Lexer::new(source);
    lexer.line = first_line;
    lexer.spans = Some(Vec::new());
    let mut parser = Parser::new(None);
    parser.layout = Some(Box::default());
    // Accept toolchain declarations without loading or trusting a module.
    parser.standard =
        crate::source_path::is_interface(path) || path.components().any(|c| c.as_os_str() == "std");
    parser.blocking_interface = crate::source_path::is_interface(path);
    parser.fill(&mut lexer, usize::MAX)?;
    let kinds = parser
        .tokens
        .iter()
        .map(|t| std::mem::discriminant(&t.kind))
        .collect();
    modules::parse_for_format(&mut parser, &mut lexer, path)?;
    let roles = parser.layout.unwrap();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut end = 0;
    let mut groups = Vec::new();
    let mut total = 0;
    let mut comments = 0;
    let mut start = true;
    let mut decorator = false;
    // At outer level a group's line also includes the suffix (notably a
    // function's return type). Resolve widths once per logical line.
    let mut outer: Vec<(usize, usize)> = Vec::new();
    for span in lexer.spans.unwrap() {
        let gap = &source[end..span.range.start];
        end = span.range.end;
        let lines = gap.bytes().filter(|&b| b == b'\n').count();
        let raw = source[span.range].trim_end_matches([' ', '\t', '\r']);
        let key = (span.line, span.column);
        let mut p = Piece {
            raw,
            depth: span.depth,
            operand: span.operand && !roles.assertions.contains(&key),
            blank: lines > 1,
            item: roles.items.contains(&key),
            tight: roles.tight.contains(&key),
            ..Piece::default()
        };
        if p.comment() {
            comments += 1;
            p.trailing = !pieces.is_empty() && lines == 0;
            if p.trailing {
                p.depth = pieces.last().unwrap().depth;
            }
        } else {
            p.logical_start = groups.is_empty() && (start || lines > 0);
            start = false;
        }
        if p.logical_start || p.comment() {
            for (index, base) in outer.drain(..) {
                pieces[index].width = total - base;
            }
        }
        if decorator {
            p.blank = false;
        }
        if p.logical_start {
            decorator = raw == "@";
        }
        if let Some(prev) = pieces.last() {
            p.space = p.follows(prev);
        }
        total += usize::from(p.space);
        if p.opens() {
            groups.push((pieces.len(), total, comments, false));
        } else if raw == ","
            && let Some(group) = groups.last_mut()
        {
            group.3 = true;
        }
        total += raw.chars().count();
        if p.closes() {
            let (index, base, before, comma) =
                groups.pop().ok_or("formatter: unmatched delimiter")?;
            pieces[index].forced = comments != before;
            if comma {
                if groups.is_empty() {
                    outer.push((index, base));
                } else {
                    pieces[index].width = total - base;
                }
            }
        }
        pieces.push(p);
    }
    for (index, base) in outer {
        pieces[index].width = total - base;
    }
    Ok(Parsed { pieces, kinds })
}

fn render(pieces: &[Piece], out: &mut String) {
    let mut stack = Vec::new();
    let mut indent = 0;
    let mut column = 0;
    let mut previous_item = None;
    // Attach leading module comments to the item they precede.
    let mut blank_before = vec![false; pieces.len()];
    for (i, p) in pieces.iter().enumerate() {
        if p.item {
            let import = matches!(p.raw, "from" | "import");
            if let Some(was_import) = previous_item
                && !(was_import && import)
            {
                let mut j = i;
                while j > 0
                    && pieces[j - 1].comment()
                    && !pieces[j - 1].trailing
                    && pieces[j - 1].depth == 0
                    && !pieces[j].blank
                {
                    j -= 1;
                }
                blank_before[j] = true;
            }
            previous_item = Some(import);
        }
    }
    for (i, p) in pieces.iter().enumerate() {
        let broken = stack.last().copied().unwrap_or(false);
        if p.closes() && stack.pop() == Some(true) {
            indent -= 1;
        }
        if i > 0 {
            let prev = &pieces[i - 1];
            if p.trailing {
                out.push_str("  ");
                column += 2;
            } else if p.logical_start
                || p.comment()
                || prev.comment()
                || (broken && (prev.opens() || prev.raw == "," || p.closes()))
            {
                out.push('\n');
                if blank_before[i]
                    || (p.blank
                        && (p.depth > 0 || prev.comment() || p.comment())
                        && stack.is_empty()
                        && !p.closes())
                {
                    out.push('\n');
                }
                column = (p.depth + indent) * 4;
                out.extend(std::iter::repeat_n(' ', column));
            } else if p.space {
                out.push(' ');
                column += 1;
            }
        } else if p.depth > 0 {
            column = p.depth * 4;
            out.extend(std::iter::repeat_n(' ', column));
        }
        if p.opens() {
            let split = p.forced || (p.width > 0 && column + p.width > 88);
            stack.push(split);
            indent += usize::from(split);
        }
        out.push_str(p.raw);
        if let Some((_, last)) = p.raw.rsplit_once('\n') {
            column = last.chars().count();
        } else {
            column += p.raw.chars().count();
        }
    }
    if !pieces.is_empty() {
        out.push('\n');
    }
}

/// Format one buffer without reading its path or resolving imports.
/// The filename selects source or interface syntax.
pub fn format_source(path: &Path, source: &str) -> Result<String> {
    let header = crate::script::header(source, &path.display().to_string())?.end;
    let (prefix, body) = source.split_at(header);
    let first_line = 1 + prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let input = parse(path, body, first_line)?;
    let mut output = prefix.to_owned();
    // An ordinary comment beginning with #! must not become a shebang.
    if header == 0
        && input
            .pieces
            .first()
            .is_some_and(|p| p.depth == 0 && p.raw.starts_with("#!"))
    {
        output.push('\n');
    }
    render(&input.pieces, &mut output);
    let checked = crate::script::header(&output, &path.display().to_string())?.end;
    let candidate = parse(path, &output[header..], first_line)?;
    if checked != header
        || input.kinds != candidate.kinds
        || !input
            .pieces
            .iter()
            .map(Piece::anchor)
            .eq(candidate.pieces.iter().map(Piece::anchor))
    {
        return Err(
            "formatter safety check failed: source tokens, comments or layout changed".into(),
        );
    }
    Ok(output)
}

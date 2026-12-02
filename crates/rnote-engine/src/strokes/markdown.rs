// Imports
use super::latex::{self, MathMetrics};
use super::textstroke::{TextAlignment, TextStyle};
use kurbo::{Point, Rect, RoundedRect};
use p2d::math::Vector2;
use piet::{
    FontFamily, FontStyle, FontWeight, RenderContext, Text, TextAttribute, TextLayout,
    TextLayoutBuilder,
};
use rnote_compose::Color;

#[derive(Debug, Clone, PartialEq)]
enum Block {
    Heading {
        level: usize,
        inlines: Vec<Inline>,
    },
    Paragraph {
        lines: Vec<Vec<Inline>>,
    },
    DisplayMath {
        latex: String,
    },
    CodeBlock {
        code: String,
    },
    Blockquote {
        lines: Vec<Vec<Inline>>,
    },
    ListItem {
        indent: usize,
        marker: String,
        inlines: Vec<Inline>,
    },
    Table {
        headers: Vec<Vec<Inline>>,
        alignments: Vec<TextAlignment>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    HorizontalRule,
}

#[derive(Debug, Clone, PartialEq)]
enum Inline {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        strike: bool,
        code: bool,
        highlight: bool,
        link: bool,
    },
    Math {
        latex: String,
    },
}

// --- Inline Parser ---

#[derive(Clone, Copy, Default)]
struct InlineFmt {
    bold: bool,
    italic: bool,
    strike: bool,
    highlight: bool,
    link: bool,
}

fn push_text(out: &mut Vec<Inline>, text: String, fmt: InlineFmt, code: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text: prev,
        bold,
        italic,
        strike,
        code: prev_code,
        highlight,
        link,
    }) = out.last_mut()
        && *bold == fmt.bold
        && *italic == fmt.italic
        && *strike == fmt.strike
        && *highlight == fmt.highlight
        && *link == fmt.link
        && *prev_code == code
    {
        prev.push_str(&text);
        return;
    }
    out.push(Inline::Text {
        text,
        bold: fmt.bold,
        italic: fmt.italic,
        strike: fmt.strike,
        code,
        highlight: fmt.highlight,
        link: fmt.link,
    });
}

fn find_closing_delim(s: &str, delim: &str) -> Option<usize> {
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with('\\') {
            let mut chars = s[i..].chars();
            chars.next();
            let step = 1 + chars.next().map(|c| c.len_utf8()).unwrap_or(0);
            i += step;
            continue;
        }
        if s[i..].starts_with(delim) {
            return Some(i);
        }
        let ch = s[i..].chars().next()?;
        i += ch.len_utf8();
    }
    None
}

fn find_closing_math(s: &str) -> Option<usize> {
    let mut i = 0;
    while i < s.len() {
        let ch = s[i..].chars().next()?;
        if ch == '\\' {
            let mut chars = s[i..].chars();
            chars.next();
            let step = 1 + chars.next().map(|c| c.len_utf8()).unwrap_or(0);
            i += step;
            continue;
        }
        if ch == '$' {
            return Some(i);
        }
        i += ch.len_utf8();
    }
    None
}

const MAX_INLINE_DEPTH: usize = 16;

fn parse_inlines_with_fmt(input: &str, fmt: InlineFmt, depth: usize, out: &mut Vec<Inline>) {
    if depth >= MAX_INLINE_DEPTH {
        push_text(out, input.to_string(), fmt, false);
        return;
    }

    let mut i = 0;
    let mut buf = String::new();

    'outer: while i < input.len() {
        let rest = &input[i..];

        // Escape sequence
        if rest.starts_with('\\') && rest.len() > 1 {
            let mut chars = rest.chars();
            chars.next();
            if let Some(escaped) = chars.next() {
                if matches!(
                    escaped,
                    '\\' | '$' | '*' | '_' | '`' | '~' | '#' | '[' | ']' | '|'
                ) {
                    buf.push(escaped);
                    i += 1 + escaped.len_utf8();
                    continue;
                }
            }
        }

        // Inline math $...$
        if rest.starts_with('$') && !rest.starts_with("$$") {
            if let Some(end) = find_closing_math(&rest[1..])
                && end > 0
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                out.push(Inline::Math {
                    latex: rest[1..1 + end].to_string(),
                });
                i += 1 + end + 1;
                continue;
            }
        }

        // Inline code `...`
        if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                push_text(out, rest[1..1 + end].to_string(), fmt, true);
                i += 1 + end + 1;
                continue;
            }
        }

        // Bold + Italic ***...***
        if rest.starts_with("***") {
            if let Some(end) = find_closing_delim(&rest[3..], "***")
                && end > 0
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[3..3 + end],
                    InlineFmt {
                        bold: true,
                        italic: true,
                        ..fmt
                    },
                    depth + 1,
                    out,
                );
                i += 3 + end + 3;
                continue;
            }
        }

        // Bold **...** or __...__
        for delim in ["**", "__"] {
            if rest.starts_with(delim) {
                if let Some(end) = find_closing_delim(&rest[2..], delim)
                    && end > 0
                {
                    push_text(out, std::mem::take(&mut buf), fmt, false);
                    parse_inlines_with_fmt(
                        &rest[2..2 + end],
                        InlineFmt { bold: true, ..fmt },
                        depth + 1,
                        out,
                    );
                    i += 2 + end + 2;
                    continue 'outer;
                }
            }
        }

        // Highlight ==...==
        if rest.starts_with("==") {
            if let Some(end) = find_closing_delim(&rest[2..], "==")
                && end > 0
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[2..2 + end],
                    InlineFmt {
                        highlight: true,
                        ..fmt
                    },
                    depth + 1,
                    out,
                );
                i += 2 + end + 2;
                continue;
            }
        }

        // Markdown link [label](url)
        if rest.starts_with('[') && rest[1..].contains("](") {
            if let Some(label_end) = find_closing_delim(&rest[1..], "]")
                && rest[1 + label_end + 1..].starts_with('(')
                && let Some(url_end) = rest[1 + label_end + 2..].find(')')
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[1..1 + label_end],
                    InlineFmt { link: true, ..fmt },
                    depth + 1,
                    out,
                );
                i += 1 + label_end + 1 + 1 + url_end + 1;
                continue;
            }
        }

        // Strikethrough ~~...~~
        if rest.starts_with("~~") {
            if let Some(end) = find_closing_delim(&rest[2..], "~~")
                && end > 0
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[2..2 + end],
                    InlineFmt {
                        strike: true,
                        ..fmt
                    },
                    depth + 1,
                    out,
                );
                i += 2 + end + 2;
                continue;
            }
        }

        // Italic *...* or _..._
        if rest.starts_with('*') {
            if let Some(end) = find_closing_delim(&rest[1..], "*")
                && end > 0
                && !rest[1..1 + end].starts_with(' ')
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[1..1 + end],
                    InlineFmt {
                        italic: true,
                        ..fmt
                    },
                    depth + 1,
                    out,
                );
                i += 1 + end + 1;
                continue;
            }
        }
        if rest.starts_with('_') {
            let prev_alnum = i > 0
                && input[..i]
                    .chars()
                    .next_back()
                    .map(|c| c.is_alphanumeric())
                    .unwrap_or(false);
            if !prev_alnum
                && let Some(end) = find_closing_delim(&rest[1..], "_")
                && end > 0
                && !rest[1..1 + end].starts_with(' ')
            {
                push_text(out, std::mem::take(&mut buf), fmt, false);
                parse_inlines_with_fmt(
                    &rest[1..1 + end],
                    InlineFmt {
                        italic: true,
                        ..fmt
                    },
                    depth + 1,
                    out,
                );
                i += 1 + end + 1;
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    push_text(out, buf, fmt, false);
}

fn parse_inlines(input: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    parse_inlines_with_fmt(input, InlineFmt::default(), 0, &mut out);
    out
}

// --- Block Parser ---

fn is_horizontal_rule(line: &str) -> bool {
    let t = line.trim();
    if t.len() < 3 {
        return false;
    }
    for ch in ['-', '*', '_'] {
        if t.chars().all(|c| c == ch || c == ' ') && t.chars().filter(|&c| c == ch).count() >= 3 {
            return true;
        }
    }
    false
}

fn parse_heading(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) {
        let rest = &t[hashes..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((hashes, rest.trim()));
        }
    }
    None
}

fn parse_list_item(line: &str) -> Option<(usize, String, &str)> {
    let leading_spaces = line.chars().take_while(|&c| c == ' ').count();
    let indent = leading_spaces / 2;
    let t = &line[leading_spaces..];

    // Unordered list
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(prefix) {
            if let Some(after) = rest.strip_prefix("[ ] ") {
                return Some((indent, "☐ ".to_string(), after));
            }
            if let Some(after) = rest
                .strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))
            {
                return Some((indent, "☑ ".to_string(), after));
            }
            return Some((indent, "• ".to_string(), rest));
        }
    }

    // Ordered list: digits followed by ". "
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        let marker = format!("{}. ", &t[..digits]);
        let rest = &t[digits + 2..];
        return Some((indent, marker, rest));
    }

    None
}

fn has_table_closing_math(s: &str) -> bool {
    let Some(end) = find_closing_math(s) else {
        return false;
    };
    if end == 0 {
        return false;
    }
    let next_non_ws = s.chars().next().is_some_and(|c| !c.is_whitespace());
    let prev_non_ws = s[..end]
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace());
    let after_non_digit = s[end + 1..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_ascii_digit());
    next_non_ws && prev_non_ws && after_non_digit
}

fn parse_table_cells(line: &str) -> Vec<&str> {
    let mut trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix('|') {
        trimmed = rest;
    }
    if trimmed.ends_with('|') {
        let trailing_backslashes = trimmed[..trimmed.len() - 1]
            .chars()
            .rev()
            .take_while(|&c| c == '\\')
            .count();
        if trailing_backslashes % 2 == 0 {
            trimmed = &trimmed[..trimmed.len() - 1];
        }
    }

    let mut cells = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_math = false;
    let mut in_code = false;

    while i < trimmed.len() {
        let rest = &trimmed[i..];
        let ch = rest.chars().next().unwrap();
        if ch == '`' && !in_math {
            in_code = !in_code;
        } else if !in_code && ch == '\\' && rest.len() > 1 {
            let mut chars = rest.chars();
            chars.next();
            let next_len = chars.next().map(|c| c.len_utf8()).unwrap_or(0);
            i += 1 + next_len;
            continue;
        } else if !in_code && ch == '$' {
            if in_math {
                in_math = false;
            } else if !rest.starts_with("$$") && has_table_closing_math(&rest[1..]) {
                in_math = true;
            }
        } else if ch == '|' && !in_math && !in_code {
            cells.push(trimmed[start..i].trim());
            start = i + 1;
        }
        i += ch.len_utf8();
    }
    cells.push(trimmed[start..].trim());
    cells
}

fn parse_table_separator(line: &str) -> Option<Vec<TextAlignment>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let cells = parse_table_cells(trimmed);
    if cells.is_empty() {
        return None;
    }
    let mut alignments = Vec::with_capacity(cells.len());
    for cell in cells {
        let t = cell.trim();
        let left_colon = t.starts_with(':');
        let right_colon = t.ends_with(':');
        let inner = t.strip_prefix(':').unwrap_or(t);
        let inner = inner.strip_suffix(':').unwrap_or(inner);
        if inner.is_empty() || !inner.chars().all(|ch| ch == '-') {
            return None;
        }
        let align = match (left_colon, right_colon) {
            (true, true) => TextAlignment::Center,
            (false, true) => TextAlignment::End,
            _ => TextAlignment::Start,
        };
        alignments.push(align);
    }
    Some(alignments)
}

fn is_table_separator(line: &str) -> bool {
    parse_table_separator(line).is_some()
}

fn parse_blocks(input: &str) -> Vec<Block> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if trimmed.starts_with("```") {
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(Block::CodeBlock {
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Display math block $$...$$
        if let Some(after_open) = trimmed.strip_prefix("$$") {
            if let Some(inner) = after_open.strip_suffix("$$")
                && !after_open.is_empty()
            {
                blocks.push(Block::DisplayMath {
                    latex: inner.trim().to_string(),
                });
                i += 1;
                continue;
            }
            let mut math_lines = Vec::new();
            if !after_open.trim().is_empty() {
                math_lines.push(after_open.trim());
            }
            i += 1;
            while i < lines.len() {
                let l_trim = lines[i].trim();
                if let Some(before_close) = l_trim.strip_suffix("$$") {
                    if !before_close.trim().is_empty() {
                        math_lines.push(before_close.trim());
                    }
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(Block::DisplayMath {
                latex: math_lines.join(" "),
            });
            continue;
        }

        // Heading
        if let Some((level, content)) = parse_heading(line) {
            blocks.push(Block::Heading {
                level,
                inlines: parse_inlines(content),
            });
            i += 1;
            continue;
        }

        // Horizontal rule
        if is_horizontal_rule(line) {
            blocks.push(Block::HorizontalRule);
            i += 1;
            continue;
        }

        // Blockquote
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                let q = lines[i].trim().strip_prefix('>').unwrap_or("").trim_start();
                quote_lines.push(parse_inlines(q));
                i += 1;
            }
            blocks.push(Block::Blockquote { lines: quote_lines });
            continue;
        }

        // Markdown table (| col | col | followed by | --- | --- |)
        if trimmed.starts_with('|')
            && i + 1 < lines.len()
            && let Some(alignments) = parse_table_separator(lines[i + 1].trim())
        {
            let raw_headers = parse_table_cells(trimmed);
            if raw_headers.len() == alignments.len() {
                let headers = raw_headers
                    .into_iter()
                    .map(|cell| parse_inlines(cell))
                    .collect::<Vec<_>>();
                i += 2;
                let mut rows = Vec::new();
                while i < lines.len() {
                    let row_trimmed = lines[i].trim();
                    if !row_trimmed.starts_with('|') || is_table_separator(row_trimmed) {
                        break;
                    }
                    let cells = parse_table_cells(row_trimmed)
                        .into_iter()
                        .map(|cell| parse_inlines(cell))
                        .collect();
                    rows.push(cells);
                    i += 1;
                }
                blocks.push(Block::Table {
                    headers,
                    alignments,
                    rows,
                });
                continue;
            }
        }

        // List item
        if let Some((indent, marker, rest)) = parse_list_item(line) {
            blocks.push(Block::ListItem {
                indent,
                marker,
                inlines: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        // Paragraph: collect consecutive plain lines, preserving single-Enter line breaks
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            let lt = l.trim();
            if lt.is_empty()
                || lt.starts_with("```")
                || lt.starts_with("$$")
                || lt.starts_with('>')
                || (lt.starts_with('|')
                    && i + 1 < lines.len()
                    && is_table_separator(lines[i + 1].trim()))
                || parse_heading(l).is_some()
                || is_horizontal_rule(l)
                || parse_list_item(l).is_some()
            {
                break;
            }
            para_lines.push(parse_inlines(lt));
            i += 1;
        }
        blocks.push(Block::Paragraph { lines: para_lines });
    }

    blocks
}

// --- Line Wrapping & Rendering ---

#[derive(Clone)]
enum Atom {
    Word {
        text: String,
        bold: bool,
        italic: bool,
        strike: bool,
        code: bool,
        highlight: bool,
        link: bool,
        width: f64,
        ascent: f64,
        descent: f64,
        is_space: bool,
    },
    Math {
        latex: String,
        metrics: MathMetrics,
    },
}

impl Atom {
    fn width(&self) -> f64 {
        match self {
            Atom::Word { width, .. } => *width,
            Atom::Math { metrics, .. } => metrics.width,
        }
    }

    fn ascent(&self) -> f64 {
        match self {
            Atom::Word { ascent, .. } => *ascent,
            Atom::Math { metrics, .. } => metrics.ascent,
        }
    }

    fn descent(&self) -> f64 {
        match self {
            Atom::Word { descent, .. } => *descent,
            Atom::Math { metrics, .. } => metrics.descent,
        }
    }

    fn is_space(&self) -> bool {
        matches!(self, Atom::Word { is_space: true, .. })
    }
}

struct WrappedLine {
    atoms: Vec<Atom>,
    width: f64,
    ascent: f64,
    descent: f64,
}

fn build_run_layout<T: Text>(
    piet_text: &mut T,
    text: &str,
    font_size: f64,
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    style: &TextStyle,
) -> Option<T::TextLayout> {
    let family = if code {
        piet_text
            .font_family("monospace")
            .unwrap_or(FontFamily::MONOSPACE)
    } else {
        piet_text
            .font_family(&style.font_family)
            .unwrap_or(FontFamily::SERIF)
    };
    let effective_size = if code { font_size * 0.88 } else { font_size };
    let weight = if bold {
        FontWeight::BOLD
    } else {
        FontWeight::new(style.font_weight)
    };
    let font_style = if italic {
        FontStyle::Italic
    } else {
        style.font_style.into()
    };

    let mut builder = piet_text
        .new_text_layout(text.to_string())
        .font(family, effective_size)
        .default_attribute(TextAttribute::Weight(weight))
        .default_attribute(TextAttribute::Style(font_style))
        .text_color(piet::Color::from(style.color));

    if strike {
        builder = builder.default_attribute(TextAttribute::Strikethrough(true));
    }

    builder.build().ok()
}

fn measure_word<T: Text>(
    piet_text: &mut T,
    word: &str,
    font_size: f64,
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    style: &TextStyle,
) -> (f64, f64, f64) {
    if let Some(layout) = build_run_layout(
        piet_text, word, font_size, bold, italic, strike, code, style,
    ) {
        let size = layout.size();
        let pad = if code { font_size * 0.22 } else { 0.0 };
        let mut w = size.width.max(layout.trailing_whitespace_width());
        if w <= 0.0 && word.chars().all(char::is_whitespace) {
            w = word.chars().count() as f64 * font_size * 0.28;
        }
        if let Some(lm) = layout.line_metric(0) {
            return (
                w + pad,
                lm.baseline.max(font_size * 0.7),
                (lm.height - lm.baseline).max(font_size * 0.2),
            );
        }
        return (w + pad, size.height * 0.8, size.height * 0.2);
    }
    (
        word.chars().count() as f64 * font_size * 0.5,
        font_size * 0.8,
        font_size * 0.2,
    )
}

fn tokenize_inlines<T: Text>(
    piet_text: &mut T,
    inlines: &[Inline],
    font_size: f64,
    force_bold: bool,
    style: &TextStyle,
) -> Vec<Atom> {
    let mut atoms = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Math { latex } => {
                let metrics =
                    latex::measure_latex(piet_text, latex, font_size, false, &style.font_family);
                atoms.push(Atom::Math {
                    latex: latex.clone(),
                    metrics,
                });
            }
            Inline::Text {
                text,
                bold,
                italic,
                strike,
                code,
                highlight,
                link,
            } => {
                let bold = *bold || force_bold;
                if *code {
                    let (w, a, d) = measure_word(
                        piet_text, text, font_size, bold, *italic, *strike, true, style,
                    );
                    atoms.push(Atom::Word {
                        text: text.clone(),
                        bold,
                        italic: *italic,
                        strike: *strike,
                        code: true,
                        highlight: *highlight,
                        link: *link,
                        width: w,
                        ascent: a,
                        descent: d,
                        is_space: false,
                    });
                    continue;
                }

                // Split into alternating non-whitespace words and whitespace runs
                let mut cur = String::new();
                let mut cur_space = None;
                for ch in text.chars() {
                    let sp = ch.is_whitespace();
                    if cur_space.is_some() && cur_space != Some(sp) {
                        let tok = std::mem::take(&mut cur);
                        let (w, a, d) = measure_word(
                            piet_text, &tok, font_size, bold, *italic, *strike, false, style,
                        );
                        atoms.push(Atom::Word {
                            text: tok,
                            bold,
                            italic: *italic,
                            strike: *strike,
                            code: false,
                            highlight: *highlight,
                            link: *link,
                            width: w,
                            ascent: a,
                            descent: d,
                            is_space: cur_space.unwrap(),
                        });
                    }
                    cur_space = Some(sp);
                    cur.push(ch);
                }
                if !cur.is_empty() {
                    let (w, a, d) = measure_word(
                        piet_text, &cur, font_size, bold, *italic, *strike, false, style,
                    );
                    atoms.push(Atom::Word {
                        text: cur,
                        bold,
                        italic: *italic,
                        strike: *strike,
                        code: false,
                        highlight: *highlight,
                        link: *link,
                        width: w,
                        ascent: a,
                        descent: d,
                        is_space: cur_space.unwrap_or(false),
                    });
                }
            }
        }
    }
    atoms
}

fn wrap_atoms(atoms: Vec<Atom>, max_width: f64, default_font_size: f64) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut cur_atoms: Vec<Atom> = Vec::new();
    let mut cur_w = 0.0;

    for atom in atoms {
        if cur_atoms.is_empty() && atom.is_space() {
            continue;
        }
        let aw = atom.width();
        if !cur_atoms.is_empty() && !atom.is_space() && cur_w + aw > max_width {
            while cur_atoms.last().map(|a| a.is_space()).unwrap_or(false) {
                let removed = cur_atoms.pop().unwrap();
                cur_w -= removed.width();
            }
            let ascent = cur_atoms
                .iter()
                .map(|a| a.ascent())
                .fold(default_font_size * 0.75, f64::max);
            let descent = cur_atoms
                .iter()
                .map(|a| a.descent())
                .fold(default_font_size * 0.25, f64::max);
            lines.push(WrappedLine {
                atoms: std::mem::take(&mut cur_atoms),
                width: cur_w,
                ascent,
                descent,
            });
            cur_w = 0.0;
        }
        cur_w += aw;
        cur_atoms.push(atom);
    }

    while cur_atoms.last().map(|a| a.is_space()).unwrap_or(false) {
        let removed = cur_atoms.pop().unwrap();
        cur_w -= removed.width();
    }

    if !cur_atoms.is_empty() || lines.is_empty() {
        let ascent = cur_atoms
            .iter()
            .map(|a| a.ascent())
            .fold(default_font_size * 0.75, f64::max);
        let descent = cur_atoms
            .iter()
            .map(|a| a.descent())
            .fold(default_font_size * 0.25, f64::max);
        lines.push(WrappedLine {
            atoms: cur_atoms,
            width: cur_w,
            ascent,
            descent,
        });
    }

    lines
}

fn draw_wrapped_lines(
    cx: &mut impl RenderContext,
    lines: &[WrappedLine],
    start_x: f64,
    mut y: f64,
    avail_w: f64,
    font_size: f64,
    style: &TextStyle,
) -> (f64, f64) {
    let mut max_w = 0.0_f64;
    let line_gap = font_size * 0.22;

    for (idx, line) in lines.iter().enumerate() {
        let baseline_y = y + line.ascent;
        let offset_x = if avail_w.is_finite() {
            match style.alignment {
                TextAlignment::Start | TextAlignment::Fill => 0.0,
                TextAlignment::Center => ((avail_w - line.width) * 0.5).max(0.0),
                TextAlignment::End => (avail_w - line.width).max(0.0),
            }
        } else {
            0.0
        };
        let mut cur_x = start_x + offset_x;

        for atom in &line.atoms {
            match atom {
                Atom::Math { latex, metrics } => {
                    latex::draw_latex(
                        cx,
                        latex,
                        cur_x,
                        baseline_y,
                        font_size,
                        false,
                        style.color,
                        &style.font_family,
                    );
                    cur_x += metrics.width;
                }
                Atom::Word {
                    text,
                    bold,
                    italic,
                    strike,
                    code,
                    highlight,
                    link,
                    width,
                    ascent,
                    descent,
                    ..
                } => {
                    if *highlight {
                        let hl_color = piet::Color::rgba8(255, 224, 70, 115);
                        let rect = RoundedRect::new(
                            cur_x,
                            baseline_y - ascent * 0.92,
                            cur_x + *width,
                            baseline_y + descent * 0.78,
                            font_size * 0.14,
                        );
                        cx.fill(rect, &hl_color);
                    }
                    if *code {
                        let bg_color = piet::Color::rgba8(128, 128, 128, 38);
                        let rect = RoundedRect::new(
                            cur_x,
                            baseline_y - ascent * 0.9,
                            cur_x + *width,
                            baseline_y + descent * 0.75,
                            font_size * 0.16,
                        );
                        cx.fill(rect, &bg_color);
                    }
                    let mut run_style = style.clone();
                    if *link {
                        run_style.color = Color::new(0.18, 0.48, 0.88, style.color.a);
                    }
                    if let Some(layout) = build_run_layout(
                        cx.text(),
                        text,
                        font_size,
                        *bold,
                        *italic,
                        *strike,
                        *code,
                        &run_style,
                    ) {
                        let pad = if *code { font_size * 0.11 } else { 0.0 };
                        let lm_base = layout
                            .line_metric(0)
                            .map(|lm| lm.baseline)
                            .unwrap_or(*ascent);
                        cx.draw_text(&layout, Point::new(cur_x + pad, baseline_y - lm_base));
                    }
                    if *link {
                        let link_color = piet::Color::rgba8(46, 122, 224, 210);
                        let ul_y = baseline_y + (font_size * 0.12).max(1.5);
                        cx.stroke(
                            kurbo::Line::new((cur_x, ul_y), (cur_x + *width, ul_y)),
                            &link_color,
                            (font_size * 0.055).max(1.0),
                        );
                    }
                    cur_x += *width;
                }
            }
        }

        max_w = max_w.max(line.width);
        y += line.ascent + line.descent;
        if idx + 1 < lines.len() {
            y += line_gap;
        }
    }

    (max_w, y)
}

fn measure_wrapped_lines(lines: &[WrappedLine], font_size: f64) -> (f64, f64) {
    let mut max_w = 0.0_f64;
    let mut total_h = 0.0_f64;
    let line_gap = font_size * 0.22;
    for (idx, line) in lines.iter().enumerate() {
        max_w = max_w.max(line.width);
        total_h += line.ascent + line.descent;
        if idx + 1 < lines.len() {
            total_h += line_gap;
        }
    }
    (max_w, total_h)
}

fn heading_scale(level: usize) -> f64 {
    match level {
        1 => 1.75,
        2 => 1.45,
        3 => 1.22,
        4 => 1.1,
        5 => 1.0,
        _ => 0.95,
    }
}

struct TableLayout {
    col_widths: Vec<f64>,
    row_heights: Vec<f64>,
    alignments: Vec<TextAlignment>,
    all_rows: Vec<Vec<Vec<Atom>>>,
    pad_x: f64,
    pad_y: f64,
}

fn layout_table<T: Text>(
    piet_text: &mut T,
    headers: &[Vec<Inline>],
    alignments: &[TextAlignment],
    rows: &[Vec<Vec<Inline>>],
    max_w_limit: f64,
    style: &TextStyle,
) -> TableLayout {
    let fs = style.font_size;
    let num_cols = headers
        .len()
        .max(rows.iter().map(|r| r.len()).max().unwrap_or(0))
        .max(1);
    let pad_x = fs * 0.45;
    let pad_y = fs * 0.28;
    let mut col_widths = vec![fs * 2.5; num_cols];
    let mut all_rows: Vec<Vec<Vec<Atom>>> = Vec::with_capacity(1 + rows.len());

    let mut tokenize_row = |cells: &[Vec<Inline>], bold: bool| {
        let mut row_atoms = Vec::with_capacity(num_cols);
        for c in 0..num_cols {
            let empty = Vec::new();
            let cell = cells.get(c).unwrap_or(&empty);
            let atoms = tokenize_inlines(piet_text, cell, fs, bold, style);
            let lines = wrap_atoms(atoms.clone(), f64::INFINITY, fs);
            let (w, _) = measure_wrapped_lines(&lines, fs);
            col_widths[c] = col_widths[c].max(w + pad_x * 2.0);
            row_atoms.push(atoms);
        }
        all_rows.push(row_atoms);
    };

    tokenize_row(headers, true);
    for row in rows {
        tokenize_row(row, false);
    }

    // Respect box `max_width` by scaling columns down before wrapping cell content.
    let natural_w: f64 = col_widths.iter().sum();
    if max_w_limit.is_finite() && natural_w > max_w_limit && natural_w > 0.0 {
        let scale = max_w_limit / natural_w;
        for cw in &mut col_widths {
            *cw = (*cw * scale).max(pad_x * 2.0 + fs * 0.8);
        }
        let clamped_w: f64 = col_widths.iter().sum();
        if clamped_w > max_w_limit {
            let shrink = (max_w_limit / clamped_w).max(1e-3);
            for cw in &mut col_widths {
                *cw *= shrink;
            }
        }
    }

    let mut row_heights = Vec::with_capacity(all_rows.len());
    for row_atoms in &all_rows {
        let mut max_h = fs * 1.3;
        for (atoms, &cw) in row_atoms.iter().zip(&col_widths) {
            let cell_avail = (cw - pad_x * 2.0).max(1.0);
            let wrapped = wrap_atoms(atoms.clone(), cell_avail + 1e-6, fs);
            let (_, h) = measure_wrapped_lines(&wrapped, fs);
            max_h = max_h.max(h + pad_y * 2.0);
        }
        row_heights.push(max_h);
    }

    let col_alignments = (0..num_cols)
        .map(|c| alignments.get(c).copied().unwrap_or(TextAlignment::Start))
        .collect();

    TableLayout {
        col_widths,
        row_heights,
        alignments: col_alignments,
        all_rows,
        pad_x,
        pad_y,
    }
}

pub fn measure_markdown<T: Text>(piet_text: &mut T, text: &str, style: &TextStyle) -> Vector2 {
    let blocks = parse_blocks(text);
    let max_w_limit = style.max_width().unwrap_or(f64::INFINITY);
    let aligned_to_box = !matches!(style.alignment, TextAlignment::Start | TextAlignment::Fill);
    let fs = style.font_size;
    let block_gap = fs * 0.45;
    let mut total_w = 0.0_f64;
    let mut total_h = 0.0_f64;

    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Heading { level, inlines } => {
                let h_fs = fs * heading_scale(*level);
                let atoms = tokenize_inlines(piet_text, inlines, h_fs, true, style);
                let lines = wrap_atoms(atoms, max_w_limit, h_fs);
                let (w, h) = measure_wrapped_lines(&lines, h_fs);
                total_w = total_w.max(w);
                if max_w_limit.is_finite() && (*level <= 2 || aligned_to_box) {
                    total_w = total_w.max(max_w_limit);
                }
                total_h += h + if *level <= 2 { fs * 0.2 } else { 0.0 };
            }
            Block::Paragraph { lines: para_lines } => {
                let line_gap = fs * 0.22;
                for (li, l_inlines) in para_lines.iter().enumerate() {
                    let atoms = tokenize_inlines(piet_text, l_inlines, fs, false, style);
                    let wrapped = wrap_atoms(atoms, max_w_limit, fs);
                    let (w, h) = measure_wrapped_lines(&wrapped, fs);
                    total_w = total_w.max(w);
                    if max_w_limit.is_finite() && aligned_to_box {
                        total_w = total_w.max(max_w_limit);
                    }
                    total_h += h;
                    if li + 1 < para_lines.len() {
                        total_h += line_gap;
                    }
                }
            }
            Block::DisplayMath { latex } => {
                let m = latex::measure_latex(piet_text, latex, fs * 1.15, true, &style.font_family);
                total_w = total_w.max(m.width);
                if max_w_limit.is_finite() {
                    total_w = total_w.max(max_w_limit);
                }
                total_h += m.height() + fs * 0.2;
            }
            Block::CodeBlock { code } => {
                let pad = fs * 0.4;
                if let Some(layout) =
                    build_run_layout(piet_text, code, fs, false, false, false, true, style)
                {
                    let sz = layout.size();
                    total_w = total_w.max(sz.width + 2.0 * pad);
                    total_h += sz.height + 2.0 * pad;
                }
            }
            Block::Blockquote { lines } => {
                let indent = fs * 0.85;
                let avail = (max_w_limit - indent).max(fs * 2.0);
                let mut q_h = 0.0;
                for (li, l_inlines) in lines.iter().enumerate() {
                    let atoms = tokenize_inlines(piet_text, l_inlines, fs, false, style);
                    let wrapped = wrap_atoms(atoms, avail, fs);
                    let (w, h) = measure_wrapped_lines(&wrapped, fs);
                    total_w = total_w.max(indent + w);
                    if max_w_limit.is_finite() && aligned_to_box {
                        total_w = total_w.max(max_w_limit);
                    }
                    q_h += h + if li + 1 < lines.len() { fs * 0.2 } else { 0.0 };
                }
                total_h += q_h;
            }
            Block::ListItem {
                indent,
                marker,
                inlines,
            } => {
                let left = (*indent as f64) * fs * 1.2;
                let (mw, _, _) =
                    measure_word(piet_text, marker, fs, false, false, false, false, style);
                let avail = (max_w_limit - left - mw).max(fs * 2.0);
                let atoms = tokenize_inlines(piet_text, inlines, fs, false, style);
                let lines = wrap_atoms(atoms, avail, fs);
                let (w, h) = measure_wrapped_lines(&lines, fs);
                total_w = total_w.max(left + mw + w);
                if max_w_limit.is_finite() && aligned_to_box {
                    total_w = total_w.max(max_w_limit);
                }
                total_h += h;
            }
            Block::Table {
                headers,
                alignments,
                rows,
            } => {
                let table = layout_table(piet_text, headers, alignments, rows, max_w_limit, style);
                let table_w: f64 = table.col_widths.iter().sum();
                let table_h: f64 = table.row_heights.iter().sum();
                total_w = total_w.max(table_w);
                total_h += table_h;
            }
            Block::HorizontalRule => {
                let w = if max_w_limit.is_finite() {
                    max_w_limit
                } else {
                    fs * 12.0
                };
                total_w = total_w.max(w);
                total_h += fs * 0.5;
            }
        }
        if idx + 1 < blocks.len() {
            total_h += block_gap;
        }
    }

    Vector2::new(total_w.max(1.0), total_h.max(1.0))
}

pub fn draw_markdown(
    cx: &mut impl RenderContext,
    text: &str,
    style: &TextStyle,
) -> anyhow::Result<()> {
    let blocks = parse_blocks(text);
    let max_w_limit = style.max_width().unwrap_or(f64::INFINITY);
    let measured = measure_markdown(cx.text(), text, style);
    let box_w = if max_w_limit.is_finite() {
        max_w_limit.max(measured.x)
    } else {
        measured.x
    };
    let fs = style.font_size;
    let block_gap = fs * 0.45;
    let mut y = 0.0;

    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Heading { level, inlines } => {
                let h_fs = fs * heading_scale(*level);
                let atoms = tokenize_inlines(cx.text(), inlines, h_fs, true, style);
                let lines = wrap_atoms(atoms, max_w_limit, h_fs);
                let (_w, next_y) = draw_wrapped_lines(cx, &lines, 0.0, y, box_w, h_fs, style);
                y = next_y;
                if *level <= 2 {
                    let rule_y = y + fs * 0.08;
                    let rule_color = piet::Color::from(Color {
                        a: (style.color.a * 0.25).clamp(0.0, 1.0),
                        ..style.color
                    });
                    cx.stroke(
                        kurbo::Line::new((0.0, rule_y), (box_w, rule_y)),
                        &rule_color,
                        (fs * 0.04).max(1.0),
                    );
                    y += fs * 0.2;
                }
            }
            Block::Paragraph { lines: para_lines } => {
                let line_gap = fs * 0.22;
                for (li, l_inlines) in para_lines.iter().enumerate() {
                    let atoms = tokenize_inlines(cx.text(), l_inlines, fs, false, style);
                    let wrapped = wrap_atoms(atoms, max_w_limit, fs);
                    let (_w, next_y) = draw_wrapped_lines(cx, &wrapped, 0.0, y, box_w, fs, style);
                    y = next_y;
                    if li + 1 < para_lines.len() {
                        y += line_gap;
                    }
                }
            }
            Block::DisplayMath { latex } => {
                let m_fs = fs * 1.15;
                let m = latex::measure_latex(cx.text(), latex, m_fs, true, &style.font_family);
                let x = ((box_w - m.width) * 0.5).max(0.0);
                let baseline_y = y + fs * 0.1 + m.ascent;
                latex::draw_latex(
                    cx,
                    latex,
                    x,
                    baseline_y,
                    m_fs,
                    true,
                    style.color,
                    &style.font_family,
                );
                y += m.height() + fs * 0.2;
            }
            Block::CodeBlock { code } => {
                let pad = fs * 0.4;
                if let Some(layout) =
                    build_run_layout(cx.text(), code, fs, false, false, false, true, style)
                {
                    let sz = layout.size();
                    let w = sz.width + 2.0 * pad;
                    let h = sz.height + 2.0 * pad;
                    let bg = piet::Color::rgba8(128, 128, 128, 28);
                    let border = piet::Color::rgba8(128, 128, 128, 70);
                    let rr = RoundedRect::new(
                        0.0,
                        y,
                        w.max(box_w.min(sz.width + 2.0 * pad)),
                        y + h,
                        fs * 0.2,
                    );
                    cx.fill(rr, &bg);
                    cx.stroke(rr, &border, 1.0);
                    cx.draw_text(&layout, Point::new(pad, y + pad));
                    y += h;
                }
            }
            Block::Blockquote { lines } => {
                let indent = fs * 0.85;
                let avail = (max_w_limit - indent).max(fs * 2.0);
                let start_y = y;
                for (li, l_inlines) in lines.iter().enumerate() {
                    let atoms = tokenize_inlines(cx.text(), l_inlines, fs, false, style);
                    let wrapped = wrap_atoms(atoms, avail, fs);
                    let (_w, next_y) = draw_wrapped_lines(
                        cx,
                        &wrapped,
                        indent,
                        y,
                        (box_w - indent).max(1.0),
                        fs,
                        style,
                    );
                    y = next_y;
                    if li + 1 < lines.len() {
                        y += fs * 0.2;
                    }
                }
                let bar_color = piet::Color::rgba8(120, 120, 140, 140);
                cx.fill(Rect::new(fs * 0.15, start_y, fs * 0.32, y), &bar_color);
            }
            Block::ListItem {
                indent,
                marker,
                inlines,
            } => {
                let left = (*indent as f64) * fs * 1.2;
                let (mw, ma, _md) =
                    measure_word(cx.text(), marker, fs, false, false, false, false, style);
                if let Some(m_layout) =
                    build_run_layout(cx.text(), marker, fs, false, false, false, false, style)
                {
                    let base = m_layout.line_metric(0).map(|lm| lm.baseline).unwrap_or(ma);
                    let atoms = tokenize_inlines(cx.text(), inlines, fs, false, style);
                    let avail = (max_w_limit - left - mw).max(fs * 2.0);
                    let lines = wrap_atoms(atoms, avail, fs);
                    let first_ascent = lines.first().map(|l| l.ascent).unwrap_or(ma);
                    cx.draw_text(&m_layout, Point::new(left, y + first_ascent - base));
                    let (_w, next_y) = draw_wrapped_lines(
                        cx,
                        &lines,
                        left + mw,
                        y,
                        (box_w - left - mw).max(1.0),
                        fs,
                        style,
                    );
                    y = next_y;
                }
            }
            Block::Table {
                headers,
                alignments,
                rows,
            } => {
                let table =
                    layout_table(cx.text(), headers, alignments, rows, max_w_limit, style);
                let table_w: f64 = table.col_widths.iter().sum();
                let table_h: f64 = table.row_heights.iter().sum();
                let header_bg = piet::Color::rgba8(128, 128, 140, 38);
                let border_color = piet::Color::rgba8(128, 128, 140, 110);

                // Header background
                if let Some(&hh) = table.row_heights.first() {
                    cx.fill(Rect::new(0.0, y, table_w, y + hh), &header_bg);
                }

                // Draw cells
                let mut cur_y = y;
                for (row_idx, (row_atoms, &rh)) in table
                    .all_rows
                    .iter()
                    .zip(&table.row_heights)
                    .enumerate()
                {
                    let mut cur_x = 0.0;
                    for (col_idx, (atoms, &cw)) in
                        row_atoms.iter().zip(&table.col_widths).enumerate()
                    {
                        let cell_w = (cw - table.pad_x * 2.0).max(1.0);
                        let wrapped = wrap_atoms(atoms.clone(), cell_w + 1e-6, fs);
                        let mut cell_style = style.clone();
                        cell_style.alignment = table
                            .alignments
                            .get(col_idx)
                            .copied()
                            .unwrap_or(TextAlignment::Start);
                        let _ = draw_wrapped_lines(
                            cx,
                            &wrapped,
                            cur_x + table.pad_x,
                            cur_y + table.pad_y,
                            cell_w,
                            fs,
                            &cell_style,
                        );
                        cur_x += cw;
                    }
                    cur_y += rh;
                    if row_idx + 1 < table.all_rows.len() {
                        cx.stroke(
                            kurbo::Line::new((0.0, cur_y), (table_w, cur_y)),
                            &border_color,
                            1.0,
                        );
                    }
                }

                // Inset outer border by half stroke width so the 1.2px border stays inside table bounds.
                let half_b = 0.6;
                cx.stroke(
                    Rect::new(
                        half_b,
                        y + half_b,
                        (table_w - half_b).max(half_b),
                        (y + table_h - half_b).max(y + half_b),
                    ),
                    &border_color,
                    1.2,
                );
                let mut col_x = 0.0;
                for &cw in &table.col_widths[..table.col_widths.len().saturating_sub(1)] {
                    col_x += cw;
                    cx.stroke(
                        kurbo::Line::new((col_x, y), (col_x, y + table_h)),
                        &border_color,
                        1.0,
                    );
                }

                y += table_h;
            }
            Block::HorizontalRule => {
                let rule_y = y + fs * 0.25;
                let rule_color = piet::Color::rgba8(128, 128, 128, 110);
                cx.stroke(
                    kurbo::Line::new((0.0, rule_y), (box_w, rule_y)),
                    &rule_color,
                    (fs * 0.05).max(1.2),
                );
                y += fs * 0.5;
            }
        }

        if idx + 1 < blocks.len() {
            y += block_gap;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_inline_formatting_and_math() {
        let inlines = parse_inlines("Hallo **fett** und *kursiv* mit $x^2 + \\alpha$ und `code`");
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Text {
                text,
                bold: true,
                ..
            } if text == "fett"
        )));
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Text {
                text,
                italic: true,
                ..
            } if text == "kursiv"
        )));
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Math { latex } if latex == "x^2 + \\alpha"
        )));
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Text {
                text,
                code: true,
                ..
            } if text == "code"
        )));
    }

    #[test]
    fn parse_escaped_dollar_and_utf8() {
        let inlines = parse_inlines("Preis: \\$100 für Café & Überlegung");
        assert_eq!(inlines.len(), 1);
        match &inlines[0] {
            Inline::Text { text, .. } => assert_eq!(text, "Preis: $100 für Café & Überlegung"),
            other => panic!("Expected plain text, got {other:?}"),
        }
    }

    #[test]
    fn parse_blocks_all_types() {
        let md = "\
# Überschrift

Ein Absatz mit **Text** und $a^2$.

$$\\int_0^1 x^2 dx = \\frac{1}{3}$$

- Punkt 1
  - [x] Erledigt
- [ ] Offen

> Zitat

```
let x = 1;
```

---
";
        let blocks = parse_blocks(md);
        assert!(matches!(blocks[0], Block::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], Block::Paragraph { .. }));
        assert!(matches!(blocks[2], Block::DisplayMath { .. }));
        assert!(matches!(blocks[3], Block::ListItem { indent: 0, .. }));
        assert!(matches!(blocks[4], Block::ListItem { indent: 1, .. }));
        assert!(matches!(blocks[5], Block::ListItem { indent: 0, .. }));
        assert!(matches!(blocks[6], Block::Blockquote { .. }));
        assert!(matches!(blocks[7], Block::CodeBlock { .. }));
        assert!(matches!(blocks[8], Block::HorizontalRule));
    }

    #[test]
    fn measure_markdown_returns_positive_size() {
        let mut text = piet_cairo::CairoText::new();
        let mut style = TextStyle::default();
        style.set_max_width(Some(500.0));
        let size = measure_markdown(
            &mut text,
            "# Mathe\n\nSatz des Pythagoras: $a^2 + b^2 = c^2$\n\n$$\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}$$",
            &style,
        );
        assert!(size.x > 50.0);
        assert!(size.y > 50.0);
    }

    #[test]
    fn single_newline_preserves_line_break() {
        let blocks = parse_blocks("Zeile 1\nZeile 2\nZeile 3");
        match &blocks[0] {
            Block::Paragraph { lines } => assert_eq!(lines.len(), 3),
            other => panic!("Expected Paragraph, got {other:?}"),
        }

        let mut text = piet_cairo::CairoText::new();
        let style = TextStyle::default();
        let single = measure_markdown(&mut text, "Zeile 1", &style);
        let multi = measure_markdown(&mut text, "Zeile 1\nZeile 2\nZeile 3", &style);
        assert!(multi.y > 2.0 * single.y);
    }

    #[test]
    fn space_between_math_and_text_has_width() {
        let mut text = piet_cairo::CairoText::new();
        let style = TextStyle::default();
        let no_space = measure_markdown(&mut text, "$f(x)$f", &style);
        let with_space = measure_markdown(&mut text, "$f(x)$ f", &style);
        assert!(with_space.x > no_space.x);
    }

    #[test]
    fn parse_and_measure_markdown_table() {
        let md = "| Name | Wert |\n| --- | --- |\n| $x^2$ | **42** |\n| $y$ | 99 |";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::Table { headers, rows, .. } => {
                assert_eq!(headers.len(), 2);
                assert_eq!(rows.len(), 2);
            }
            other => panic!("Expected Table, got {other:?}"),
        }

        let mut text = piet_cairo::CairoText::new();
        let style = TextStyle::default();
        let size = measure_markdown(&mut text, md, &style);
        assert!(size.x > 40.0 && size.y > 40.0);
    }

    #[test]
    fn bold_does_not_corrupt_following_text() {
        let inlines = parse_inlines("**fett**ä und __stark__ b");
        assert_eq!(
            inlines,
            vec![
                Inline::Text {
                    text: "fett".to_string(),
                    bold: true,
                    italic: false,
                    strike: false,
                    code: false,
                    highlight: false,
                    link: false,
                },
                Inline::Text {
                    text: "ä und ".to_string(),
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                    highlight: false,
                    link: false,
                },
                Inline::Text {
                    text: "stark".to_string(),
                    bold: true,
                    italic: false,
                    strike: false,
                    code: false,
                    highlight: false,
                    link: false,
                },
                Inline::Text {
                    text: " b".to_string(),
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                    highlight: false,
                    link: false,
                },
            ]
        );
    }

    #[test]
    fn table_cells_preserve_math_code_and_escaped_pipes() {
        let md = "| A | B |\n| --- | --- |\n| $|x|$ | `a|b` \\| c |";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::Table { headers, rows, .. } => {
                assert_eq!(headers.len(), 2);
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].len(), 2);
                assert_eq!(
                    rows[0][0],
                    vec![Inline::Math {
                        latex: "|x|".to_string()
                    }]
                );
            }
            other => panic!("Expected Table, got {other:?}"),
        }
    }

    #[test]
    fn table_splits_currency_inline_code_and_alignments() {
        let md = "| Col1 | Col2 | Col3 |\n| - | :-: | -: |\n| $5 | $10 | `a\\|b` |";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 1);
        match &blocks[0] {
            Block::Table {
                headers,
                alignments,
                rows,
            } => {
                assert_eq!(headers.len(), 3);
                assert_eq!(
                    alignments,
                    &vec![
                        TextAlignment::Start,
                        TextAlignment::Center,
                        TextAlignment::End
                    ]
                );
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].len(), 3);
            }
            other => panic!("Expected Table, got {other:?}"),
        }
    }

    #[test]
    fn wide_table_wraps_within_max_width() {
        let md = "| Left Column Header | Middle Column Header | Right Column Header |\n| --- | --- | --- |\n| Long cell value with several words | Another long cell with words | Third long cell here |";
        let mut text = piet_cairo::CairoText::new();
        let mut style = TextStyle::default();
        style.set_max_width(Some(240.0));
        let size = measure_markdown(&mut text, md, &style);
        assert!(size.x <= 240.1, "table width {} exceeded max_width 240", size.x);
    }

    #[test]
    fn deep_inline_nesting_does_not_overflow() {
        let nested = format!("{}text{}", "**".repeat(64), "**".repeat(64));
        let inlines = parse_inlines(&nested);
        assert!(!inlines.is_empty());
    }

    #[test]
    fn display_math_and_h1_width_consistent_with_max_width() {
        let mut text = piet_cairo::CairoText::new();
        let mut style = TextStyle::default();
        style.set_max_width(Some(500.0));
        let h1_size = measure_markdown(&mut text, "# Hi", &style);
        assert!(h1_size.x >= 500.0);

        let dm_size = measure_markdown(&mut text, "$$x$$", &style);
        assert!(dm_size.x >= 500.0);
    }

    #[test]
    fn parses_highlight_and_links() {
        let inlines = parse_inlines("==key== [HyprNote](https://example.com)");
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Text { text, highlight: true, .. } if text == "key"
        )));
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Text { text, link: true, .. } if text == "HyprNote"
        )));
    }
}

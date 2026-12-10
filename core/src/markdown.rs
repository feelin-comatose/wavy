//! A small Markdown reader for the guides shown inside the app (docs/*.md): headings, paragraphs,
//! lists, tables, code blocks; inline **bold**, *italic*, `code` and [links](target).
//! Only what those guides use — not a full CommonMark parser.

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// level (1–6), text, anchor (GitHub-style, for `#anchor` links)
    Heading(u8, String, String),
    Para(String),
    /// ordered?, items
    List(bool, Vec<String>),
    /// header cells, rows
    Table(Vec<String>, Vec<Vec<String>>),
    Code(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Span {
    Text { text: String, bold: bool, italic: bool },
    Code(String),
    Link { text: String, target: String },
}

/// GitHub's heading anchors: lowercase, spaces become "-", other punctuation is dropped.
pub fn anchor(heading: &str) -> String {
    heading.trim().to_lowercase().chars().filter_map(|c| match c {
        ' ' => Some('-'),
        c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
        _ => None,
    }).collect()
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) { return Some((false, r)); }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 { if let Some(r) = t[digits..].strip_prefix(". ") { return Some((true, r)); } }
    None
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim().trim_start_matches('|').trim_end_matches('|');
    // a "|" inside `code` isn't a cell border
    let mut out = vec![String::new()];
    let mut code = false;
    for c in t.chars() {
        if c == '`' { code = !code; }
        if c == '|' && !code { out.push(String::new()); } else { out.last_mut().unwrap().push(c); }
    }
    out.into_iter().map(|c| c.trim().to_string()).collect()
}

pub fn parse(md: &str) -> Vec<Block> {
    let lines: Vec<&str> = md.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.is_empty() { i += 1; continue; }
        if t.starts_with("```") {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") { code.push(lines[i]); i += 1; }
            out.push(Block::Code(code.join("\n")));
            i += 1;
            continue;
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            let text = t[hashes..].trim().to_string();
            out.push(Block::Heading(hashes as u8, text.clone(), anchor(&text)));
            i += 1;
            continue;
        }
        if t.starts_with('|') {
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                let r = cells(lines[i]);
                // the "| --- | --- |" line
                if !r.iter().all(|c| !c.is_empty() && c.chars().all(|c| c == '-' || c == ':')) { rows.push(r); }
                i += 1;
            }
            let head = if rows.is_empty() { vec![] } else { rows.remove(0) };
            out.push(Block::Table(head, rows));
            continue;
        }
        if let Some((ordered, first)) = list_item(line) {
            let mut items = vec![first.trim().to_string()];
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() { break; }
                match list_item(l) {
                    Some((_, r)) => items.push(r.trim().to_string()),
                    // an indented line continues the item
                    None if l.starts_with(' ') => { let last = items.last_mut().unwrap(); last.push(' '); last.push_str(l.trim()); }
                    None => break,
                }
                i += 1;
            }
            out.push(Block::List(ordered, items));
            continue;
        }
        let mut para = vec![t];
        i += 1;
        while i < lines.len() {
            let l = lines[i].trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with('|') || l.starts_with("```") || list_item(lines[i]).is_some() { break; }
            para.push(l);
            i += 1;
        }
        out.push(Block::Para(para.join(" ")));
    }
    out
}

/// Inline formatting of one paragraph, list item or table cell.
pub fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Span>, bold: bool, italic: bool| {
        if !cur.is_empty() { out.push(Span::Text { text: std::mem::take(cur), bold, italic }); }
    };
    let c: Vec<char> = text.chars().collect();
    let find = |from: usize, pat: &str| -> Option<usize> {
        let p: Vec<char> = pat.chars().collect();
        (from..c.len()).find(|&k| c[k..].starts_with(&p))
    };
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '`' => if let Some(e) = find(i + 1, "`") {
                flush(&mut cur, &mut out, bold, italic);
                out.push(Span::Code(c[i + 1..e].iter().collect()));
                i = e + 1;
                continue;
            },
            '[' => if let Some(m) = find(i + 1, "](") {
                if let Some(e) = find(m + 2, ")") {
                    flush(&mut cur, &mut out, bold, italic);
                    out.push(Span::Link { text: c[i + 1..m].iter().collect(), target: c[m + 2..e].iter().collect() });
                    i = e + 1;
                    continue;
                }
            },
            '*' if c.get(i + 1) == Some(&'*') => { flush(&mut cur, &mut out, bold, italic); bold = !bold; i += 2; continue; }
            // a lone "*" between letters/spaces toggles italic; "*" with spaces on both sides is just a star
            '*' if !(i > 0 && c[i - 1] == ' ' && c.get(i + 1) == Some(&' ')) => { flush(&mut cur, &mut out, bold, italic); italic = !italic; i += 1; continue; }
            _ => {}
        }
        cur.push(c[i]);
        i += 1;
    }
    flush(&mut cur, &mut out, bold, italic);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str, bold: bool, italic: bool) -> Span { Span::Text { text: s.into(), bold, italic } }

    #[test]
    fn blocks() {
        let md = "# Title\n\nOne\ntwo.\n\n- a\n  more\n- b\n\n1. x\n2. y\n\n| A | B |\n| --- | --- |\n| 1 | `a|b` |\n| | 2 |\n\n```\nlet x;\n```\n## Where it's stored\n";
        assert_eq!(parse(md), vec![
            Block::Heading(1, "Title".into(), "title".into()),
            Block::Para("One two.".into()),
            Block::List(false, vec!["a more".into(), "b".into()]),
            Block::List(true, vec!["x".into(), "y".into()]),
            Block::Table(vec!["A".into(), "B".into()], vec![vec!["1".into(), "`a|b`".into()], vec!["".into(), "2".into()]]),
            Block::Code("let x;".into()),
            Block::Heading(2, "Where it's stored".into(), "where-its-stored".into()),
        ]);
    }

    #[test]
    fn inline() {
        assert_eq!(spans("a **b** *c* `d` [e](f.md#g) h"), vec![
            t("a ", false, false), t("b", true, false), t(" ", false, false), t("c", false, true), t(" ", false, false),
            Span::Code("d".into()), t(" ", false, false), Span::Link { text: "e".into(), target: "f.md#g".into() }, t(" h", false, false),
        ]);
        assert_eq!(spans("**Mode** *(smart)*"), vec![t("Mode", true, false), t(" ", false, false), t("(smart)", false, true)]);
        assert_eq!(spans("2 * 3 [x"), vec![t("2 * 3 [x", false, false)]);
    }

    #[test]
    fn anchors() {
        assert_eq!(anchor("Keys and hotkeys"), "keys-and-hotkeys");
        assert_eq!(anchor("Где это хранится"), "где-это-хранится");
        assert_eq!(anchor("Sync with the phone"), "sync-with-the-phone");
    }

    #[test]
    fn real_guides_parse() {
        // every link in the guides points at a guide and a heading that exist
        let docs = [("customization.md", include_str!("../../docs/customization.md")), ("customization.ru.md", include_str!("../../docs/customization.ru.md")),
                    ("shuffle.md", include_str!("../../docs/shuffle.md")), ("shuffle.ru.md", include_str!("../../docs/shuffle.ru.md")),
                    ("addons.md", include_str!("../../docs/addons.md")),
                    ("listen-together.md", include_str!("../../docs/listen-together.md")), ("listen-together.ru.md", include_str!("../../docs/listen-together.ru.md"))];
        let anchors = |md: &str| -> Vec<String> { parse(md).iter().filter_map(|b| if let Block::Heading(_, _, a) = b { Some(a.clone()) } else { None }).collect() };
        for (name, md) in docs {
            let blocks = parse(md);
            let mut texts: Vec<String> = Vec::new();
            for b in &blocks {
                match b {
                    Block::Para(s) => texts.push(s.clone()),
                    Block::List(_, v) => texts.extend(v.iter().cloned()),
                    Block::Table(h, r) => { texts.extend(h.iter().cloned()); for row in r { texts.extend(row.iter().cloned()); } }
                    _ => {}
                }
            }
            for s in texts.iter().flat_map(|t| spans(t)) {
                let Span::Link { target, .. } = s else { continue };
                if target.starts_with("http") { continue; }
                let (file, a) = target.split_once('#').unwrap_or((&target, ""));
                let file = if file.is_empty() { name } else { file };
                let doc = docs.iter().find(|d| d.0 == file).unwrap_or_else(|| panic!("{name}: link to an unknown guide {target}"));
                if !a.is_empty() { assert!(anchors(doc.1).contains(&a.to_string()), "{name}: no heading for {target}"); }
            }
            assert!(blocks.iter().any(|b| matches!(b, Block::Table(..)) || matches!(b, Block::Code(_))), "{name}");
        }
    }
}

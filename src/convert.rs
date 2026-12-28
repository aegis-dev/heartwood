//! Turns web pages, Word files and spreadsheets into Markdown, so that Claude reads the content without the markup.

use crate::dates;
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom};
use roxmltree::Document;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use url::Url;
use zip::ZipArchive;

/// A small file can hold a text that fills the memory
const LARGEST_TEXT: u64 = 200 << 20;

// ---------- web pages ----------

/// The text of a web page, with its headings, lists, tables, links and pictures
pub fn page(html: &str, base: Option<&Url>) -> String {
    let dom = html5ever::parse_document(RcDom::default(), Default::default()).one(html);
    let mut page = Page { base, texts: vec![String::new()], ..Default::default() };
    // not by recursion: a page can be nested deeper than the stack
    let mut open: Vec<(Handle, bool)> = vec![(dom.document.clone(), false)];
    while let Some((node, seen)) = open.pop() {
        if seen {
            page.leave(&node);
        } else if page.enter(&node) {
            open.push((node.clone(), true));
            open.extend(node.children.borrow().iter().rev().map(|child| (child.clone(), false)));
        }
    }
    let text = page.texts.concat();
    let lines = text.trim().lines().map(str::trim_end).filter(|line| !line.is_empty() && !only_mark(line));
    lines.collect::<Vec<_>>().join("\n")
}

/// "- " or "## " with nothing behind it yet
fn only_mark(line: &str) -> bool {
    let mark = line.trim();
    mark == "-" || !mark.is_empty() && mark.chars().all(|c| c == '#')
}

#[derive(Default)]
struct Page<'a> {
    base: Option<&'a Url>,
    /// What is written, and above it what goes into a link or a cell that is still open
    texts: Vec<String>,
    /// The cells of each row that is still open
    rows: Vec<Vec<String>>,
    /// How many rows each open table has so far
    tables: Vec<usize>,
    lists: usize,
    links: usize,
    kept_lines: usize,
}

fn tag(node: &Node) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn attribute(node: &Node, key: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else { return None };
    attrs.borrow().iter().find(|a| &*a.name.local == key).map(|a| a.value.to_string())
}

/// On one line
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Page<'_> {
    fn text(&mut self) -> &mut String {
        self.texts.last_mut().expect("the first is never closed")
    }

    fn new_line(&mut self) {
        let text = self.text();
        let line = text.rsplit('\n').next().unwrap_or_default();
        if !line.trim().is_empty() && !only_mark(line) {
            text.push('\n');
        }
    }

    fn write(&mut self, new: &str) {
        if self.kept_lines > 0 {
            return self.text().push_str(new);
        }
        let text = self.text();
        if new.starts_with(char::is_whitespace) && !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
        text.push_str(&flat(new));
        if new.ends_with(char::is_whitespace) && !text.is_empty() && !text.ends_with(char::is_whitespace) {
            text.push(' ');
        }
    }

    fn full(&self, address: Option<String>) -> Option<Url> {
        let address = address?;
        let url = self.base.and_then(|base| base.join(address.trim()).ok()).or_else(|| Url::parse(address.trim()).ok());
        url.filter(|url| matches!(url.scheme(), "http" | "https"))
    }

    /// Whether what is inside the node is wanted
    fn enter(&mut self, node: &Node) -> bool {
        if let NodeData::Text { contents } = &node.data {
            self.write(&contents.borrow());
            return false;
        }
        match tag(node) {
            "script" | "style" | "noscript" | "svg" | "template" => return false,
            "br" => self.text().push('\n'),
            "p" | "div" | "section" | "article" | "header" | "footer" | "title" | "option" | "dt" | "dd" | "form"
            | "blockquote" | "hr" | "caption" | "nav" | "main" | "figure" | "figcaption" => self.new_line(),
            heading @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                self.new_line();
                if self.links == 0 {
                    let mark = "#".repeat(heading[1..].parse().unwrap_or(1)) + " ";
                    self.text().push_str(&mark);
                }
            }
            "ul" | "ol" => {
                self.new_line();
                self.lists += 1;
            }
            "li" => {
                self.new_line();
                let text = self.text();
                text.truncate(text.rfind('\n').map_or(0, |end| end + 1)); // the mark of an empty one
                if self.links == 0 {
                    let mark = "  ".repeat(self.lists.clamp(1, 9) - 1) + "- ";
                    self.text().push_str(&mark);
                }
            }
            "pre" => {
                self.new_line();
                self.kept_lines += 1;
            }
            "table" => {
                self.new_line();
                self.tables.push(0);
            }
            "tr" => self.rows.push(Vec::new()),
            "td" | "th" => self.texts.push(String::new()),
            "a" => {
                self.links += 1;
                self.texts.push(String::new());
            }
            "img" => {
                if let Some(url) = self.full(attribute(node, "src")) {
                    let about = flat(&attribute(node, "alt").unwrap_or_default());
                    let about = if about.is_empty() { "picture" } else { &about };
                    self.write(&format!(" ![{about}]({url}) "));
                }
            }
            "iframe" | "embed" => {
                if let Some(url) = self.full(attribute(node, "src")) {
                    // the viewer of an archive is told where the list of its scans is
                    let list = url.query_pairs().find(|(key, _)| key == "manifest").map(|(_, list)| list.into_owned());
                    match list.and_then(|list| url.join(&list).ok()) {
                        Some(list) => {
                            self.write(&format!(" [scanned book, open it with `part` for each page]({list}) "));
                        }
                        None => self.write(&format!(" [shown inside the page]({url}) ")),
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn leave(&mut self, node: &Node) {
        match tag(node) {
            "p" | "div" | "section" | "article" | "header" | "footer" | "title" | "option" | "dt" | "dd" | "form"
            | "blockquote" | "caption" | "nav" | "main" | "figure" | "figcaption" | "h1" | "h2" | "h3" | "h4"
            | "h5" | "h6" | "li" => self.new_line(),
            "ul" | "ol" => {
                self.lists -= 1;
                self.new_line();
            }
            "pre" => {
                self.kept_lines -= 1;
                self.new_line();
            }
            "table" => {
                self.tables.pop();
                self.new_line();
            }
            "a" => {
                self.links -= 1;
                let inside = self.texts.pop().unwrap_or_default();
                let label = flat(&inside);
                let space = |found: bool| if found { " " } else { "" };
                let (before, after) = (
                    inside.starts_with(char::is_whitespace),
                    inside.ends_with(char::is_whitespace) && !label.is_empty(),
                );
                let label = match self.full(attribute(node, "href")) {
                    Some(url) if !label.is_empty() => format!("[{label}]({url})"),
                    _ => label,
                };
                self.write(&format!("{}{label}{}", space(before), space(after)));
            }
            "td" | "th" => {
                let cell = self.texts.pop().unwrap_or_default();
                if let Some(row) = self.rows.last_mut() {
                    row.push(cell);
                }
            }
            "tr" => {
                let cells = self.rows.pop().unwrap_or_default();
                self.new_line();
                // old pages use tables to place whole parts of the page
                if cells.len() < 2 || cells.iter().any(|cell| cell.trim().lines().count() > 6) {
                    for cell in cells {
                        self.new_line();
                        self.text().push_str(cell.trim());
                    }
                } else if cells.iter().any(|cell| !cell.trim().is_empty()) {
                    let first = self.tables.last_mut().is_some_and(|rows| std::mem::replace(rows, *rows + 1) == 0);
                    let row = row(cells.iter().map(|cell| flat(cell)), first);
                    self.text().push_str(&row);
                }
                self.new_line();
            }
            _ => {}
        }
    }
}

/// "| a | b |", and a line below the first row that makes it a table
fn row(cells: impl ExactSizeIterator<Item = String>, first: bool) -> String {
    let line = if first { "\n|".to_string() + &" --- |".repeat(cells.len()) } else { String::new() };
    format!("| {} |{line}", cells.collect::<Vec<_>>().join(" | "))
}

// ---------- Word, Excel and OpenDocument ----------

/// How these files begin, being zip archives
pub const ARCHIVE: &[u8] = b"PK\x03\x04";
/// How the files of Word and Excel before 2007 begin
const OLD: &[u8] = b"\xd0\xcf\x11\xe0";

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// A text document or a spreadsheet as Markdown. None if it is another kind of file.
pub fn office(bytes: &[u8]) -> Option<Result<String, String>> {
    if bytes.starts_with(OLD) {
        return Some(Err(
            "This is a file of an old Word or Excel. Ask the user to save it as .docx, .xlsx or PDF.".into()
        ));
    }
    let mut zip = bytes.starts_with(ARCHIVE).then(|| ZipArchive::new(Cursor::new(bytes)).ok())??;
    let has = |name: &str| zip.index_for_name(name).is_some();
    let read = if has("word/document.xml") {
        word
    } else if has("xl/workbook.xml") {
        excel
    } else if has("content.xml") {
        open_document
    } else {
        return None;
    };
    Some(read(&mut zip))
}

fn entry(zip: &mut Archive, name: &str) -> Result<String, String> {
    let failed = |e: &dyn std::fmt::Display| format!("This file is damaged: {e}");
    let mut text = Vec::new();
    zip.by_name(name).map_err(|e| failed(&e))?.take(LARGEST_TEXT + 1).read_to_end(&mut text).map_err(|e| failed(&e))?;
    if text.len() as u64 > LARGEST_TEXT {
        return Err("The text in this file is too large.".into());
    }
    String::from_utf8(text).map_err(|e| failed(&e))
}

fn xml(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|e| format!("This file is damaged: {e}"))
}

type Element<'a, 'b> = roxmltree::Node<'a, 'b>;

/// By its name without the namespace
fn value<'a>(node: Element<'a, '_>, key: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == key).map(|a| a.value())
}

fn is(node: Element, names: &[&str]) -> bool {
    node.is_element() && names.contains(&node.tag_name().name())
}

fn inside(node: Element, names: &[&str]) -> bool {
    node.ancestors().skip(1).any(|above| is(above, names))
}

fn child<'a, 'b>(node: Element<'a, 'b>, name: &str) -> Option<Element<'a, 'b>> {
    node.children().find(|child| is(*child, &[name]))
}

const PARAGRAPH: [&str; 2] = ["p", "h"];
const TABLE: [&str; 2] = ["tbl", "table"];
const NOTES: [&str; 3] = ["note", "footnote", "endnote"];

fn word(zip: &mut Archive) -> Result<String, String> {
    // the styles of headings have other ids in each language, but the same names
    let styles = entry(zip, "word/styles.xml").unwrap_or_default();
    let styles = xml(&styles).ok();
    let styles = styles.iter().flat_map(|doc| doc.descendants()).filter(|node| is(*node, &["style"]));
    let levels: HashMap<&str, usize> = styles
        .filter_map(|style| {
            let name = value(child(style, "name")?, "val")?.to_lowercase();
            let level = if name == "title" { 1 } else { name.strip_prefix("heading ")?.parse().ok()? };
            Some((value(style, "styleId")?, level))
        })
        .collect();
    let mark = |paragraph: Element| {
        let about = child(paragraph, "pPr")?;
        let style = child(about, "pStyle").and_then(|style| value(style, "val"));
        let heading = style.and_then(|style| levels.get(style)).map(|level| "#".repeat((*level).clamp(1, 6)) + " ");
        heading.or_else(|| child(about, "numPr").map(|_| "- ".into()))
    };
    let mut text = blocks(xml(&entry(zip, "word/document.xml")?)?.root(), &mark);
    for (file, sign) in [("word/footnotes.xml", ""), ("word/endnotes.xml", "e")] {
        let Ok(notes) = entry(zip, file) else { continue };
        for note in xml(&notes)?.descendants().filter(|node| is(*node, &["footnote", "endnote"])) {
            let words = flat(&blocks(note, &|_| None));
            if let (Some(id), false) = (value(note, "id"), words.is_empty()) {
                text += &format!("\n[^{sign}{id}]: {words}");
            }
        }
    }
    let pictures = zip.file_names().flatten().filter(|name| name.starts_with("word/media/")).count();
    Ok(text + &unseen(pictures))
}

fn unseen(pictures: usize) -> String {
    match pictures {
        0 => String::new(),
        _ => format!(
            "\n\n(There are also {pictures} pictures in this file, which can't be shown here. If they matter, ask \
                      the user to save the file as PDF and attach that.)"
        ),
    }
}

fn open_document(zip: &mut Archive) -> Result<String, String> {
    let mark = |paragraph: Element| {
        let level = || value(paragraph, "outline-level").and_then(|level| level.parse().ok()).unwrap_or(1);
        if is(paragraph, &["h"]) {
            return Some("#".repeat(level().clamp(1, 6)) + " ");
        }
        paragraph.parent().filter(|above| is(*above, &["list-item"])).map(|_| "- ".into())
    };
    let content = entry(zip, "content.xml")?;
    let content = xml(&content)?;
    let mut text = blocks(content.root(), &mark);
    for note in content.descendants().filter(|node| is(*node, &["note"])) {
        let words = child(note, "note-body").map(|body| flat(&blocks(body, &|_| None))).unwrap_or_default();
        text += &format!("\n[^{}]: {words}", note_number(note));
    }
    let pictures = zip.file_names().flatten().filter(|name| name.starts_with("Pictures/")).count();
    Ok(text + &unseen(pictures))
}

fn note_number(note: Element) -> String {
    child(note, "note-citation").and_then(|number| number.text()).unwrap_or("*").to_string()
}

/// The paragraphs and tables in a part of a document. `mark` says what a paragraph begins with.
fn blocks(root: Element, mark: &dyn Fn(Element) -> Option<String>) -> String {
    let mut out: Vec<String> = Vec::new();
    // text boxes stand twice in Word files, and a note stands inside the paragraph that it explains
    let elsewhere = |node: Element| {
        node.ancestors()
            .skip(1)
            .take_while(|above| *above != root)
            .any(|above| is(above, &PARAGRAPH) || is(above, &TABLE) || is(above, &["Fallback", "tracked-changes"]))
    };
    for node in root.descendants().filter(|node| !elsewhere(*node)) {
        if is(node, &PARAGRAPH) {
            let text = words(node);
            if !text.trim().is_empty() {
                out.push(mark(node).unwrap_or_default() + text.trim());
            }
        } else if is(node, &TABLE) {
            if let Some(name) = value(node, "name").filter(|_| node.parent().is_some_and(|p| is(p, &["spreadsheet"]))) {
                out.push(format!("## {name}"));
            }
            let mut first = true;
            for line in node.descendants().filter(|line| is(*line, &["tr", "table-row"])) {
                let cells = line.children().filter(|cell| is(*cell, &["tc", "table-cell", "covered-table-cell"]));
                let mut cells: Vec<String> = cells
                    .flat_map(|cell| {
                        let inside = cell.descendants().filter(|p| is(*p, &PARAGRAPH)).map(words);
                        let text = flat(&inside.collect::<Vec<_>>().join(" "));
                        // empty ones are repeated to the edge of the sheet
                        let times = value(cell, "number-columns-repeated").and_then(|n| n.parse().ok()).unwrap_or(1);
                        std::iter::repeat_n(text, usize::clamp(times, 1, 50))
                    })
                    .collect();
                cells.truncate(cells.iter().rposition(|cell| !cell.is_empty()).map_or(0, |last| last + 1));
                if !cells.is_empty() {
                    out.push(row(cells.into_iter(), std::mem::take(&mut first)));
                }
            }
        }
    }
    out.join("\n")
}

/// What a paragraph says, without what was deleted in it
fn words(paragraph: Element) -> String {
    let mut out = String::new();
    let own = |node: &Element| {
        !node
            .ancestors()
            .skip(1)
            .take_while(|above| *above != paragraph)
            .any(|above| is(above, &NOTES) || is(above, &["Fallback", "annotation"]))
    };
    for node in paragraph.descendants().skip(1).filter(own) {
        let above = node.parent().map(|above| above.tag_name());
        if let Some(text) = node.text().filter(|_| node.is_text()) {
            let open = above.is_some_and(|above| above.namespace().is_some_and(|name| name.starts_with("urn:oasis")));
            if open || above.is_some_and(|above| above.name() == "t") {
                out += text;
            }
            continue;
        }
        match node.tag_name().name() {
            "tab" if above.is_none_or(|above| above.name() != "tabs") => out.push(' '),
            "s" => out.push(' '),
            "br" | "cr" | "line-break" => out.push('\n'),
            "note" => out += &format!("[^{}]", note_number(node)),
            "footnoteReference" => out += &format!("[^{}]", value(node, "id").unwrap_or("*")),
            "endnoteReference" => out += &format!("[^e{}]", value(node, "id").unwrap_or("*")),
            _ => {}
        }
    }
    out
}

fn excel(zip: &mut Archive) -> Result<String, String> {
    let shared = entry(zip, "xl/sharedStrings.xml").unwrap_or_else(|_| "<sst/>".into());
    let shared = xml(&shared)?;
    let text = |node: Element| -> String {
        let texts = node.descendants().filter(|t| is(*t, &["t"]) && !inside(*t, &["rPh"]));
        flat(&texts.filter_map(|t| t.text()).collect::<String>())
    };
    let shared: Vec<String> = shared.descendants().filter(|node| is(*node, &["si"])).map(text).collect();
    let styles = entry(zip, "xl/styles.xml").unwrap_or_else(|_| "<x/>".into());
    let dated = dated(&xml(&styles)?);
    let book = entry(zip, "xl/workbook.xml")?;
    let book = xml(&book)?;
    // Excel counts the days from the end of 1899, or from 1904 in files from old Macs
    let mac = book.descendants().find_map(|node| value(node, "date1904")).is_some_and(|v| v == "1" || v == "true");
    let start = if mac { -24107 } else { -25569 };
    let links = entry(zip, "xl/_rels/workbook.xml.rels")?;
    let links = xml(&links)?;
    let mut out = Vec::new();
    for sheet in book.descendants().filter(|node| is(*node, &["sheet"])) {
        let id = value(sheet, "id");
        let link = links.descendants().find(|link| id.is_some() && link.attribute("Id") == id);
        let Some(file) = link.and_then(|link| link.attribute("Target")) else { continue };
        let file = file.strip_prefix('/').map_or_else(|| format!("xl/{file}"), String::from);
        let Ok(content) = entry(zip, &file) else { continue }; // a sheet can be only a chart
        out.push(format!("## {}", value(sheet, "name").unwrap_or_default()));
        let mut first = true;
        for line in xml(&content)?.descendants().filter(|node| is(*node, &["row"])) {
            let mut cells: Vec<String> = Vec::new();
            for cell in line.children().filter(|node| is(*node, &["c"])) {
                // empty cells are left out
                let place = value(cell, "r").map_or(cells.len(), column);
                if place < 1000 {
                    cells.resize(place.max(cells.len()), String::new());
                }
                let number = || child(cell, "v").and_then(|v| v.text()).unwrap_or_default();
                let style = value(cell, "s").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                cells.push(match value(cell, "t") {
                    Some("s") => number().parse().ok().and_then(|i: usize| shared.get(i)).cloned().unwrap_or_default(),
                    Some("inlineStr") => text(cell),
                    None | Some("n") if dated.get(style) == Some(&true) => match number().parse::<f64>() {
                        Ok(days) => dates::iso(days as i64 + start),
                        Err(_) => String::new(),
                    },
                    _ => flat(number()),
                });
            }
            if cells.iter().any(|cell| !cell.is_empty()) {
                out.push(row(cells.into_iter(), std::mem::take(&mut first)));
            }
        }
    }
    Ok(out.join("\n"))
}

/// "C12" -> 2
fn column(place: &str) -> usize {
    let letters = place.bytes().take_while(u8::is_ascii_uppercase).take(4);
    letters.fold(0, |all, letter| all * 26 + usize::from(letter - b'A') + 1).saturating_sub(1)
}

/// Which styles of cells show their number as a date
fn dated(styles: &Document) -> Vec<bool> {
    let own: HashMap<&str, &str> = styles
        .descendants()
        .filter(|node| is(*node, &["numFmt"]))
        .filter_map(|format| Some((format.attribute("numFmtId")?, format.attribute("formatCode")?)))
        .collect();
    let formats = styles.descendants().filter(|node| is(*node, &["xf"]) && inside(*node, &["cellXfs"]));
    let dated = formats.map(|format| {
        let id = format.attribute("numFmtId").unwrap_or_default();
        // colours and quoted words can have the same letters
        let code = own.get(id).map(|code| code.split(['"', '[', ']']).step_by(2).collect::<String>().to_lowercase());
        code.map_or(matches!(id.parse(), Ok(14..=17 | 22)), |code| code.contains('y') || code.contains('d'))
    });
    dated.collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    pub fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn web_pages() {
        let html = "<head><title>Births</title><style>p {}</style></head><script>var a = '<p>';</script>\n<table><tr>\
                    <td>Jonas&nbsp;P.</td><td><a class=x href='/s?a=1&amp;b=2'><b>Page</b> 3</a></td></tr></table>\
                    <img alt='' src=\"scan 1.jpg\"><a href='javascript:x()'>no</a> &#352;ilal&#x117; &unknown;";
        let base = Url::parse("https://example.org/book/").unwrap();
        assert_eq!(
            page(html, Some(&base)),
            "Births\n| Jonas P. | [Page 3](https://example.org/s?a=1&b=2) |\n| --- | --- |\n\
             ![picture](https://example.org/book/scan%201.jpg) no Šilalė &unknown;"
        );
        let html = "<h2>Hull <i>1926</i></h2><ul><li><p>one</p><ul><li>two</li></ul></li><li></li><li><a href=/x>\
                    <h3>three</h3></a></li></ul><p>a<b>b</b> c,<a href=/y> d</a>.<br>e</p><pre>x  1\ny  2</pre>";
        assert_eq!(
            page(html, Some(&base)),
            "## Hull 1926\n- one\n  - two\n- [three](https://example.org/x)\nab c, [d](https://example.org/y).\ne\nx  1\ny  2"
        );
        // a table that only places the parts of the page
        let html =
            "<table><tr><td>Menu</td></tr><tr><td><table><tr><th>Name<th>Born<tr><td>Ann|<td>1901</table></table>";
        assert_eq!(page(html, None), "Menu\n| Name | Born |\n| --- | --- |\n| Ann| | 1901 |");
        let deep = "<div>".repeat(5_000) + "end";
        assert_eq!(page(&deep, None), "end");
    }

    #[test]
    fn word_files() {
        let paragraph =
            |about: &str, text: &str| format!("<w:p><w:pPr>{about}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>");
        let body = [
            paragraph("<w:pStyle w:val='Antrat1'/>", "Family"),
            "<w:p><w:pPr><w:tabs><w:tab/></w:tabs></w:pPr><w:r><w:t>Ann</w:t><w:tab/><w:t>Reed</w:t></w:r><w:del><w:r>\
             <w:delText>no</w:delText></w:r></w:del><w:r><w:footnoteReference w:id='2'/></w:r></w:p>"
                .into(),
            paragraph("<w:numPr/>", "one"),
            format!(
                "<w:tbl><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl>",
                paragraph("", "a"),
                paragraph("", "b")
            ),
        ];
        let head = "xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'";
        let bytes = archive(&[
            ("word/document.xml", &format!("<w:document {head}><w:body>{}</w:body></w:document>", body.concat())),
            (
                "word/styles.xml",
                &format!(
                    "<w:styles {head}><w:style w:styleId='Antrat1'><w:name w:val='heading 1'/></w:style></w:styles>"
                ),
            ),
            (
                "word/footnotes.xml",
                &format!(
                    "<w:footnotes {head}><w:footnote w:id='2'>{}</w:footnote></w:footnotes>",
                    paragraph("", "Hull, p. 3")
                ),
            ),
            ("word/media/image1.jpeg", ""),
        ]);
        let text = office(&bytes).unwrap().unwrap();
        assert!(
            text.starts_with(
                "# Family\nAnn Reed[^2]\n- one\n| a | b |\n| --- | --- |\n[^2]: Hull, p. 3\n\n(There are also 1"
            ),
            "{text}"
        );
        assert!(office(OLD).unwrap().unwrap_err().contains("old Word"));
        assert!(office(&bytes[..bytes.len() / 2]).is_none());
        assert!(office(&archive(&[("word/document.xml", "<w")])).unwrap().is_err());
        assert!(office(&archive(&[("a.txt", "")])).is_none());
    }

    #[test]
    fn open_documents() {
        let head = "xmlns:text='urn:oasis:names:tc:opendocument:xmlns:text:1.0' xmlns:table='urn:oasis:names:tc:opendocument:xmlns:table:1.0'";
        let body = "<text:h text:outline-level='2'>Family</text:h><text:p>Ann<text:s/><text:span>Reed</text:span><text:note>\
                    <text:note-citation>1</text:note-citation><text:note-body><text:p>Hull</text:p></text:note-body></text:note>, born</text:p>\
                    <spreadsheet><table:table table:name='People'><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell>\
                    <table:table-cell table:number-columns-repeated='2'/><table:table-cell><text:p>b</text:p></table:table-cell>\
                    <table:table-cell table:number-columns-repeated='16000'/></table:table-row></table:table></spreadsheet>";
        let bytes = archive(&[("content.xml", &format!("<x {head}>{body}</x>"))]);
        assert_eq!(
            office(&bytes).unwrap().unwrap(),
            "## Family\nAnn Reed[^1], born\n## People\n| a |  |  | b |\n| --- | --- | --- | --- |\n[^1]: Hull"
        );
    }

    #[test]
    fn excel_files() {
        let bytes = archive(&[
            ("xl/workbook.xml", "<workbook xmlns:r='r'><sheets><sheet name='Births' r:id='rId7'/></sheets></workbook>"),
            ("xl/_rels/workbook.xml.rels", "<x><Relationship Id='rId7' Target='worksheets/sheet1.xml'/></x>"),
            ("xl/sharedStrings.xml", "<sst><si><t>Name</t></si><si><r><t>Ann </t></r><r><t>Reed</t></r></si></sst>"),
            (
                "xl/styles.xml",
                "<x><numFmts><numFmt numFmtId='164' formatCode='[Red]0'/><numFmt numFmtId='165' formatCode='dd\\.mm\\.yyyy'/></numFmts>\
                <cellXfs><xf numFmtId='0'/><xf numFmtId='164'/><xf numFmtId='165'/></cellXfs></x>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                "<x><row><c r='A1' t='s'><v>0</v></c><c r='C1' t='inlineStr'><is><t>Born</t></is></c></row>\
                <row/><row><c r='A3' t='s'><v>1</v></c><c r='B3' s='1'><v>12</v></c><c r='C3' s='2'><v>9620</v></c></row></x>",
            ),
        ]);
        assert_eq!(
            office(&bytes).unwrap().unwrap(),
            "## Births\n| Name |  | Born |\n| --- | --- | --- |\n| Ann Reed | 12 | 1926-05-03 |"
        );
        assert_eq!((column("A1"), column("AB12")), (0, 27));
    }
}

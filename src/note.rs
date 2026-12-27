//! Prepares the Markdown text of a file for display: what Obsidian adds to Markdown is put in standard terms.

use regex::Regex;
use std::sync::LazyLock;

/// `[[Name|shown]]`, or a picture if it starts with an exclamation mark
static WIKI_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(!?)\[\[([^\[\]|<>\n]+)(?:\|([^\[\]\n]*))?\]\]").unwrap());

pub fn standard(markdown: &str) -> String {
    let text = WIKI_LINK.replace_all(markdown, |link: &regex::Captures| {
        let shown = link.get(3).map_or(&link[2], |shown| shown.as_str());
        format!("{}[{shown}](<{}>)", &link[1], &link[2])
    });
    text.replace('\n', "  \n") // a line break in the file is one on the screen
}

#[test]
fn wiki_links_and_line_breaks() {
    assert_eq!(
        standard("See [[Vera Holt]]\nand [[people/Ada Lin|Ada]]."),
        "See [Vera Holt](<Vera Holt>)  \nand [Ada](<people/Ada Lin>)."
    );
    assert_eq!(standard("![[media/a b.jpg|300]] [x](y) [[]]"), "![300](<media/a b.jpg>) [x](y) [[]]");
}

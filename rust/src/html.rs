//! The scraped result pages: DuckDuckGo lite, DuckDuckGo html, Bing.
//!
//! Each is one DOM pass with a selector per field. With a real HTML5 parser a selector says what
//! a hand-written token stream would and says it in one line, which is the point of paying for the
//! dependency. The pairing rule: a snippet belongs to the last title seen, and a row without both
//! a title and a url is dropped.

use scraper::{ElementRef, Html, Selector};

use crate::net::append_text;
use crate::row::Row;

/// Text of an element, with inline fragments joined the way a reader sees them.
///
/// Every text node is squeezed on its own and then folded with [`append_text`], which is what
/// keeps `Some <b>snippet</b>.` from becoming `Some snippet .` and `Snippet <b>text</b> here.`
/// from becoming a double space.
pub fn text_of(el: ElementRef<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    collect_parts(el, &mut parts);
    let mut out = String::new();
    for p in parts {
        out = append_text(out.trim_end(), &p);
    }
    out.trim().to_string()
}

fn skipped(name: &str) -> bool {
    matches!(name, "script" | "style" | "noscript" | "template")
}

fn collect_parts(el: ElementRef<'_>, parts: &mut Vec<String>) {
    for child in el.children() {
        if let Some(t) = child.value().as_text() {
            let squeezed = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if !squeezed.is_empty() {
                parts.push(squeezed);
            }
        } else if let Some(e) = ElementRef::wrap(child) {
            if skipped(e.value().name()) {
                continue;
            }
            collect_parts(e, parts);
        }
    }
}

fn sel(css: &str) -> Selector {
    Selector::parse(css).expect("static selector")
}

/// Text of a page as a reader sees it, one block per line.
///
/// This is the reader the second stage works on: a result snippet is what an engine chose to show,
/// while the page behind it carries the sentence that answers. Scripts, styles and the site
/// furniture around the content (a nav, a header, a footer, an aside, a form, a button) are not
/// text a reader came for, so they are skipped rather than scored. Block tags end a line, which is
/// what keeps `The tower is 330 metres tall.` and `It was finished in 1889.` from arriving as one
/// mashed sentence with no boundary between them.
///
/// The content container is preferred in the order `<article>`, `<main>`, `<body>`, the document
/// root: a page that marks its content once is read once, and a page that marks nothing is still
/// read whole. A container is only trusted when it carries more than 120 characters, because
/// an empty `<article>` wrapper on a doorway page is not the page's content.
pub fn extract_text(html_body: &str) -> String {
    let doc = Html::parse_document(html_body);
    for css in ["article", "main"] {
        let s = sel(css);
        for el in doc.select(&s) {
            let text = block_text(el);
            if text.chars().count() > MIN_CONTENT_CHARS {
                return text;
            }
        }
    }
    let body = sel("body");
    if let Some(el) = doc.select(&body).next() {
        let text = block_text(el);
        if !text.is_empty() {
            return text;
        }
    }
    block_text(doc.root_element())
}

/// A content container is trusted only above this many characters.
const MIN_CONTENT_CHARS: usize = 120;

/// Tags whose text is never content: code the browser runs, styling, site furniture, and the
/// controls a reader clicks rather than reads. `title` and `head` are here so the document-root
/// fallback does not answer with the page's own tab label.
fn non_content(name: &str) -> bool {
    matches!(
        name,
        "script"
            | "style"
            | "noscript"
            | "nav"
            | "header"
            | "footer"
            | "aside"
            | "svg"
            | "form"
            | "button"
            | "template"
            | "title"
            | "head"
    )
}

/// Tags that end a line of text, so two paragraphs never read as one sentence.
fn block_boundary(name: &str) -> bool {
    matches!(
        name,
        "p" | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "tr"
            | "div"
            | "section"
            | "blockquote"
            | "pre"
    )
}

/// Elements whose class or id identifies page furniture (edit links, citations, maintenance
/// banners, navboxes, tables of contents, coordinates, breadcrumbs) rather than article text.
fn chrome_attr(el: ElementRef<'_>) -> bool {
    let val = el.value();
    if let Some(id) = val.attr("id") {
        let low = id.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "coordinates" | "toc" | "catlinks" | "siteSub" | "sitesub" | "jump-to-nav" | "mw-navigation"
        ) {
            return true;
        }
    }
    if let Some(class) = val.attr("class") {
        for tok in class.split_whitespace() {
            let low = tok.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "navbox"
                    | "ambox"
                    | "tmbox"
                    | "ombox"
                    | "cmbox"
                    | "toc"
                    | "mw-editsection"
                    | "reference"
                    | "references"
                    | "reflist"
                    | "infobox-caption"
                    | "catlinks"
                    | "printfooter"
                    | "mw-jump-link"
                    | "hatnote"
                    | "shortdescription"
                    | "noprint"
                    | "breadcrumb"
                    | "breadcrumbs"
                    | "vector-header"
                    | "vector-sidebar"
                    | "vector-toc"
                    | "vector-page-toolbar"
                    | "vector-column-start"
                    | "vector-column-end"
                    | "vector-dropdown"
                    | "vector-sitenotice-container"
            ) || low.starts_with("ambox-")
                || low.starts_with("navbox-")
            {
                return true;
            }
        }
    }
    false
}

/// The text of one element, block boundaries kept as newlines.
fn block_text(el: ElementRef<'_>) -> String {
    let mut raw = String::new();
    walk_text(el, &mut raw);
    collapse_lines(&raw)
}

fn walk_text(el: ElementRef<'_>, out: &mut String) {
    for child in el.children() {
        if let Some(t) = child.value().as_text() {
            push_word(out, t);
            continue;
        }
        let Some(e) = ElementRef::wrap(child) else {
            continue;
        };
        let name = e.value().name();
        if non_content(name) || chrome_attr(e) {
            continue;
        }
        let block = block_boundary(name);
        if block {
            end_line(out);
        }
        walk_text(e, out);
        if block {
            end_line(out);
        }
    }
}

/// One text node, squeezed, separated from what came before it by one space unless it opens with
/// closing/trailing punctuation (`<em>45</em>%` stays `45%`, not `45 %`).
fn push_word(out: &mut String, raw: &str) {
    let squeezed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if squeezed.is_empty() {
        return;
    }
    let starts_punct = matches!(
        squeezed.chars().next(),
        Some(',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '%')
    );
    if !starts_punct {
        if let Some(last) = out.chars().last() {
            if last != '\n' && last != ' ' {
                out.push(' ');
            }
        }
    }
    out.push_str(&squeezed);
}

fn end_line(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// Trim every line, drop the empty ones, and fold each kept line's inner whitespace.
fn collapse_lines(raw: &str) -> String {
    let lines: Vec<String> = raw
        .split('\n')
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// All elements matching `css`, in document order.
fn all<'a>(doc: &'a Html, css: &str) -> Vec<ElementRef<'a>> {
    let s = sel(css);
    doc.select(&s).collect()
}

fn finish(mut rows: Vec<Row>) -> Vec<Row> {
    for r in &mut rows {
        r.title = r.title.trim().to_string();
        r.snippet = r.snippet.trim().to_string();
        r.url = r.url.trim().to_string();
    }
    rows.retain(|r| !r.title.is_empty() && !r.url.is_empty());
    rows
}

/// `lite.duckduckgo.com/lite/`: a table, one `a.result-link` per row, one `td.result-snippet`.
pub fn parse_ddg_lite(page: &str) -> Vec<Row> {
    let doc = Html::parse_document(page);
    let titles = all(&doc, "a.result-link");
    let snippets = all(&doc, "td.result-snippet");
    let mut rows = Vec::new();
    for (i, a) in titles.iter().enumerate() {
        let mut row = Row::raw(
            &text_of(*a),
            &crate::net::unwrap_url(a.value().attr("href").unwrap_or("")),
            "",
        );
        if let Some(s) = snippets.get(i) {
            row.snippet = text_of(*s);
        }
        rows.push(row);
    }
    finish(rows)
}

/// `html.duckduckgo.com/html/`: each result is a container with its own title anchor and its
/// own snippet anchor.
///
/// Scoped to the container rather than to two flat lists, because a result with no snippet
/// would otherwise hand its snippet to the next row - a flat pass that pairs by "last title
/// seen" gets the same answer only while every row has both halves. The flat pairing
/// is kept as the fallback for a page shape with no `div.result`.
pub fn parse_ddg_html(page: &str) -> Vec<Row> {
    let doc = Html::parse_document(page);
    let a_sel = sel("a.result__a");
    let s_sel = sel(".result__snippet");
    let mut rows = Vec::new();
    for block in all(&doc, "div.result") {
        let Some(a) = block.select(&a_sel).next() else {
            continue;
        };
        let mut row = Row::raw(
            &text_of(a),
            &crate::net::unwrap_url(a.value().attr("href").unwrap_or("")),
            "",
        );
        if let Some(s) = block.select(&s_sel).next() {
            row.snippet = text_of(s);
        }
        rows.push(row);
    }
    if rows.is_empty() {
        // No container: fall back to document order.
        let titles: Vec<Row> = all(&doc, "a.result__a")
            .into_iter()
            .map(|a| {
                Row::raw(
                    &text_of(a),
                    &crate::net::unwrap_url(a.value().attr("href").unwrap_or("")),
                    "",
                )
            })
            .collect();
        rows = titles;
        for (i, s) in all(&doc, ".result__snippet").iter().enumerate() {
            if let Some(r) = rows.get_mut(i) {
                r.snippet = text_of(*s);
            }
        }
    }
    finish(rows)
}

/// Bing: `<li class=b_algo><h2><a href>Title</a></h2><p>snippet</p>`.
pub fn parse_bing(page: &str) -> Vec<Row> {
    let doc = Html::parse_document(page);
    let mut rows = Vec::new();
    let blocks = all(&doc, "li.b_algo");
    let scoped: Vec<scraper::ElementRef> = if blocks.is_empty() {
        // Some Bing shapes drop the class and keep the list; the anchor inside an h2 is the
        // constant, so it is the fallback rather than an empty answer.
        all(&doc, "h2 a[href^=\"http\"]")
            .into_iter()
            .collect()
    } else {
        blocks
    };
    for b in scoped {
        let anchor = if b.value().name() == "a" {
            Some(b)
        } else {
            let s = sel("h2 a[href^=\"http\"]");
            b.select(&s).next()
        };
        let Some(a) = anchor else { continue };
        let mut row = Row::raw(
            &text_of(a),
            &crate::net::unwrap_url(a.value().attr("href").unwrap_or("")),
            "",
        );
        if b.value().name() != "a" {
            let ps = sel("p");
            if let Some(p) = b.select(&ps).next() {
                row.snippet = text_of(p);
            }
        }
        rows.push(row);
    }
    finish(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddg_lite_pairs_title_and_snippet_and_fixes_the_scheme() {
        let page = r#"<html><body><table>
<tr><td>1.</td><td><a rel="nofollow" href="https://example.com/a" class="result-link">RetinaFace detector</a></td></tr>
<tr><td>&nbsp;</td><td class="result-snippet">A <b>single-stage</b> face detector.</td></tr>
<tr><td>2.</td><td><a rel="nofollow" href="//example.com/b" class="result-link">Second hit</a></td></tr>
<tr><td>&nbsp;</td><td class="result-snippet">Other snippet.</td></tr>
</table></body></html>"#;
        let rows = parse_ddg_lite(page);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "RetinaFace detector");
        assert_eq!(rows[0].url, "https://example.com/a");
        assert!(rows[0].snippet.contains("single-stage"), "{}", rows[0].snippet);
        assert_eq!(rows[1].url, "https://example.com/b");
    }

    #[test]
    fn a_snippetless_result_does_not_steal_the_next_snippet() {
        let page = r#"<html><body>
<div class="result"><h2><a class="result__a" href="https://a/1">One</a></h2></div>
<div class="result"><h2><a class="result__a" href="https://a/2">Two</a></h2>
<a class="result__snippet">Second only</a></div></body></html>"#;
        let rows = parse_ddg_html(page);
        assert_eq!(rows[0].snippet, "");
        assert_eq!(rows[1].snippet, "Second only");
    }

    #[test]
    fn ddg_html_unwraps_the_redirect() {
        let page = r#"<html><body><div class="result results_links">
<h2 class="result__title"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.org%2Fx&amp;rut=1">Example title</a></h2>
<a class="result__snippet" href="https://example.org/x">Snippet <b>text</b> here.</a></div></body></html>"#;
        let rows = parse_ddg_html(page);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Example title");
        assert_eq!(rows[0].url, "https://example.org/x");
        assert_eq!(rows[0].snippet, "Snippet text here.");
    }

    #[test]
    fn extract_text_keeps_the_content_and_drops_the_chrome() {
        let page = r#"<html><head><title>Tab label</title><style>.x { color: red; }</style></head><body>
<header>Site header</header>
<nav>Home About Contact</nav>
<article>
<h1>Cold start latency</h1>
<p>Lambda cold starts add <b>hundreds</b> of milliseconds to the first request of a scale-out.</p>
<p>Provisioned concurrency keeps a warm pool, so the first request after a deploy is answered at once.</p>
</article>
<footer>Copyright 2024 Example</footer>
<script>var x = 1; document.write("tracker");</script>
</body></html>"#;
        let text = extract_text(page);
        assert!(text.contains("Cold start latency"), "{:?}", text);
        assert!(
            text.contains("Provisioned concurrency keeps a warm pool"),
            "{:?}",
            text
        );
        // Inline markup is joined, not split by the tag.
        assert!(
            text.contains("Lambda cold starts add hundreds of milliseconds"),
            "{:?}",
            text
        );
        for junk in [
            "Site header",
            "Home About Contact",
            "Copyright",
            "var x",
            "color: red",
            "Tab label",
        ] {
            assert!(!text.contains(junk), "{:?} leaked into {:?}", junk, text);
        }
        // Block boundaries: the heading is a line of its own, and so is each paragraph.
        assert_eq!(text.lines().count(), 3, "{:?}", text);
    }

    #[test]
    fn extract_text_prefers_main_and_falls_back_to_the_body() {
        let page = r#"<html><body><nav>Menu</nav><main>
<p>A main element is the content container even when the page carries no article, and this
paragraph is long enough to be trusted as the page's own content rather than a fragment.</p>
</main><p>Outside the main element.</p></body></html>"#;
        let text = extract_text(page);
        assert!(text.contains("content container"), "{:?}", text);
        assert!(!text.contains("Outside the main element"), "{:?}", text);
        assert!(!text.contains("Menu"), "{:?}", text);

        let body_only = r#"<html><body><div><p>Short page.</p></div><aside>Related</aside></body></html>"#;
        assert_eq!(extract_text(body_only), "Short page.");
    }

    #[test]
    fn bing_reads_the_anchor_in_the_heading_and_the_paragraph_below() {
        let page = r#"<html><body><ol id="b_results"><li class="b_algo"><h2><a href="https://example.net/b">Bing hit</a></h2>
<div class="b_caption"><p>Some <b>snippet</b>.</p></div></li>
<li class="b_algo"><h2><a href="https://example.net/c">Second bing</a></h2><p>More.</p></li></ol></body></html>"#;
        let rows = parse_bing(page);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "Bing hit");
        assert_eq!(rows[0].url, "https://example.net/b");
        assert!(rows[0].snippet.contains("Some snippet."), "{:?}", rows[0].snippet);
    }
}

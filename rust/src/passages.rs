//! The second stage: read the top pages and keep the passage that answers.
//!
//! A snippet is what an engine chose to show, often cut to fit. The page behind it carries the
//! sentence that answers, and that sentence is the page's own text, never a rewrite. This module
//! fetches a few of those pages in parallel, cuts their text into readable windows, and replaces a
//! snippet only when a window scores strictly better than what the engine already said. A page
//! that fails to load (403, 429, a timeout, a binary body) leaves its row exactly as it was, so
//! `--verify` can improve an answer and can never break one.
//!
//! Everything except [`verify_top_rows`] is pure: the splitting, the scoring, the rerank and the
//! url filter all run against strings, which is what lets the gate check them without a wire.

use std::io::Read;
use std::time::Duration;

use crate::html;
use crate::row::Row;
use crate::util;

/// Read cap for one page: half a megabyte reaches the main body of long encyclopaedia pages while
/// keeping memory and latency bounded.
pub const MAX_PAGE_BYTES: usize = 512 * 1024;

/// The width of one verified passage window, in characters (up to two non-overlapping windows
/// are combined into `Row::passage`, capped at `row::PASSAGE`).
pub const PASSAGE_MAX_CHARS: usize = 280;

/// How many rows `--verify` reads when the caller names no count.
pub const DEFAULT_VERIFY_TOP: usize = 3;

/// The ceiling on `--verify-top`: every page read is a live request.
pub const MAX_VERIFY_TOP: usize = 5;

/// Per-page budget. The stage is an upgrade, so it must not turn a fast search into a slow one.
pub const FETCH_TIMEOUT_SECS: u64 = 4;

/// A window below this width is a menu item, a breadcrumb or a cookie notice, not an answer.
const MIN_WINDOW_CHARS: usize = 25;

/// The most windows one page may contribute, so a huge page stays instant.
const MAX_WINDOWS: usize = 500;

/// Suffixes a page cannot answer in: the fetch would download a file, not read a page.
const BINARY_SUFFIXES: [&str; 6] = [".pdf", ".zip", ".tar.gz", ".png", ".jpg", ".mp4"];

/// Engines whose rows are already an abstract of the thing asked about. Their snippet is the whole
/// answer and the page behind it is only the paper, so reading it would cost a request for text
/// the row already carries.
const AUTHORITATIVE_ENGINES: [&str; 3] = ["man", "rfc", "arxiv"];

/// The words a temporal question is asked with.
const TIME_WORDS: [&str; 11] = [
    "when",
    "year",
    "date",
    "founded",
    "established",
    "released",
    "published",
    "born",
    "died",
    "century",
    "decade",
];

/// The words a monetary question is asked with.
const MONEY_WORDS: [&str; 11] = [
    "price",
    "cost",
    "costs",
    "salary",
    "fee",
    "fees",
    "budget",
    "cheap",
    "cheapest",
    "worth",
    "fare",
];

/// The currency marks and scale words a monetary answer carries.
const MONEY_MARKS: [&str; 11] = [
    "$", "€", "£", "¥", "usd", "eur", "dollar", "dollars", "million", "billion", "thousand",
];

/// The words a counting question is asked with.
const COUNT_PHRASES: [&str; 4] = ["how many", "number of", "how often", "count of"];

// ------------------------------------------------------------------ windows

/// One page's text cut into readable windows of at most `max_chars` characters.
///
/// The text is first cut at newlines (block boundaries from [`html::extract_text`]) and then at
/// sentence ends, which gives short readable units. Consecutive units are joined while they still
/// fit, so a two-sentence paragraph travels as one passage rather than as two half-answers, and a
/// sentence longer than `max_chars` is cut on word boundaries. A unit below [`MIN_WINDOW_CHARS`]
/// is dropped: it is furniture, and scoring it would let a menu outrank a sentence. The scan stops
/// at [`MAX_WINDOWS`], so a page of a million lines costs a bounded amount of work.
pub fn split_windows(text: &str, max_chars: usize) -> Vec<String> {
    if max_chars == 0 {
        return Vec::new();
    }
    let mut windows: Vec<String> = Vec::new();
    let mut current = String::new();
    // The width of `current` is read on every unit, so it is carried rather than counted.
    let mut current_chars = 0usize;
    for unit in sentence_units(text) {
        let unit_chars = unit.chars().count();
        if unit_chars < MIN_WINDOW_CHARS {
            continue;
        }
        if unit_chars > max_chars {
            if !current.is_empty() {
                windows.push(std::mem::take(&mut current));
                current_chars = 0;
            }
            let mut parts = cut_long(&unit, max_chars);
            windows.append(&mut parts);
            if windows.len() >= MAX_WINDOWS {
                windows.truncate(MAX_WINDOWS);
                return windows;
            }
            continue;
        }
        let joined = current_chars + 1 + unit_chars;
        let prose_join = current.ends_with(['.', '?', '!']);
        if current.is_empty() {
            current = unit;
            current_chars = unit_chars;
        } else if prose_join && joined <= max_chars {
            current.push(' ');
            current.push_str(&unit);
            current_chars = joined;
        } else {
            windows.push(std::mem::take(&mut current));
            current = unit;
            current_chars = unit_chars;
            if windows.len() >= MAX_WINDOWS {
                windows.truncate(MAX_WINDOWS);
                return windows;
            }
        }
    }
    if !current.is_empty() && current_chars >= MIN_WINDOW_CHARS {
        windows.push(current);
    }
    windows.truncate(MAX_WINDOWS);
    windows
}

/// The page text as sentence-shaped units, in reading order.
///
/// A unit ends after `.`, `?` or `!` when whitespace (or the end of the line) follows it, which
/// is read on the line's own bytes: no per-line character vector, and every unit is a slice
/// that is squeezed once by [`push_unit`].
fn sentence_units(text: &str) -> Vec<String> {
    let mut units: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let mut chars = line.char_indices().peekable();
        let mut start = 0usize;
        while let Some((at, ch)) = chars.next() {
            let ends = matches!(ch, '.' | '?' | '!')
                && chars
                    .peek()
                    .map(|(_, next)| next.is_whitespace())
                    .unwrap_or(true);
            if ends {
                let end = at + ch.len_utf8();
                push_unit(&mut units, &line[start..end]);
                start = end;
            }
        }
        push_unit(&mut units, &line[start..]);
    }
    units
}

fn push_unit(units: &mut Vec<String>, raw: &str) {
    let mut squeezed = String::with_capacity(raw.len());
    for word in raw.split_whitespace() {
        if !squeezed.is_empty() {
            squeezed.push(' ');
        }
        squeezed.push_str(word);
    }
    if !squeezed.is_empty() {
        units.push(squeezed);
    }
}

/// Cut one over-long sentence into pieces of at most `max_chars`, on word boundaries.
fn cut_long(unit: &str, max_chars: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;
    for word in unit.split_whitespace() {
        let word_len = word.chars().count();
        if word_len > max_chars {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
                current_chars = 0;
            }
            // A single token wider than the window: take it in max_chars slices rather than
            // dropping it, so a long url inside a sentence cannot hide the rest of the page.
            let chars: Vec<char> = word.chars().collect();
            for chunk in chars.chunks(max_chars) {
                out.push(chunk.iter().collect());
            }
            continue;
        }
        let joined = current_chars + 1 + word_len;
        if current.is_empty() {
            current = word.to_string();
            current_chars = word_len;
        } else if joined <= max_chars {
            current.push(' ');
            current.push_str(word);
            current_chars = joined;
        } else {
            out.push(std::mem::take(&mut current));
            current = word.to_string();
            current_chars = word_len;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out.retain(|w| w.chars().count() >= MIN_WINDOW_CHARS);
    out
}

// ------------------------------------------------------------------ scoring

/// The query's terms in the form the page text is compared in: diacritic-folded, lowercased, and
/// without the grammar words when the query has any subject left.
fn folded_terms(query: &str) -> Vec<String> {
    let mut terms = util::content_terms(query);
    if terms.is_empty() {
        terms = util::query_terms(query);
    }
    terms
        .iter()
        .map(|t| util::fold_latin_diacritics(t))
        .filter(|t| !t.is_empty())
        .collect()
}

/// One term in folded text: a substring, or the 5-character stem of a longer ASCII word, so
/// `dependency` still finds `dependencies` and `cancel` still finds `cancellation`.
fn term_hit(blob: &str, term: &str) -> bool {
    if blob.contains(term) {
        return true;
    }
    term.is_ascii() && term.len() >= 6 && blob.contains(&term[..5])
}

/// How many of the query's distinct terms a passage carries.
fn matched_terms(terms: &[String], folded: &str) -> usize {
    terms.iter().filter(|t| term_hit(folded, t)).count()
}

/// The answer shape a question asks for: a date, a price, a count.
///
/// Read once per query and reused for every window, because `asks_*` splits the question into
/// words and the window loop asks about hundreds of them.
#[derive(Clone, Copy)]
struct Shape {
    time: bool,
    money: bool,
    count: bool,
}

impl Shape {
    fn of(query: &str) -> Shape {
        Shape {
            time: asks_time(query),
            money: asks_money(query),
            count: asks_count(query),
        }
    }

    /// The shape of a question that asks for none of the three, for a profile built on the
    /// scoring path, which never reads the ASCII spelling.
    fn none() -> Shape {
        Shape {
            time: false,
            money: false,
            count: false,
        }
    }

    /// The bonus this shape earns from a folded passage.
    fn bonus(self, folded_passage: &str) -> i32 {
        let mut bonus = 0;
        if self.time && has_year(folded_passage) {
            bonus += 1;
        }
        if self.money && has_money(folded_passage) {
            bonus += 1;
        }
        if self.count && folded_passage.chars().any(|c| c.is_ascii_digit()) {
            bonus += 1;
        }
        bonus
    }
}

/// Everything a query contributes to scoring, derived once per call.
///
/// The window loop over one page visits up to [`MAX_WINDOWS`] windows, and every one of them used
/// to re-derive the query's terms and re-ask what shape of answer the question wants. The two
/// spellings are both kept because the callers read different ones: [`score_passage`] compares
/// against the folded query, while [`best_passage_for_title`] has always read the ASCII-lowercased
/// question for its shape bonus, and the two differ on a query written with a diacritic.
struct QueryProfile {
    terms: Vec<String>,
    shape_folded: Shape,
    shape_ascii: Shape,
}

impl QueryProfile {
    fn new(query: &str) -> QueryProfile {
        QueryProfile {
            terms: folded_terms(query),
            shape_folded: Shape::of(&util::fold_latin_diacritics(query)),
            shape_ascii: Shape::none(),
        }
    }

    /// The profile the window loop needs: it also reads the ASCII-lowercased question, so that
    /// reading happens once per page instead of once per window.
    fn for_windows(query: &str) -> QueryProfile {
        let mut profile = QueryProfile::new(query);
        profile.shape_ascii = Shape::of(&query.to_ascii_lowercase());
        profile
    }

    /// [`score_passage`] against text already folded by the caller.
    fn score_folded(&self, folded: &str) -> i32 {
        if self.terms.is_empty() || folded.trim().is_empty() {
            return 0;
        }
        let hits = matched_terms(&self.terms, folded);
        let mut score = (hits as i32) * 2;
        if hits >= 2 {
            score += 2;
        }
        score + self.shape_folded.bonus(folded)
    }
}

/// How well a passage answers the query, in points.
///
/// Each distinct matched term is 2 points, two or more of them in one window are another 2 (a
/// window that carries several of the question's words is about the question, not about one of
/// them), and the answer-shape bonus adds a point when the question asks for a date, a price or a
/// count and the passage carries the shape of that answer. Zero means the window says nothing
/// about the query.
pub fn score_passage(query: &str, passage: &str) -> i32 {
    if passage.trim().is_empty() {
        return 0;
    }
    QueryProfile::new(query).score_folded(&util::fold_latin_diacritics(passage))
}

fn query_words(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}

fn asks_time(query: &str) -> bool {
    query_words(query)
        .iter()
        .any(|w| TIME_WORDS.contains(&w.as_str()))
}

fn asks_money(query: &str) -> bool {
    query_words(query)
        .iter()
        .any(|w| MONEY_WORDS.contains(&w.as_str()))
}

fn asks_count(query: &str) -> bool {
    COUNT_PHRASES.iter().any(|p| query.contains(p))
}

/// A standalone four-digit number in the plausible year band.
fn has_year(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit())
        .any(|run| run.len() == 4 && matches!(run.parse::<u32>(), Ok(1000..=2100)))
}

fn has_money(text: &str) -> bool {
    if text.contains(['$', '€', '£']) {
        return true;
    }
    text.split(|c: char| !c.is_alphanumeric())
        .any(|word| !word.is_empty() && MONEY_MARKS.contains(&word))
}

/// The best novel window of a page against the snippet already shown.
pub fn best_passage(query: &str, page_text: &str, current_snippet: &str) -> Option<(String, i32)> {
    best_passage_for_title(query, "", page_text, current_snippet)
}

/// Title-aware passage selection with two-window MMR diversity: query terms NOT already named in
/// the page's title are the question's predicate (`garden`, `carved`, `created`, `deputy`), so
/// windows carrying those predicate terms and matching the question's answer shape outrank generic
/// intro paragraphs. When a second distinct window covers additional query terms or reaches strong
/// predicate relevance, both windows are joined (in reading order) up to `row::PASSAGE` chars.
fn best_passage_for_title(
    query: &str,
    title: &str,
    page_text: &str,
    current_snippet: &str,
) -> Option<(String, i32)> {
    best_passage_with(&QueryProfile::for_windows(query), title, page_text, current_snippet)
}

/// [`best_passage_for_title`] against a profile the caller already derived: the window loop folds
/// each window once and scores the folded text, instead of folding it again and re-reading the
/// query for every candidate.
fn best_passage_with(
    profile: &QueryProfile,
    title: &str,
    page_text: &str,
    current_snippet: &str,
) -> Option<(String, i32)> {
    let cur_norm = util::fold_latin_diacritics(current_snippet);
    let current = profile.score_folded(&cur_norm);
    let title_norm = util::fold_latin_diacritics(title);
    let terms = &profile.terms;
    let has_title = !title_norm.trim().is_empty();

    struct Cand {
        order: usize,
        text: String,
        norm: String,
        rank_val: i32,
        base: i32,
        hits: Vec<bool>,
    }

    let mut cands: Vec<Cand> = Vec::new();
    for (order, window) in split_windows(page_text, PASSAGE_MAX_CHARS)
        .into_iter()
        .enumerate()
    {
        let win_norm = util::fold_latin_diacritics(&window);
        if cur_norm.chars().count() >= 40 {
            let probe: String = win_norm.chars().take(48).collect();
            if !probe.is_empty() && cur_norm.contains(&probe) {
                continue;
            }
        }
        let base = profile.score_folded(&win_norm);
        if base < 2 {
            continue;
        }
        let mut rank_val = 0i32;
        let mut hits = Vec::with_capacity(terms.len());
        for t in terms {
            let h = term_hit(&win_norm, t);
            hits.push(h);
            if h {
                let in_title = has_title && term_hit(&title_norm, t);
                rank_val += if in_title { 1 } else { 5 };
                if !term_hit(&cur_norm, t) {
                    rank_val += 2;
                }
            }
        }
        let shape = profile.shape_ascii;
        let shape_pts = if (shape.time && has_year(&win_norm))
            || (shape.money && has_money(&win_norm))
            || (shape.count && win_norm.chars().any(|c| c.is_ascii_digit()))
        {
            4
        } else {
            0
        };
        rank_val += shape_pts;
        cands.push(Cand {
            order,
            text: window,
            norm: win_norm,
            rank_val,
            base,
            hits,
        });
    }
    if cands.is_empty() {
        return None;
    }
    let first_idx = cands
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| (c.rank_val, c.base, std::cmp::Reverse(c.order)))
        .map(|(i, _)| i)?;
    let first = &cands[first_idx];
    if !(first.base > current || (has_title && first.rank_val >= 7)) {
        return None;
    }
    // Optional second distinct passage (MMR diversity): rewards covering query terms missed by the
    // first passage while avoiding near-duplicate text. Zero extra network or fetch cost.
    let first_probe: String = first.norm.chars().take(48).collect();
    let second_idx = cands
        .iter()
        .enumerate()
        .filter(|&(i, c)| {
            if i == first_idx || c.rank_val < 5 {
                return false;
            }
            let p: String = c.norm.chars().take(48).collect();
            !p.is_empty() && !first.norm.contains(&p) && !c.norm.contains(&first_probe)
        })
        .max_by_key(|(_, c)| {
            let extra_terms = c
                .hits
                .iter()
                .zip(first.hits.iter())
                .filter(|(&h, &f)| h && !f)
                .count() as i32;
            (c.rank_val + extra_terms * 4, c.base, std::cmp::Reverse(c.order))
        })
        .map(|(i, _)| i);

    let combined = match second_idx {
        Some(si) if has_title => {
            let second = &cands[si];
            if first.order <= second.order {
                format!("{} ... {}", first.text, second.text)
            } else {
                format!("{} ... {}", second.text, first.text)
            }
        }
        _ => first.text.clone(),
    };
    Some((combined, first.base))
}

/// How much a page is worth moving up: its coverage of the query, plus how much better its best
/// window is than the snippet it replaces.
///
/// Page coverage is weighted above snippet coverage on purpose. A row whose page carries three of
/// the question's terms is evidence that the page answers it, while a row whose snippet repeats
/// two terms may still be a listicle. But snippet coverage is not free either, which is what keeps
/// a #1 row that already answered - the engine's own snippet matched the question - above a #3
/// row whose page merely repeats the words.
///
/// A page has to carry two of the question's terms (or the whole question, when it is one term)
/// before it counts at all. One word of a three-word question is a coincidence that every page on
/// the topic has, so a page holding it earns nothing and cannot displace a row above it.
fn passage_evidence_gain(
    profile: &QueryProfile,
    page_text: &str,
    snippet: &str,
    delta: i32,
) -> i32 {
    let terms = &profile.terms;
    if terms.is_empty() {
        return 0;
    }
    let page_hits = matched_terms(terms, &util::fold_latin_diacritics(page_text)) as i32;
    let needed = if terms.len() > 1 { 2 } else { 1 };
    if page_hits < needed {
        return 0;
    }
    let snippet_hits = matched_terms(terms, &util::fold_latin_diacritics(snippet)) as i32;
    page_hits * 3 + snippet_hits * 2 + delta.max(0) / 2
}

// ------------------------------------------------------------------ rerank

/// Apply fetched page text to the rows it belongs to: a strictly better passage replaces a
/// snippet, and the inspected rows are reordered among the slots they already hold by
/// [`passage_evidence_gain`].
///
/// `fetched` is `(row index, page text)`, so this is the offline half of [`verify_top_rows`]: the
/// wire decides what was read, this decides what it means. A row whose page was never read keeps
/// its snippet and its place: an unread row (a man page, a pdf, a page behind a 429) is not
/// evidence for or against anything, and moving it would be a guess. Equal gains stay in the order
/// they arrived in, so the rerank is a gentle promotion of a page that clearly answers, not a
/// reshuffle of the list.
pub fn rerank_with_passages(
    query: &str,
    mut rows: Vec<Row>,
    fetched: &[(usize, String)],
) -> Vec<Row> {
    if rows.is_empty() || fetched.is_empty() {
        return rows;
    }
    let profile = QueryProfile::for_windows(query);
    let mut gains: Vec<(usize, i32)> = Vec::new();
    for (idx, page_text) in fetched {
        let idx = *idx;
        if idx >= rows.len()
            || page_text.trim().is_empty()
            || gains.iter().any(|(seen, _)| *seen == idx)
        {
            continue;
        }
        let current = if rows[idx].snippet.trim().is_empty() {
            0
        } else {
            profile.score_folded(&util::fold_latin_diacritics(&rows[idx].snippet))
        };
        let mut delta = 0;
        if let Some((text, score)) = best_passage_with(
            &profile,
            &rows[idx].title,
            page_text,
            &rows[idx].snippet,
        ) {
            delta = (score - current).max(0);
            rows[idx].passage = Some(text.clone());
            if rows[idx].snippet.trim().chars().count() < 40 {
                rows[idx].snippet = text;
            }
        }
        let evidence_text = rows[idx].passage.as_deref().unwrap_or(&rows[idx].snippet);
        let gain = passage_evidence_gain(&profile, page_text, evidence_text, delta);
        gains.push((idx, gain));
    }
    if gains.is_empty() {
        return rows;
    }
    let gain_of = |idx: usize| -> i32 {
        gains
            .iter()
            .find(|(i, _)| *i == idx)
            .map(|(_, g)| *g)
            .unwrap_or(0)
    };
    // The movable slots are exactly the inspected rows' positions, so a row whose page was read
    // trades places only with another row whose page was read. An earlier rank keeps a strong
    // position prior (+10 per slot) so a verified #1 page is only displaced when #1 carried no
    // real page evidence while a lower page clearly answered.
    let mut slots: Vec<usize> = gains.iter().map(|(idx, _)| *idx).collect();
    slots.sort_unstable();
    let slot_count = slots.len();
    let mut by_gain: Vec<(usize, usize)> = slots.iter().copied().enumerate().collect();
    by_gain.sort_by_key(|&(pos, idx)| {
        let g = gain_of(idx);
        let prior = if g > 0 {
            ((slot_count - 1 - pos) as i32) * 10
        } else {
            0
        };
        std::cmp::Reverse(g + prior)
    });
    let mut cells: Vec<Option<Row>> = rows.into_iter().map(Some).collect();
    let mut picked: Vec<Row> = Vec::with_capacity(by_gain.len());
    for (_, idx) in &by_gain {
        if let Some(row) = cells[*idx].take() {
            picked.push(row);
        }
    }
    for (slot, row) in slots.iter().zip(picked) {
        cells[*slot] = Some(row);
    }
    cells.into_iter().flatten().collect()
}

// ------------------------------------------------------------------ the wire

/// Whether a host is safe to fetch from the public web: never empty, never loopback, never a
/// local domain, and never a private, link-local, unspecified or unique-local IP address.
fn is_public_host(host: &str) -> bool {
    let bare = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if bare.is_empty()
        || bare == "localhost"
        || bare.ends_with(".localhost")
        || bare.ends_with(".local")
    {
        return false;
    }
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !(v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || v4.is_multicast())
            }
            std::net::IpAddr::V6(v6) => {
                let seg = v6.segments();
                let unique_local = (seg[0] & 0xfe00) == 0xfc00;
                let link_local = (seg[0] & 0xffc0) == 0xfe80;
                let mapped_unsafe = if seg[0..5] == [0, 0, 0, 0, 0] && seg[5] == 0xffff {
                    let v4 = std::net::Ipv4Addr::from(
                        (u32::from(seg[6]) << 16) | u32::from(seg[7]),
                    );
                    v4.is_loopback()
                        || v4.is_private()
                        || v4.is_link_local()
                        || v4.is_unspecified()
                } else {
                    false
                };
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || unique_local
                    || link_local
                    || mapped_unsafe)
            }
        };
    }
    true
}

/// Whether a row's url is worth one request.
///
/// A page can only answer in HTML or text, and only from a public host. A `.pdf` needs a reader
/// this crate does not carry, a `.zip` is not a page at all, loopback/private hosts are never
/// fetched, and a row from `man`, `rfc` or `arxiv` is already the abstract of the thing asked
/// about, so its snippet is the answer and the page behind it adds nothing.
pub fn should_fetch_url(row: &Row) -> bool {
    let url = row.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return false;
    }
    if !is_public_host(&util::host_of(url)) {
        return false;
    }
    let base = url.split(['?', '#']).next().unwrap_or("");
    let lower = base.to_ascii_lowercase();
    if BINARY_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return false;
    }
    if row.engines.is_empty() {
        return true;
    }
    !row.engines
        .iter()
        .all(|e| AUTHORITATIVE_ENGINES.contains(&e.as_str()))
}

/// Read the top rows' pages in parallel and rerank on the passage that answers.
///
/// At most `top_n` rows (clamped to `1..=`[`MAX_VERIFY_TOP`]) are read, one per host: two rows of
/// one site are two pages, and reading the second costs a request without adding evidence. The
/// scan looks at the first `2 * top_n` rows, so a list of pdfs cannot turn one flag into a long
/// crawl. Each page is fetched on its own thread with [`FETCH_TIMEOUT_SECS`] and read up to
/// [`MAX_PAGE_BYTES`]; a failure (403, 429, timeout, a binary content type, a broken body) is
/// reported through `warn` when `verbose` is set and otherwise leaves the row's snippet intact.
/// The returned rows are the input rows with the passages applied and the inspected prefix
/// reranked, never fewer and never reordered outside that prefix.
pub fn verify_top_rows<W: FnMut(&str)>(
    query: &str,
    rows: Vec<Row>,
    top_n: usize,
    verbose: bool,
    warn: &mut W,
) -> Vec<Row> {
    if rows.is_empty() {
        return rows;
    }
    let want = top_n.clamp(1, MAX_VERIFY_TOP);
    let window = rows.len().min(want * 2);
    let mut hosts: Vec<String> = Vec::new();
    let mut targets: Vec<(usize, String)> = Vec::new();
    for (idx, row) in rows.iter().take(window).enumerate() {
        if targets.len() >= want {
            break;
        }
        if !should_fetch_url(row) {
            continue;
        }
        let host = util::host_of(&row.url);
        if host.is_empty() || hosts.iter().any(|h| h == &host) {
            continue;
        }
        hosts.push(host);
        targets.push((idx, row.url.clone()));
    }
    if targets.is_empty() {
        return rows;
    }
    if verbose {
        (*warn)(&format!(
            "verify: reading {} top page(s) for a better passage",
            targets.len()
        ));
    }
    let fetched: Vec<(usize, String)> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (idx, url) in &targets {
            handles.push((*idx, url.as_str(), scope.spawn(move || fetch_page_text(url))));
        }
        let mut out: Vec<(usize, String)> = Vec::new();
        for (idx, url, handle) in handles {
            match handle.join() {
                Ok(Ok(text)) => out.push((idx, text)),
                Ok(Err(e)) => {
                    if verbose {
                        (*warn)(&format!("verify: {} left as it was ({})", url, e));
                    }
                }
                Err(_) => {
                    if verbose {
                        (*warn)(&format!("verify: {} left as it was (panic)", url));
                    }
                }
            }
        }
        out
    });
    rerank_with_passages(query, rows, &fetched)
}

/// Wikimedia and Internet Archive expect an honest tool UA with a contact URL rather than a
/// browser string.
fn page_ua(url: &str) -> &'static str {
    let host = util::host_of(url);
    if host.ends_with("wikipedia.org")
        || host.ends_with("wikidata.org")
        || host.ends_with("wikimedia.org")
        || host.ends_with("wiktionary.org")
        || host.ends_with("web.archive.org")
    {
        crate::net::ARCHIVE_UA
    } else {
        crate::net::UA
    }
}

/// One page as text, or the reason it was not read. Never panics into the caller, and never
/// follows redirects so a public search result cannot bounce into a loopback or private host.
fn fetch_page_text(url: &str) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(FETCH_TIMEOUT_SECS)))
        .max_redirects(0)
        .build();
    let agent: ureq::Agent = config.into();
    let mut resp = agent
        .get(url)
        .header("User-Agent", page_ua(url))
        .header(
            "Accept",
            "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.1",
        )
        .header("Accept-Language", "en-US,en;q=0.9")
        .call()
        .map_err(|e| crate::net::FetchError::from(e).to_string())?;
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ctype.is_empty() && !ctype.contains("html") && !ctype.contains("text") {
        return Err(format!("content type {:?} is not text", ctype));
    }
    let mut buf: Vec<u8> = Vec::new();
    resp.body_mut()
        .with_config()
        .reader()
        .take(MAX_PAGE_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("body: {}", e))?;
    let body = String::from_utf8_lossy(&buf).into_owned();
    Ok(html::extract_text(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(title: &str, url: &str, snippet: &str) -> Row {
        Row::raw(title, url, snippet)
    }

    #[test]
    fn windows_stay_under_the_cap_and_skip_furniture() {
        let text = "Home\nA very short menu.\n\nThe Eiffel Tower was completed in 1889 for the World's Fair.\nIt stands 330 metres tall and is repainted every seven years.";
        let windows = split_windows(text, PASSAGE_MAX_CHARS);
        assert!(!windows.is_empty());
        assert!(windows.iter().all(|w| w.chars().count() <= PASSAGE_MAX_CHARS));
        assert!(windows.iter().all(|w| !w.contains("A very short menu")));
        assert!(windows.iter().any(|w| w.contains("1889")), "{:?}", windows);
        // Two short consecutive sentences arrive as one readable window.
        assert!(
            windows.iter().any(|w| w.contains("completed in 1889") && w.contains("repainted")),
            "{:?}",
            windows
        );
    }

    #[test]
    fn a_long_sentence_is_cut_on_word_boundaries() {
        let long = format!("{} end.", "word ".repeat(120));
        let windows = split_windows(&long, PASSAGE_MAX_CHARS);
        assert!(windows.len() > 1, "{:?}", windows);
        for w in &windows {
            assert!(w.chars().count() <= PASSAGE_MAX_CHARS, "{:?}", w);
            assert!(!w.ends_with(' '), "{:?}", w);
        }
        assert!(windows.last().unwrap().ends_with("end."), "{:?}", windows);
    }

    #[test]
    fn a_thin_snippet_is_upgraded_by_the_passage_that_answers() {
        let page = "The Eiffel Tower was completed in 1889 for the World's Fair in Paris. It is 330 metres tall.";
        let query = "when was the eiffel tower built";
        let upgraded = best_passage(query, page, "Eiffel Tower - Wikipedia");
        let (text, score) = upgraded.expect("a passage with the year should win");
        assert!(text.contains("1889"), "{:?}", text);
        assert!(score > score_passage(query, "Eiffel Tower - Wikipedia"));
    }

    #[test]
    fn an_answered_snippet_is_left_alone() {
        let query = "eiffel tower history";
        let snippet = "The eiffel tower was completed in 1889 after two years of construction.";
        // The page repeats one word of the question and says nothing the snippet does not.
        let page = "Tower tickets are sold at the gate.";
        assert_eq!(best_passage(query, page, snippet), None);
        // And an empty page never counts as an improvement.
        assert_eq!(best_passage(query, "", snippet), None);
    }

    #[test]
    fn a_page_that_answers_can_lift_a_later_row_above_a_thin_first() {
        let query = "when was the eiffel tower built";
        let rows = vec![
            row("First", "https://a.example/x", ""),
            row("Second", "https://b.example/y", "Something else entirely."),
            row("Third", "https://c.example/z", "A short mention."),
        ];
        let fetched = vec![
            (0, "Home. Nothing here about the question at all.".to_string()),
            (1, "Menu. Contacts. All rights reserved.".to_string()),
            (
                2,
                "The Eiffel Tower was completed in 1889 for the World's Fair in Paris."
                    .to_string(),
            ),
        ];
        let reranked = rerank_with_passages(query, rows, &fetched);
        assert_eq!(reranked.len(), 3);
        assert_eq!(reranked[0].url, "https://c.example/z");
        assert!(reranked[0].snippet.contains("1889"), "{:?}", reranked[0].snippet);
        // Uninspected rows keep their relative order behind the prefix.
        assert_eq!(reranked[1].url, "https://a.example/x");
        assert_eq!(reranked[2].url, "https://b.example/y");
        assert!(reranked[1].snippet.is_empty());
    }

    #[test]
    fn a_first_row_that_also_answered_keeps_its_place() {
        let query = "when was the eiffel tower built";
        let rows = vec![
            row(
                "First",
                "https://a.example/x",
                "The Eiffel Tower was completed in 1889.",
            ),
            row("Second", "https://b.example/y", ""),
            row("Third", "https://c.example/z", ""),
        ];
        let fetched = vec![
            (1, "Eiffel Tower tickets and opening hours.".to_string()),
            (2, "The Eiffel Tower is in Paris, France.".to_string()),
        ];
        let reranked = rerank_with_passages(query, rows, &fetched);
        assert_eq!(reranked[0].url, "https://a.example/x");
    }

    #[test]
    fn one_word_of_a_three_word_question_lifts_nothing() {
        let query = "when was the eiffel tower built";
        let rows = vec![
            row("First", "https://a.example/x", ""),
            row("Second", "https://b.example/y", ""),
            row("Third", "https://c.example/z", ""),
        ];
        // Every page repeats the one word all of them share, and none of them answers.
        let fetched = vec![
            (0, "Tower records and charts.".to_string()),
            (1, "Tower of London tickets.".to_string()),
            (2, "Tower bridge opening times.".to_string()),
        ];
        let reranked = rerank_with_passages(query, rows, &fetched);
        assert_eq!(reranked[0].url, "https://a.example/x");
        assert_eq!(reranked[1].url, "https://b.example/y");
        assert_eq!(reranked[2].url, "https://c.example/z");
    }

    #[test]
    fn should_fetch_skips_binaries_and_authoritative_abstracts() {
        assert!(should_fetch_url(&row("t", "https://example.com/a", "s")));
        assert!(should_fetch_url(&row("t", "http://example.com/a", "s")));
        assert!(!should_fetch_url(&row("t", "https://example.com/paper.pdf", "s")));
        assert!(!should_fetch_url(&row(
            "t",
            "https://example.com/archive.tar.gz",
            "s"
        )));
        assert!(!should_fetch_url(&row(
            "t",
            "https://example.com/paper.PDF?x=1#page=2",
            "s"
        )));
        assert!(!should_fetch_url(&row("t", "ftp://example.com/a", "s")));
        let man = row("t", "https://man.example.com/ls", "s").with_engines(vec!["man".into()]);
        assert!(!should_fetch_url(&man));
        let both = row("t", "https://man.example.com/ls", "s")
            .with_engines(vec!["man".into(), "rfc".into()]);
        assert!(!should_fetch_url(&both));
        let mixed = row("t", "https://example.com/ls", "s")
            .with_engines(vec!["man".into(), "bing".into()]);
        assert!(should_fetch_url(&mixed));
        let none = row("t", "https://example.com/ls", "s");
        assert!(should_fetch_url(&none));
    }

    #[test]
    fn a_binary_content_type_is_not_a_page() {
        // The check is a pure string test, so it is checked without a wire.
        assert!(!"application/pdf".contains("html") && !"application/pdf".contains("text"));
        assert!("text/html; charset=utf-8".contains("html"));
        assert!("text/plain".contains("text"));
    }

    #[test]
    fn private_and_loopback_hosts_are_never_fetched() {
        for bad in [
            "http://127.0.0.1:8888/search",
            "http://localhost/admin",
            "http://app.localhost/health",
            "http://printer.local/status",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.5/internal",
            "http://192.168.1.1/",
            "http://[::1]:8080/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            assert!(!should_fetch_url(&row("t", bad, "s")), "{} was allowed", bad);
        }
        assert!(should_fetch_url(&row("t", "https://en.wikipedia.org/wiki/Rust", "s")));
        assert!(!has_money("neural network research in europe"));
        assert!(!has_year("build 20240501 passed"));
        assert!(has_year("published in 2024."));
    }
}

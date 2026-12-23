//! Markdown 解析：原文 → 區塊模型。原始 HTML 只認得幾個標籤，其餘略過。

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

// ── 呈現模型 ────────────────────────────────────────────────

/// 一段文字與它的樣式（Markdown 的行內元素）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// `<kbd>` 裡的文字（畫成按鍵的樣子）。
    pub kbd: bool,
    /// 行內數學式（`$…$`）：`text` 是 LaTeX 原文。
    pub math: bool,
    pub link: Option<String>,
    /// 行內的圖片（`![]()`、`<img>`、`<picture>`）；這個 span 的 `text` 是空的。
    pub image: Option<SpanImage>,
}

/// 一張圖片。`dark_url`／`light_url` 是 `<picture>` 裡依深淺色挑的來源（沒有就用 `url`），
/// `width`／`height` 是 `<img>` 上寫的大小（像素；沒寫或寫百分比就是 `None`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpanImage {
    pub alt: String,
    pub url: String,
    pub dark_url: Option<String>,
    pub light_url: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

impl SpanImage {
    /// 深色（`dark`）或淺色主題下要用哪個位址：`<picture>` 有對應的來源就用它，否則用 `url`。
    pub fn url_for(&self, dark: bool) -> &str {
        let themed = if dark {
            &self.dark_url
        } else {
            &self.light_url
        };
        themed.as_deref().unwrap_or(&self.url)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Paragraph(Vec<Span>),
    Code {
        lang: String,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Table {
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
        /// 各欄的對齊方式（分隔列的 `:--`、`:-:`、`--:`）；沒指定的靠左。
        align: Vec<egui::Align>,
    },
    Rule,
    /// 獨立一行的數學式（`$$…$$`）：LaTeX 原文。
    Math(String),
    /// 文件開頭 `---` 包起來的 front matter：（欄位名稱, 值）。
    FrontMatter(Vec<(String, String)>),
    /// 單獨成一段的圖片。
    Image(SpanImage),
}


// ── Markdown ────────────────────────────────────────────────

/// 把 Markdown 解析成區塊模型。原始 HTML 一律略過（不渲染、不執行）。
pub fn parse_markdown(text: &str) -> Vec<Block> {
    parse_markdown_lines(text).0
}

/// 同 [`parse_markdown`]，另外回傳最上層每個區塊在原文裡從第幾行開始（從 0 算，和區塊一一對應）；
/// 預覽和編輯區同步捲動時，靠它找出「畫面上這一段是原文的哪幾行」。
pub fn parse_markdown_lines(text: &str) -> (Vec<Block>, Vec<usize>) {
    let options =
        Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | Options::ENABLE_MATH;
    let mut b = MdBuilder::default();
    b.containers.push(Vec::new());
    b.line_starts = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        b.offset = range.start;
        b.event(event);
    }
    b.flush_paragraph();
    (b.containers.pop().unwrap_or_default(), b.starts)
}

/// 借用 `code_block` 累積 front matter 時，放在語言欄位的記號。
const META_MARK: &str = "\0front-matter";

/// 把 front matter 的文字拆成（欄位名稱, 值）：行首（沒縮排）的 `名稱:` 開一個新欄位，
/// 其餘的行（縮排的、清單的 `- `）接在上一個欄位的值後面。
fn parse_front_matter(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let key = line.split_once(':').filter(|(k, _)| {
            !k.is_empty() && !k.starts_with(char::is_whitespace) && !k.starts_with('-') && !k.starts_with('#')
        });
        match key {
            Some((k, v)) => out.push((k.trim().to_owned(), v.trim().to_owned())),
            None => {
                if line.trim().is_empty() {
                    continue;
                }
                match out.last_mut() {
                    Some((_, v)) => {
                        if !v.is_empty() {
                            v.push('\n');
                        }
                        v.push_str(line.trim_end());
                    }
                    None => out.push((String::new(), line.trim().to_owned())),
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct MdBuilder {
    /// 目前開著的容器（根、引用、清單項目）各自累積的區塊。
    containers: Vec<Vec<Block>>,
    /// 開著的清單：（起始編號, 已完成的項目）。
    lists: Vec<(Option<u64>, Vec<Vec<Block>>)>,
    spans: Vec<Span>,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Option<String>,
    /// 目前在幾層 `<kbd>` 裡。
    kbd: u32,
    code_block: Option<(String, String)>,
    image: Option<(String, String)>,
    table: Option<TableState>,
    /// 原始 HTML 區塊累積的文字（結束時一起解析）。
    html_block: Option<String>,
    /// 正在讀的 `<picture>`：（淺色來源, 深色來源）。
    picture: Option<(Option<String>, Option<String>)>,
    /// 正在處理的事件在原文裡的位元組位置。
    offset: usize,
    /// 原文每一行開頭的位元組位置。
    line_starts: Vec<usize>,
    /// 目前這個最上層區塊從原文的哪個位置開始（區塊結束、推進 `containers[0]` 時取走）。
    pending: Option<usize>,
    /// 最上層每個區塊的起始行，和 `containers[0]` 一一對應。
    starts: Vec<usize>,
}

#[derive(Default)]
struct TableState {
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    row: Vec<Vec<Span>>,
    align: Vec<egui::Align>,
}

impl MdBuilder {
    fn push_block(&mut self, block: Block) {
        if self.containers.len() == 1 {
            // 最上層的區塊：記下它從原文第幾行開始（一段原文拆成好幾個區塊時，後面的沿用同一個位置）
            let at = self.pending.take().unwrap_or(self.offset);
            self.starts.push(
                self.line_starts
                    .partition_point(|&s| s <= at)
                    .saturating_sub(1),
            );
        }
        if let Some(c) = self.containers.last_mut() {
            c.push(block);
        }
    }

    fn flush_paragraph(&mut self) {
        if !self.spans.is_empty() {
            let spans = std::mem::take(&mut self.spans);
            // 一段裡只有一張圖（旁邊最多是空白）：當成獨立的圖片區塊
            let images: Vec<&Span> = spans.iter().filter(|s| s.image.is_some()).collect();
            let only_blank_besides = spans
                .iter()
                .all(|s| s.image.is_some() || s.text.trim().is_empty());
            if images.len() == 1 && only_blank_besides
                && let Some(img) = images[0].image.clone() {
                    self.push_block(Block::Image(img));
                    return;
                }
            self.push_block(Block::Paragraph(spans));
        }
    }

    fn span(&self, text: &str, code: bool) -> Span {
        Span {
            text: text.to_owned(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            kbd: self.kbd > 0,
            math: false,
            link: self.link.clone(),
            image: None,
        }
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => {
                let top_level = self.containers.len() == 1;
                self.start(tag);
                if top_level && self.pending.is_none() {
                    self.pending = Some(self.offset);
                }
            }
            Event::End(end) => self.end(end),
            Event::Text(s) => {
                if let Some((_, code)) = &mut self.code_block {
                    code.push_str(&s);
                } else if let Some((_, alt)) = &mut self.image {
                    alt.push_str(&s);
                } else {
                    let span = self.span(&s, false);
                    self.spans.push(span);
                }
            }
            Event::Code(s) => {
                let span = self.span(&s, true);
                self.spans.push(span);
            }
            Event::SoftBreak => {
                let span = self.span(" ", false);
                self.spans.push(span);
            }
            Event::HardBreak => {
                let span = self.span("\n", false);
                self.spans.push(span);
            }
            Event::InlineMath(s) => {
                let mut span = self.span(&s, false);
                span.math = true;
                self.spans.push(span);
            }
            Event::DisplayMath(s) => {
                // 獨立的數學式自成一個區塊（前後的文字各成一段）
                self.flush_paragraph();
                self.pending.get_or_insert(self.offset);
                self.push_block(Block::Math(s.trim().to_owned()));
            }
            Event::Rule => {
                self.flush_paragraph();
                self.pending.get_or_insert(self.offset);
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(done) => {
                let span = self.span(if done { "☑ " } else { "☐ " }, false);
                self.spans.push(span);
            }
            Event::Html(s) => match &mut self.html_block {
                Some(buf) => buf.push_str(&s),
                None => self.html(&s),
            },
            Event::InlineHtml(s) => self.html(&s),
            // 註腳、數學式等：不渲染
            _ => {}
        }
    }

    /// 處理一段原始 HTML。只認得 `<kbd>`、`<picture>`／`<source>`／`<img>` 與 `<br>`，
    /// 其他標籤與 `script`／`style` 的內容一律略過；標籤上的屬性只讀圖片需要的那幾個。
    fn html(&mut self, raw: &str) {
        for piece in scan_html(raw) {
            match piece {
                HtmlPiece::Text(text) => {
                    if self.kbd > 0 && !text.is_empty() {
                        let span = self.span(&text, false);
                        self.spans.push(span);
                    }
                }
                HtmlPiece::Tag(tag) => match (tag.name.as_str(), tag.closing) {
                    ("kbd", false) => self.kbd += 1,
                    ("kbd", true) => self.kbd = self.kbd.saturating_sub(1),
                    ("br", _) => {
                        let span = self.span("\n", false);
                        self.spans.push(span);
                    }
                    ("picture", false) => self.picture = Some((None, None)),
                    ("picture", true) => self.picture = None,
                    ("source", false) => {
                        if let Some((light, dark)) = &mut self.picture {
                            let media = tag.attr("media").unwrap_or_default().to_ascii_lowercase();
                            let url = tag
                                .attr("srcset")
                                .or_else(|| tag.attr("src"))
                                .map(first_url);
                            if let Some(url) = url.filter(|u| !u.is_empty()) {
                                if media.contains("prefers-color-scheme") && media.contains("dark")
                                {
                                    dark.get_or_insert(url);
                                } else if media.contains("prefers-color-scheme")
                                    && media.contains("light")
                                {
                                    light.get_or_insert(url);
                                }
                            }
                        }
                    }
                    ("img", false) => {
                        if let Some(url) = tag.attr("src").filter(|u| !u.is_empty()) {
                            let (light_url, dark_url) =
                                self.picture.clone().unwrap_or((None, None));
                            let mut span = self.span("", false);
                            span.image = Some(SpanImage {
                                alt: tag.attr("alt").unwrap_or_default(),
                                url,
                                dark_url,
                                light_url,
                                width: tag.attr("width").and_then(|v| pixels(&v)),
                                height: tag.attr("height").and_then(|v| pixels(&v)),
                            });
                            self.spans.push(span);
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph | Tag::Heading { .. } => self.flush_paragraph(),
            Tag::BlockQuote(_) => {
                self.flush_paragraph();
                self.containers.push(Vec::new());
            }
            Tag::MetadataBlock(_) => {
                self.flush_paragraph();
                self.code_block = Some((META_MARK.to_owned(), String::new()));
            }
            Tag::CodeBlock(kind) => {
                self.flush_paragraph();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code_block = Some((lang, String::new()));
            }
            Tag::List(start) => {
                self.flush_paragraph();
                self.lists.push((start, Vec::new()));
            }
            Tag::HtmlBlock => {
                self.flush_paragraph();
                self.html_block = Some(String::new());
            }
            Tag::Item => self.containers.push(Vec::new()),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link = Some(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.to_string(), String::new()));
            }
            Tag::Table(alignments) => {
                self.flush_paragraph();
                let align = alignments
                    .iter()
                    .map(|a| match a {
                        pulldown_cmark::Alignment::Center => egui::Align::Center,
                        pulldown_cmark::Alignment::Right => egui::Align::Max,
                        _ => egui::Align::Min,
                    })
                    .collect();
                self.table = Some(TableState {
                    align,
                    ..Default::default()
                });
            }
            Tag::TableCell => self.spans.clear(),
            _ => {}
        }
    }

    fn end(&mut self, end: TagEnd) {
        match end {
            TagEnd::HtmlBlock => {
                if let Some(raw) = self.html_block.take() {
                    self.html(&raw);
                    self.flush_paragraph();
                }
            }
            TagEnd::Paragraph => self.flush_paragraph(),
            TagEnd::Heading(level) => {
                let spans = std::mem::take(&mut self.spans);
                self.push_block(Block::Heading(level as usize as u8, spans));
            }
            TagEnd::BlockQuote(_) => {
                self.flush_paragraph();
                let blocks = self.containers.pop().unwrap_or_default();
                self.push_block(Block::Quote(blocks));
            }
            TagEnd::MetadataBlock(_) => {
                if let Some((_, text)) = self.code_block.take() {
                    self.push_block(Block::FrontMatter(parse_front_matter(&text)));
                }
            }
            TagEnd::CodeBlock => {
                if let Some((lang, text)) = self.code_block.take() {
                    // GitHub 相容：```math 區塊就是獨立公式（內容不經過 Markdown 處理，`\\` 換列才不會被吃掉）
                    if lang.eq_ignore_ascii_case("math") {
                        self.push_block(Block::Math(text.trim().to_owned()));
                        return;
                    }
                    self.push_block(Block::Code {
                        lang,
                        text: text.trim_end_matches('\n').to_owned(),
                    });
                }
            }
            TagEnd::List(_) => {
                if let Some((start, items)) = self.lists.pop() {
                    self.push_block(Block::List { start, items });
                }
            }
            TagEnd::Item => {
                self.flush_paragraph();
                let blocks = self.containers.pop().unwrap_or_default();
                if let Some((_, items)) = self.lists.last_mut() {
                    items.push(blocks);
                }
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some((url, alt)) = self.image.take() {
                    let mut span = self.span("", false);
                    span.image = Some(SpanImage {
                        alt,
                        url,
                        ..Default::default()
                    });
                    self.spans.push(span);
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(t) = &mut self.table {
                    t.row.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = &mut self.table {
                    t.header = std::mem::take(&mut t.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = &mut self.table {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.push_block(Block::Table {
                        header: t.header,
                        rows: t.rows,
                        align: t.align,
                    });
                }
            }
            _ => {}
        }
    }
}

// ── 原始 HTML（只認得幾個標籤） ──────────────────────────────

enum HtmlPiece {
    Text(String),
    Tag(HtmlTag),
}

struct HtmlTag {
    /// 小寫的標籤名稱。
    name: String,
    closing: bool,
    attrs: Vec<(String, String)>,
}

impl HtmlTag {
    fn attr(&self, name: &str) -> Option<String> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }
}

/// 把 HTML 片段切成標籤與文字。註解、`script`／`style` 的內容直接丟掉；格式亂掉的就當文字略過，不會當掉。
fn scan_html(raw: &str) -> Vec<HtmlPiece> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(lt) = rest.find('<') {
        if lt > 0 {
            out.push(HtmlPiece::Text(decode_entities(&rest[..lt])));
        }
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |e| &after[e + 3..]);
            continue;
        }
        let Some(end) = tag_end(rest) else {
            rest = ""; // 沒有結尾的 `<`：後面整段略過
            break;
        };
        let inner = &rest[1..end];
        rest = &rest[end + 1..];
        let Some(tag) = parse_tag(inner) else {
            continue;
        };
        if !tag.closing && (tag.name == "script" || tag.name == "style") {
            // 內容到對應的結尾標籤為止都不要
            let close = format!("</{}", tag.name);
            let lower = rest.to_ascii_lowercase();
            rest = lower.find(&close).map_or("", |c| {
                rest[c..].find('>').map_or("", |g| &rest[c + g + 1..])
            });
            continue;
        }
        out.push(HtmlPiece::Tag(tag));
    }
    if !rest.is_empty() {
        out.push(HtmlPiece::Text(decode_entities(rest)));
    }
    out
}

/// `s` 以 `<` 開頭：找到結尾 `>` 的位置（引號裡的 `>` 不算）。
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices().skip(1) {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// 解析 `<` 與 `>` 之間的內容，例如 `/kbd` 或 `img src="a.png" alt='圖'`。
fn parse_tag(inner: &str) -> Option<HtmlTag> {
    let inner = inner.trim().trim_end_matches('/').trim_end();
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, inner),
    };
    let name_len = inner
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(inner.len());
    let name = inner[..name_len].to_ascii_lowercase();
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut attrs = Vec::new();
    let mut rest = inner[name_len..].trim_start();
    while !rest.is_empty() {
        let key_len = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let key = rest[..key_len].to_ascii_lowercase();
        rest = rest[key_len..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (v, tail) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => match after[1..].find(q) {
                    Some(e) => (&after[1..1 + e], &after[e + 2..]),
                    None => (&after[1..], ""),
                },
                _ => {
                    let e = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..e], &after[e..])
                }
            };
            value = decode_entities(v);
            rest = tail.trim_start();
        }
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }
    Some(HtmlTag {
        name,
        closing,
        attrs,
    })
}

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// `width="24"`、`"24px"` → 24；百分比或亂寫的值當作沒寫。
fn pixels(value: &str) -> Option<f32> {
    let v = value.trim().trim_end_matches("px").trim();
    v.parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0 && *n <= 4096.0)
}

/// `srcset` 的第一個位址（`a.png 1x, b.png 2x` → `a.png`）。
fn first_url(srcset: String) -> String {
    srcset
        .split(',')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_column_alignment_is_kept() {
        let blocks = parse_markdown("|a|b|c|d|\n|---|:--|:-:|--:|\n|1|2|3|4|\n");
        let Some(Block::Table { align, .. }) = blocks.first() else {
            panic!("{blocks:?}")
        };
        use egui::Align::{Center, Max, Min};
        assert_eq!(align, &[Min, Min, Center, Max]);
    }

    #[test]
    fn html_sizes_accept_plain_and_px_numbers_only() {
        // 大小的寫法
        assert_eq!(pixels("24"), Some(24.0));
        assert_eq!(pixels(" 24px "), Some(24.0));
        assert_eq!(
            (
                pixels("50%"),
                pixels("abc"),
                pixels("-3"),
                pixels("0"),
                pixels("99999")
            ),
            (None, None, None, None, None)
        );
    }
}

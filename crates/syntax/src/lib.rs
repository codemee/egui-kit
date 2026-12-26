//! 輕量的語法高亮：逐行分詞，只標出註解、字串、數字、關鍵字、型別與函式名稱。
//!
//! 不是完整的語法分析，目標是「看得出結構、永遠不會拖慢編輯」：
//!
//! - 每一行獨立分詞，只帶一個跨行狀態（區塊註解、三引號字串、反引號字串）；
//! - 編輯區只排版看得到的行，所以只替它們分詞；
//! - 跨行狀態用 [`StateCache`] 逐行累積，修改文字後作廢重算；超過 [`MAX_FULL_LINES`] 行的文件
//!   改成「往回看 [`LOOKBACK`] 行」估計，不會因為檔案很大而卡住。
//!
//! 與畫面無關，方便單元測試。

use egui_kit_tr::{t, tf};
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Plain,
    Comment,
    String,
    Number,
    Keyword,
    Type,
    Function,
}

/// 跨行的狀態：一行結束時還沒結束的東西。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Normal,
    /// 在區塊註解裡。
    Block,
    /// 在三引號字串裡（記錄是哪種引號）。
    Triple(char),
    /// 在反引號字串（JavaScript 的樣板字串）裡。
    Backtick,
    /// 在支援內嵌運算式的字串裡（記錄結尾引號）。目前只有反引號字串會跨行。
    InterpStr(char),
    /// 在字串的內嵌運算式 `${ … }` 裡，運算式還沒結束（記錄所屬字串的結尾引號）。
    InterpExpr(char),
    /// HTML：在 `<script …>`／`<style …>` 標籤裡，標籤還沒結束（記錄內容的語言，`None` 表示當成標記）。
    EmbedTag(Option<Embed>),
    /// HTML：在內嵌的 CSS／JavaScript／JSON 裡（記錄語言，以及那個語言自己的跨行狀態）。
    Embedded(Embed, Carry),
}

/// HTML 裡內嵌的語言。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Embed {
    Css,
    Js,
    Json,
}

impl Embed {
    /// 跟獨立的檔案用同一個語言，使用者自訂的優先。
    fn language(self) -> &'static Language {
        match self {
            Embed::Css => language_for_name("x.css"),
            Embed::Js => language_for_name("x.js"),
            Embed::Json => language_for_name("x.json"),
        }
        .expect("這三種副檔名都有內建語言")
    }

    fn tag(self) -> &'static str {
        match self {
            Embed::Css => "style",
            Embed::Js | Embed::Json => "script",
        }
    }

    /// `<script type="…">` 的內容是什麼語言；樣板之類的其他內容回傳 `None`。
    fn for_script_type(value: &str) -> Option<Self> {
        let value = value.trim().to_ascii_lowercase();
        let mime = value.split(';').next().unwrap_or("").trim_end();
        match mime {
            "" | "module" | "text/babel" | "text/jsx" | "text/typescript" => Some(Embed::Js),
            "importmap" | "speculationrules" => Some(Embed::Json),
            m if m.ends_with("javascript") || m.ends_with("ecmascript") => Some(Embed::Js),
            m if m.ends_with("/json") || m.ends_with("+json") => Some(Embed::Json),
            _ => None,
        }
    }
}

/// 內嵌語言自己的跨行狀態，意義同 [`State`] 的同名項目。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    Normal,
    Block,
    Triple(char),
    Backtick,
    InterpStr(char),
    InterpExpr(char),
}

impl From<State> for Carry {
    fn from(state: State) -> Self {
        match state {
            // 內嵌的語言不會再內嵌別的語言
            State::Normal | State::EmbedTag(_) | State::Embedded(..) => Carry::Normal,
            State::Block => Carry::Block,
            State::Triple(q) => Carry::Triple(q),
            State::Backtick => Carry::Backtick,
            State::InterpStr(d) => Carry::InterpStr(d),
            State::InterpExpr(d) => Carry::InterpExpr(d),
        }
    }
}

impl From<Carry> for State {
    fn from(carry: Carry) -> Self {
        match carry {
            Carry::Normal => State::Normal,
            Carry::Block => State::Block,
            Carry::Triple(q) => State::Triple(q),
            Carry::Backtick => State::Backtick,
            Carry::InterpStr(d) => State::InterpStr(d),
            Carry::InterpExpr(d) => State::InterpExpr(d),
        }
    }
}

/// 字串裡的內嵌運算式：`${x}`、`{x}`（f-string）、`#{x}`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interp {
    pub open: &'static str,
    pub close: &'static str,
    /// 反引號字串裡有效。
    pub backtick: bool,
    /// 雙引號字串裡有效（Shell、Ruby、PHP）。
    pub double: bool,
    /// 帶 `f`／`$` 前綴的字串裡有效（Python 的 f"…"）。`{{` 是跳脫的大括號。
    pub fstring: bool,
}

impl Interp {
    /// 在 `i` 這個引號字元開始的字串，是不是會有內嵌運算式。
    fn applies(&self, chars: &[char], i: usize) -> bool {
        match chars[i] {
            '`' => self.backtick,
            c @ ('"' | '\'') => {
                (c == '"' && self.double) || (self.fstring && has_f_prefix(chars, i))
            }
            _ => false,
        }
    }
}

/// 引號前面緊接著 `f`／`F`／`$`（可再夾 `r`、`b`、`u`、`@`），而且前面不是識別字的一部分。
fn has_f_prefix(chars: &[char], quote: usize) -> bool {
    let (mut k, mut has_f) = (quote, false);
    while k > 0 && quote - k < 2 && "fFrRbBuU$@".contains(chars[k - 1]) {
        has_f |= matches!(chars[k - 1], 'f' | 'F' | '$');
        k -= 1;
    }
    has_f && (k == 0 || !is_ident(chars[k - 1]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Code,
    /// HTML／XML。
    Markup,
    Markdown,
    Css,
}

/// 這個語言怎麼決定縮排（Enter 自動縮排、排列格式用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IndentStyle {
    /// 沒有規則：只沿用上一行的縮排。
    #[default]
    None,
    /// 用 `{ ( [` 與 `} ) ]` 決定縮排（C、Rust、JavaScript、Go、CSS、JSON…）。
    Brace,
    /// 行尾的 `:` 開啟一個縮排區塊（Python）。
    Python,
}

/// 括號內的內容太長要斷行時，下一行怎麼排。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WrapStyle {
    /// 對齊開括號後的第一個參數；裝不下的參數接著排，閉括號接在最後一個參數後面。
    #[default]
    Align,
    /// 開括號後直接換行，每個參數一行並縮排一層，閉括號獨立一行。
    Hang,
}

impl WrapStyle {
    /// 設定檔、語言檔裡的寫法。
    pub fn name(self) -> &'static str {
        match self {
            WrapStyle::Align => "align",
            WrapStyle::Hang => "hang",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "align" => Some(WrapStyle::Align),
            "hang" => Some(WrapStyle::Hang),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Language {
    pub name: &'static str,
    /// 縮排規則；自訂語言檔用 `indent = brace|python|none` 指定。
    pub indent: IndentStyle,
    /// 括號內斷行的風格；自訂語言檔用 `wrap = align|hang` 指定。
    pub wrap: WrapStyle,
    /// 一個參數一行（`Hang`）斷行時，最後一個參數後面也加逗號（Rust、JavaScript、Go、Python 可以；Go 還必須）。
    pub trailing_comma: bool,
    mode: Mode,
    line_comments: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// 字串的引號字元。
    quotes: &'static [char],
    triple_quotes: bool,
    backtick_strings: bool,
    /// 單引號只用在字元常值（`'a'`、`'\n'`），其他的單引號不是字串（Rust 的生命週期 `'a`）。
    char_literals: bool,
    keywords: &'static [&'static str],
    /// 大寫開頭的識別字當成型別。
    capital_types: bool,
    /// 行首的 `[區段]` 與「鍵 =」（ini、toml、yaml）。
    config: bool,
    case_insensitive: bool,
    /// 字串裡的內嵌運算式；`None` 表示字串整個當成字串色。
    interp: Option<Interp>,
    /// 標記語言：`<script>`、`<style>` 的內容用 JavaScript、CSS 上色。
    embeds: bool,
}

const fn lang(name: &'static str) -> Language {
    Language {
        name,
        indent: IndentStyle::None,
        wrap: WrapStyle::Align,
        trailing_comma: false,
        mode: Mode::Code,
        line_comments: &[],
        block: None,
        quotes: &['"', '\''],
        triple_quotes: false,
        backtick_strings: false,
        char_literals: false,
        keywords: &[],
        capital_types: false,
        config: false,
        case_insensitive: false,
        interp: None,
        embeds: false,
    }
}

// ── 內建語言 ─────────────────────────────────────────────────

/// 內建的語言檔：（主檔名, 內容），格式和使用者自訂的一樣（見 [`parse_language`]）。
/// 順序就是 [`all_languages`] 的順序。
const BUILTIN_FILES: &[(&str, &str)] = &[
    ("rust", include_str!("../languages/rust.conf")),
    ("c", include_str!("../languages/c.conf")),
    ("java", include_str!("../languages/java.conf")),
    ("javascript", include_str!("../languages/javascript.conf")),
    ("python", include_str!("../languages/python.conf")),
    ("go", include_str!("../languages/go.conf")),
    ("shell", include_str!("../languages/shell.conf")),
    ("sql", include_str!("../languages/sql.conf")),
    ("css", include_str!("../languages/css.conf")),
    ("lua", include_str!("../languages/lua.conf")),
    ("json", include_str!("../languages/json.conf")),
    ("config", include_str!("../languages/config.conf")),
    ("html", include_str!("../languages/html.conf")),
    ("xml", include_str!("../languages/xml.conf")),
    ("markdown", include_str!("../languages/markdown.conf")),
];

/// 解析好的內建語言，順序同 [`BUILTIN_FILES`]。第一次用到時解析一次。
static BUILTIN: std::sync::LazyLock<Vec<(Vec<String>, Language)>> =
    std::sync::LazyLock::new(|| {
        BUILTIN_FILES
            .iter()
            .map(|(stem, text)| {
                parse_language(text).unwrap_or_else(|e| panic!("內建語言檔 {stem}.conf 有誤：{e}"))
            })
            .collect()
    });

// ── 使用者自訂語言 ───────────────────────────────────────────

/// 使用者語言：（副檔名或檔名（小寫）, 語言）。啟動時載入，之後可以用 [`load_user_languages`] 重新載入
/// （`feditor install syntax` 裝好之後）；優先於內建語言。
static USER: std::sync::RwLock<Vec<(Vec<String>, &'static Language)>> =
    std::sync::RwLock::new(Vec::new());

/// 使用者語言的來源檔：（語言名稱, 檔案主檔名）。檔案類型下拉清單用它找出「刪除」要刪哪個檔案。
static USER_FILES: std::sync::RwLock<Vec<(&'static str, String)>> =
    std::sync::RwLock::new(Vec::new());

/// 這個名稱的語言如果來自使用者的語法檔，回傳那個檔案的主檔名（不含 `.conf`）；內建語言回傳 `None`。
pub fn user_language_file(name: &str) -> Option<String> {
    USER_FILES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, stem)| stem.clone())
}

/// 已經解析過的語言檔：（檔案內容, 副檔名清單, 語言）。語言是洩漏出來的（`&'static`，編輯畫面一直拿著），
/// 重新載入時內容沒變的檔案直接沿用，不會每次都多洩漏一份。
static PARSED: std::sync::Mutex<Vec<(String, Vec<String>, &'static Language)>> =
    std::sync::Mutex::new(Vec::new());

/// 讀取使用者語言（鎖壞了也照樣讀：資料只是個清單）。
fn user_languages() -> std::sync::RwLockReadGuard<'static, Vec<(Vec<String>, &'static Language)>> {
    USER.read().unwrap_or_else(|e| e.into_inner())
}

fn leak_str(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn leak_strs(v: Vec<String>) -> &'static [&'static str] {
    Box::leak(
        v.into_iter()
            .map(leak_str)
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    )
}

/// 以逗號或空白分隔的清單。
fn split_list(value: &str) -> Vec<String> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_flag(key: &str, value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        _ => Err(tf!(
            "{key} 要寫 true 或 false，不是「{value}」",
            key = key,
            value = value
        )),
    }
}

/// 解析一個語言檔（內建與自訂的格式相同）。回傳（副檔名／檔名清單（小寫）, 語言）。格式是簡單的 `key = value`：
///
/// ```text
/// name = PHP
/// extensions = php, phtml          # 也可以寫完整檔名（makefile）或檔名開頭（.env.*）
/// line_comment = //, #
/// block_comment = /*, */           # 開頭與結尾，以逗號分開
/// quotes = ", '                    # 字串的引號字元
/// keywords = if else while return  # 逗號或空白分隔，可寫多行
/// capital_types = true             # 大寫開頭的識別字當成型別
/// case_insensitive = false         # 關鍵字不分大小寫（SQL）
/// triple_quotes = false            # 三引號字串（Python）
/// backtick_strings = false         # 反引號字串（JavaScript）
/// char_literals = false            # 單引號只用在 'a' 這種字元常值，其他的不是字串（Rust）
/// mode = code                      # code／markup（HTML）／markdown／css／config（ini）
/// embeds = false                   # markup：<style>、<script> 的內容用 CSS、JavaScript、JSON 上色
/// indent = brace                   # 縮排規則：none／brace（{ ( [ ）／python（行尾 :）
/// wrap = align                     # 括號內太長要斷行時：align（對齊第一個參數）／hang（換行後縮排一層）
/// trailing_comma = false           # hang 斷行時最後一個參數後面也加逗號
/// ```
///
/// `#` 開頭的整行是註解；`keywords` 可以重複出現，內容會合併。
pub fn parse_language(text: &str) -> Result<(Vec<String>, Language), String> {
    let mut name = None;
    let mut exts: Vec<String> = Vec::new();
    let mut lang = lang("");
    let mut line_comments: Vec<String> = Vec::new();
    let mut keywords: Vec<String> = Vec::new();
    let mut quotes: Option<Vec<char>> = None;
    let mut interp_marks: Option<(&'static str, &'static str)> = None;
    let mut interp_in: Option<Vec<String>> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(tf!("第 {} 行：需要「鍵 = 值」", n + 1));
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "name" => name = Some(value.to_owned()),
            "extensions" => exts.extend(
                split_list(value)
                    .into_iter()
                    .map(|e| e.to_ascii_lowercase())
                    // 比對檔名開頭的（`.env.*`）要保留開頭的點
                    .map(|e| match e.ends_with('*') {
                        true => e,
                        false => e.trim_start_matches('.').to_owned(),
                    }),
            ),
            // 行註解符號本身可能含 # ，所以這個值不做「# 開頭是註解」的處理，用逗號／空白分隔
            "line_comment" => line_comments.extend(split_list(value)),
            "block_comment" => {
                let parts = split_list(value);
                match parts.as_slice() {
                    [a, b] => lang.block = Some((leak_str(a.clone()), leak_str(b.clone()))),
                    _ => return Err(tf!("第 {} 行：block_comment 要寫「開頭, 結尾」兩項", n + 1)),
                }
            }
            "quotes" => {
                quotes = Some(split_list(value).iter().flat_map(|s| s.chars()).collect());
            }
            "keywords" => keywords.extend(split_list(value)),
            "interpolation" => match split_list(value).as_slice() {
                [a, b] => interp_marks = Some((leak_str(a.clone()), leak_str(b.clone()))),
                _ => {
                    return Err(tf!(
                        "第 {} 行：interpolation 要寫「開頭, 結尾」兩項，例如 {}",
                        n + 1,
                        "${, }"
                    ));
                }
            },
            "interpolation_in" => {
                interp_in = Some(split_list(value));
            }
            "indent" => match value.to_ascii_lowercase().as_str() {
                "none" => lang.indent = IndentStyle::None,
                "brace" => lang.indent = IndentStyle::Brace,
                "python" => lang.indent = IndentStyle::Python,
                _ => return Err(tf!("第 {} 行：indent 只能是 none、brace、python", n + 1)),
            },
            "wrap" => match WrapStyle::parse(value) {
                Some(w) => lang.wrap = w,
                None => return Err(tf!("第 {} 行：wrap 只能是 align、hang", n + 1)),
            },
            "trailing_comma" => lang.trailing_comma = parse_flag(key, value)?,
            "capital_types" => lang.capital_types = parse_flag(key, value)?,
            "case_insensitive" => lang.case_insensitive = parse_flag(key, value)?,
            "triple_quotes" => lang.triple_quotes = parse_flag(key, value)?,
            "backtick_strings" => lang.backtick_strings = parse_flag(key, value)?,
            "char_literals" => lang.char_literals = parse_flag(key, value)?,
            "embeds" => lang.embeds = parse_flag(key, value)?,
            "mode" => match value.to_ascii_lowercase().as_str() {
                "code" => {}
                "markup" => lang.mode = Mode::Markup,
                "markdown" => lang.mode = Mode::Markdown,
                "css" => lang.mode = Mode::Css,
                "config" => lang.config = true,
                _ => {
                    return Err(tf!(
                        "第 {} 行：mode 只能是 code、markup、markdown、css、config",
                        n + 1
                    ));
                }
            },
            _ => return Err(tf!("第 {} 行：不認得的設定「{}」", n + 1, key)),
        }
    }
    let name = name.filter(|n| !n.is_empty()).ok_or(t("缺少 name"))?;
    if exts.is_empty() {
        return Err(t("缺少 extensions").to_owned());
    }
    if let Some((open, close)) = interp_marks {
        let places = interp_in.unwrap_or_else(|| vec!["backtick".into(), "double".into()]);
        let mut ip = Interp {
            open,
            close,
            backtick: false,
            double: false,
            fstring: false,
        };
        for p in &places {
            match p.to_ascii_lowercase().as_str() {
                "backtick" => ip.backtick = true,
                "double" => ip.double = true,
                "fstring" => ip.fstring = true,
                other => {
                    return Err(tf!(
                        "interpolation_in 只能是 backtick、double、fstring，不是「{other}」",
                        other = other
                    ));
                }
            }
        }
        lang.interp = Some(ip);
    } else if interp_in.is_some() {
        return Err(t("有 interpolation_in 但缺少 interpolation").to_owned());
    }
    lang.name = leak_str(name);
    lang.line_comments = leak_strs(line_comments);
    lang.keywords = leak_strs(keywords);
    if let Some(q) = quotes {
        lang.quotes = Box::leak(q.into_boxed_slice());
    }
    Ok((exts, lang))
}

/// 讀取各個資料夾裡 `*.conf` 的自訂語言，前面資料夾的語言優先。每個檔案一種語言；壞掉的檔案略過，
/// 錯誤訊息收在回傳值裡讓呼叫端顯示。可以重複呼叫（啟動時一次，安裝新的語言檔之後再一次）：
/// 每次都重讀資料夾並整份換掉，已經開著的文件下一幀就用新的語言；內容沒變的檔案沿用上次解析的結果。
pub fn load_user_languages(dirs: &[PathBuf]) -> Vec<String> {
    let mut messages = Vec::new();
    let mut found: Vec<(Vec<String>, &'static Language)> = Vec::new();
    let mut files_of: Vec<(&'static str, String)> = Vec::new();
    for dir in dirs {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("conf"))
            })
            .collect();
        files.sort();
        for path in files {
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Ok(bytes) = std::fs::read(&path) else {
                messages.push(tf!("無法讀取語言檔 {label}", label = label));
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let stem = path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let cached = PARSED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .find(|(t, _, _)| *t == text)
                .map(|(_, exts, lang)| (exts.clone(), *lang));
            if let Some(hit) = cached {
                files_of.push((hit.1.name, stem));
                found.push(hit);
                continue;
            }
            match parse_language(&text) {
                Ok((exts, lang)) => {
                    let lang: &'static Language = Box::leak(Box::new(lang));
                    PARSED.lock().unwrap_or_else(|e| e.into_inner()).push((
                        text,
                        exts.clone(),
                        lang,
                    ));
                    files_of.push((lang.name, stem));
                    found.push((exts, lang));
                }
                Err(e) => messages.push(tf!(
                    "語言檔 {label} 有誤，已略過：{e}",
                    label = label,
                    e = e
                )),
            }
        }
    }
    *USER.write().unwrap_or_else(|e| e.into_inner()) = found;
    *USER_FILES.write().unwrap_or_else(|e| e.into_inner()) = files_of;
    messages
}

/// 依副檔名選語言；不認得的回傳 `None`（不上色）。使用者自訂的語言優先。
pub fn language_for(path: Option<&Path>) -> Option<&'static Language> {
    language_for_name(&path?.file_name()?.to_string_lossy())
}

/// 使用者選的語言：自動（依副檔名；沒有檔名時看內容）、純文字（不上色）、或指定某個語言。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LangChoice {
    #[default]
    Auto,
    Plain,
    Named(&'static str),
}

/// 所有可以選的語言：使用者自訂的在前，其後是內建的；名稱重複的只列第一個。
pub fn all_languages() -> Vec<&'static Language> {
    let mut out: Vec<&'static Language> = Vec::new();
    let users: Vec<&'static Language> = user_languages().iter().map(|(_, l)| *l).collect();
    for l in users.into_iter().chain(BUILTIN.iter().map(|(_, l)| l)) {
        if !out.iter().any(|o| o.name == l.name) {
            out.push(l);
        }
    }
    out
}

/// 依名稱找語言（名稱以 [`all_languages`] 為準）。
pub fn language_named(name: &str) -> Option<&'static Language> {
    all_languages().into_iter().find(|l| l.name == name)
}

/// 沒有檔名時看開頭的內容猜語言：shebang、`<?php`、HTML／XML 標記、JSON。猜不出來回傳 `None`。
pub fn detect(head: &str) -> Option<&'static Language> {
    let head = head.trim_start_matches('\u{feff}').trim_start();
    let first = head.lines().next().unwrap_or("").trim_end();
    if let Some(rest) = first.strip_prefix("#!") {
        let rest = rest.to_ascii_lowercase();
        let ext = if rest.contains("python") {
            "py"
        } else if rest.contains("node") || rest.contains("deno") || rest.contains("bun") {
            "js"
        } else if rest.contains("lua") {
            "lua"
        } else if [
            "sh",
            "bash",
            "zsh",
            "pwsh",
            "powershell",
            "fish",
            "ksh",
            "dash",
        ]
        .iter()
        .any(|s| rest.split(|c: char| !c.is_alphanumeric()).any(|w| w == *s))
        {
            "sh"
        } else {
            return None;
        };
        return language_for_name(&format!("x.{ext}"));
    }
    let lower: String = head
        .chars()
        .take(64)
        .collect::<String>()
        .to_ascii_lowercase();
    if lower.starts_with("<?php") {
        return language_for_name("x.php");
    }
    if lower.starts_with("<?xml") || lower.starts_with("<svg") {
        return language_for_name("x.xml");
    }
    if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        return language_for_name("x.html");
    }
    let mut chars = head.chars();
    let next = chars.by_ref().skip(1).find(|c| !c.is_whitespace());
    match (head.chars().next(), next) {
        (Some('{'), Some('"' | '}')) => language_for_name("x.json"),
        (Some('['), Some('{' | '"' | '[' | ']' | '0'..='9' | '-')) => language_for_name("x.json"),
        (Some('<'), _) if first.ends_with('>') && first.len() > 2 => language_for_name("x.html"),
        _ => None,
    }
}

impl Language {
    /// 這個語言的行註解符號（第一個）；沒有行註解就是 `None`。
    pub fn line_comment(&self) -> Option<&'static str> {
        self.line_comments
            .first()
            .copied()
            .filter(|c| !c.is_empty())
    }
}

/// `.env.local`、`.env.production`、`.env.example` 這類檔名（小寫）：以 `.env.` 開頭。
pub fn is_dotenv_variant(name: &str) -> bool {
    name.starts_with(".env.")
}

/// 依檔名（不含資料夾）選語言。使用者自訂的優先。
pub fn language_for_name(name: &str) -> Option<&'static Language> {
    let name = name.to_ascii_lowercase();
    let user = pick(
        user_languages().iter().map(|(e, l)| (e.as_slice(), *l)),
        &name,
    );
    user.or_else(|| pick(BUILTIN.iter().map(|(e, l)| (e.as_slice(), l)), &name))
}

/// 從一組語言裡挑符合檔名（小寫）的：先比副檔名與完整檔名，都沒有才比 `.env.*` 這種開頭。
fn pick<'a>(
    langs: impl Iterator<Item = (&'a [String], &'static Language)> + Clone,
    name: &str,
) -> Option<&'static Language> {
    let ext = name.rsplit_once('.').map_or(name, |(_, e)| e);
    let exact = |e: &String| e == ext || e == name;
    let prefix = |e: &String| {
        e.strip_suffix('*')
            .is_some_and(|p| !p.is_empty() && name.starts_with(p))
    };
    langs
        .clone()
        .find(|(exts, _)| exts.iter().any(exact))
        .or_else(|| langs.clone().find(|(exts, _)| exts.iter().any(prefix)))
        .map(|(_, lang)| lang)
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn matches_at(chars: &[char], i: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(k, p)| chars.get(i + k) == Some(&p))
}

fn find_from(chars: &[char], from: usize, pat: &str) -> Option<usize> {
    (from..chars.len()).find(|&i| matches_at(chars, i, pat))
}

/// 一行的分詞結果：字元範圍（相對於這一行）與種類，Plain 不列出；以及行尾的狀態。
pub fn highlight_line(
    lang: &Language,
    line: &str,
    state: State,
) -> (Vec<(Range<usize>, Kind)>, State) {
    let chars: Vec<char> = line.chars().collect();
    highlight_chars(lang, &chars, state)
}

/// 字串裡的內嵌運算式：把 `chars[from..to]` 當成程式碼分詞，結果放進 `out`。
/// （運算式裡面還有字串、甚至還有內嵌時，會遞迴處理。）
fn push_code(
    lang: &Language,
    chars: &[char],
    from: usize,
    to: usize,
    out: &mut Vec<(Range<usize>, Kind)>,
) {
    if to > from {
        for (r, k) in highlight_chars(lang, &chars[from..to], State::Normal).0 {
            out.push((r.start + from..r.end + from, k));
        }
    }
}

/// 找內嵌運算式的結尾：從 `from` 開始，略過運算式裡的字串，數括號的層數。
fn find_close(lang: &Language, ip: &Interp, chars: &[char], from: usize) -> Option<usize> {
    let open_ch = ip.open.chars().last()?;
    let close_len = ip.close.chars().count();
    let (mut depth, mut i) = (0usize, from);
    while i < chars.len() {
        let c = chars[i];
        if (c == '`' && ip.backtick) || lang.quotes.contains(&c) {
            i = scan_string(chars, i + 1, c).0;
            continue;
        }
        if matches_at(chars, i, ip.close) {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
            i += close_len;
            continue;
        }
        if c == open_ch {
            depth += 1;
        }
        i += 1;
    }
    None
}

/// 掃一個有內嵌運算式的字串。`span` 是目前這段字串色的起點，`from` 是掃描起點；
/// `in_expr` 為 true 表示一開始就在運算式裡（接續上一行）。
/// 回傳（結束位置, 行尾還沒結束時的狀態）：字串收尾了就是 `None`。
fn scan_interp(
    lang: &Language,
    ip: &Interp,
    chars: &[char],
    (from, span): (usize, usize),
    delim: char,
    in_expr: bool,
    out: &mut Vec<(Range<usize>, Kind)>,
) -> (usize, Option<State>) {
    let (open_len, close_len) = (ip.open.chars().count(), ip.close.chars().count());
    let (mut i, mut span, mut expr) = (from, span, in_expr);
    loop {
        if expr {
            match find_close(lang, ip, chars, i) {
                Some(close) => {
                    push_code(lang, chars, i, close, out);
                    // 結尾的括號算在字串色裡，跟開頭一致
                    span = close;
                    i = close + close_len;
                    expr = false;
                }
                None => {
                    push_code(lang, chars, i, chars.len(), out);
                    return (chars.len(), Some(State::InterpExpr(delim)));
                }
            }
            continue;
        }
        if i >= chars.len() {
            break;
        }
        let c = chars[i];
        if c == '\\' {
            i += 2;
        } else if c == delim {
            out.push((span..i + 1, Kind::String));
            return (i + 1, None);
        } else if matches_at(chars, i, ip.open) {
            if ip.fstring && open_len == 1 && chars.get(i + 1) == Some(&c) {
                i += 2; // {{ 是跳脫的大括號
            } else {
                out.push((span..i + open_len, Kind::String));
                i += open_len;
                expr = true;
            }
        } else {
            i += 1;
        }
    }
    let end = chars.len();
    if end > span {
        out.push((span..end, Kind::String));
    }
    // 只有反引號字串會跨行，其他引號的字串到行尾就結束
    (end, (delim == '`').then_some(State::InterpStr('`')))
}

fn highlight_chars(
    lang: &Language,
    chars: &[char],
    state: State,
) -> (Vec<(Range<usize>, Kind)>, State) {
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut i = 0;
    let mut state = state;

    // 先把上一行沒結束的東西接完
    match state {
        State::Normal => {}
        State::InterpStr(d) | State::InterpExpr(d) => match &lang.interp {
            Some(ip) => {
                let in_expr = matches!(state, State::InterpExpr(_));
                match scan_interp(lang, ip, chars, (0, 0), d, in_expr, &mut out) {
                    (_, Some(next)) => return (out, next),
                    (end, None) => {
                        i = end;
                        state = State::Normal;
                    }
                }
            }
            // 換了語言：沒有內嵌可言，當作從頭開始
            None => state = State::Normal,
        },
        State::Block => {
            let (_, end) = lang.block.unwrap_or(("", "*/"));
            match find_from(chars, 0, end) {
                Some(p) => {
                    i = p + end.chars().count();
                    out.push((0..i, Kind::Comment));
                    state = State::Normal;
                }
                None => {
                    if !chars.is_empty() {
                        out.push((0..chars.len(), Kind::Comment));
                    }
                    return (out, State::Block);
                }
            }
        }
        State::Triple(q) => {
            let pat: String = std::iter::repeat_n(q, 3).collect();
            match find_from(chars, 0, &pat) {
                Some(p) => {
                    i = p + 3;
                    out.push((0..i, Kind::String));
                    state = State::Normal;
                }
                None => {
                    if !chars.is_empty() {
                        out.push((0..chars.len(), Kind::String));
                    }
                    return (out, State::Triple(q));
                }
            }
        }
        State::Backtick => match scan_string(chars, 0, '`') {
            (end, true) => {
                out.push((0..end, Kind::String));
                i = end;
                state = State::Normal;
            }
            (end, false) => {
                if end > 0 {
                    out.push((0..end, Kind::String));
                }
                return (out, State::Backtick);
            }
        },
        State::EmbedTag(_) | State::Embedded(..) => {
            if !lang.embeds {
                state = State::Normal; // 換了語言
            }
        }
    }

    match lang.mode {
        Mode::Markup => return highlight_markup(lang, chars, i, state, out),
        Mode::Css => return highlight_css(lang, chars, i, out),
        Mode::Markdown => return (highlight_markdown(chars), State::Normal),
        Mode::Code => {}
    }

    // 設定檔：行首的 [區段]，與「鍵 =」「鍵:」
    if lang.config && i == 0 {
        let indent = chars.iter().take_while(|c| c.is_whitespace()).count();
        if chars.get(indent) == Some(&'[') {
            if let Some(close) = chars.iter().rposition(|c| *c == ']')
                && close > indent
            {
                out.push((indent..close + 1, Kind::Type));
                i = close + 1;
            }
        } else if let Some(sep) = chars.iter().position(|c| *c == '=' || *c == ':') {
            let key_end = chars[..sep]
                .iter()
                .rposition(|c| !c.is_whitespace())
                .map_or(0, |p| p + 1);
            let key_start = indent + usize::from(chars.get(indent) == Some(&'-')) * 2;
            let is_comment = lang
                .line_comments
                .iter()
                .any(|c| matches_at(chars, indent, c));
            if !is_comment
                && key_end > key_start
                && chars[key_start..key_end]
                    .iter()
                    .all(|c| is_ident(*c) || *c == '.' || *c == '-' || *c == ' ')
            {
                out.push((key_start..key_end, Kind::Function));
            }
        }
    }

    while i < chars.len() {
        let c = chars[i];
        if let Some(pre) = lang.line_comments.iter().find(|p| matches_at(chars, i, p)) {
            // 設定檔裡 `#` 要在行首或前面是空白才算註解（網址裡的 # 不是）
            let ok = !lang.config || i == 0 || chars[i - 1].is_whitespace();
            if ok || pre.is_empty() {
                out.push((i..chars.len(), Kind::Comment));
                return (out, State::Normal);
            }
        }
        if let Some((open, close)) = lang.block
            && matches_at(chars, i, open)
        {
            match find_from(chars, i + open.chars().count(), close) {
                Some(p) => {
                    let end = p + close.chars().count();
                    out.push((i..end, Kind::Comment));
                    i = end;
                    continue;
                }
                None => {
                    out.push((i..chars.len(), Kind::Comment));
                    return (out, State::Block);
                }
            }
        }
        if lang.triple_quotes
            && (c == '"' || c == '\'')
            && matches_at(chars, i, &format!("{c}{c}{c}"))
        {
            let pat = format!("{c}{c}{c}");
            match find_from(chars, i + 3, &pat) {
                Some(p) => {
                    out.push((i..p + 3, Kind::String));
                    i = p + 3;
                    continue;
                }
                None => {
                    out.push((i..chars.len(), Kind::String));
                    return (out, State::Triple(c));
                }
            }
        }
        if let Some(ip) = &lang.interp
            && ip.applies(chars, i)
        {
            match scan_interp(lang, ip, chars, (i + 1, i), c, false, &mut out) {
                (_, Some(next)) => return (out, next),
                (end, None) => {
                    i = end;
                    continue;
                }
            }
        }
        if lang.char_literals && c == '\'' {
            // 字元常值 'a'、'\n'；其他（'a、'static）是生命週期
            let end = if chars.get(i + 1) == Some(&'\\') {
                (i + 2..(i + 8).min(chars.len()))
                    .find(|&k| chars[k] == '\'')
                    .map(|k| k + 1)
            } else if chars.get(i + 2) == Some(&'\'') {
                Some(i + 3)
            } else {
                None
            };
            if let Some(end) = end {
                out.push((i..end, Kind::String));
                i = end;
            } else {
                i += 1;
            }
            continue;
        }
        if lang.backtick_strings && c == '`' {
            match scan_string(chars, i + 1, '`') {
                (end, true) => {
                    out.push((i..end, Kind::String));
                    i = end;
                }
                (end, false) => {
                    out.push((i..end, Kind::String));
                    return (out, State::Backtick);
                }
            }
            continue;
        }
        if lang.quotes.contains(&c) {
            let (end, _) = scan_string(chars, i + 1, c);
            out.push((i..end, Kind::String));
            i = end;
            continue;
        }
        if c.is_ascii_digit() && (i == 0 || !is_ident(chars[i - 1])) {
            let mut j = i + 1;
            while j < chars.len()
                && (chars[j].is_ascii_alphanumeric()
                    || chars[j] == '_'
                    || (chars[j] == '.' && chars.get(j + 1).is_some_and(char::is_ascii_digit)))
            {
                j += 1;
            }
            out.push((i..j, Kind::Number));
            i = j;
            continue;
        }
        if is_ident_start(c) {
            let mut j = i + 1;
            while j < chars.len() && is_ident(chars[j]) {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let is_kw = if lang.case_insensitive {
                lang.keywords.iter().any(|k| k.eq_ignore_ascii_case(&word))
            } else {
                lang.keywords.contains(&word.as_str())
            };
            let next = chars[j..].iter().find(|c| !matches!(c, ' ' | '\t'));
            let kind = if is_kw {
                Kind::Keyword
            } else if lang.capital_types
                && c.is_uppercase()
                && word.chars().any(|ch| ch.is_lowercase())
            {
                Kind::Type
            } else if next == Some(&'(') {
                Kind::Function
            } else {
                Kind::Plain
            };
            if kind != Kind::Plain {
                out.push((i..j, kind));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    (out, state)
}

/// 從 `from` 開始掃一個字串，直到遇到結尾的 `quote`（略過反斜線跳脫）。
/// 回傳（字串結束後的位置, 有沒有找到結尾）。沒找到結尾時位置是行尾。
fn scan_string(chars: &[char], from: usize, quote: char) -> (usize, bool) {
    let mut i = from;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c if c == quote => return (i + 1, true),
            _ => i += 1,
        }
    }
    (chars.len(), false)
}

/// 標籤裡的屬性值（字串）與屬性名稱（函式色），從 `j` 掃到 `>`；回傳 `>` 的位置，沒找到就是行尾。
/// `embed` 是 `<script>`／`<style>` 內容的語言，`<script>` 遇到 `type` 屬性會改掉它。
fn scan_attributes(
    chars: &[char],
    mut j: usize,
    embed: &mut Option<Embed>,
    out: &mut Vec<(Range<usize>, Kind)>,
) -> usize {
    while j < chars.len() && chars[j] != '>' {
        if chars[j] == '"' || chars[j] == '\'' {
            let (end, _) = scan_string(chars, j + 1, chars[j]);
            out.push((j..end, Kind::String));
            j = end;
        } else if is_ident_start(chars[j]) {
            let s = j;
            while j < chars.len() && (is_ident(chars[j]) || matches!(chars[j], '-' | ':')) {
                j += 1;
            }
            out.push((s..j, Kind::Function));
            if *embed != Some(Embed::Css)
                && word_is(&chars[s..j], "type")
                && let Some(value) = attribute_value(chars, j)
            {
                *embed = Embed::for_script_type(&value);
            }
        } else {
            j += 1;
        }
    }
    j
}

/// 屬性名稱後面（`i`）的 `= 值`，引號可有可無。
fn attribute_value(chars: &[char], i: usize) -> Option<String> {
    let mut rest = chars[i..].iter().copied().skip_while(|c| c.is_whitespace());
    if rest.next() != Some('=') {
        return None;
    }
    let mut rest = rest.skip_while(|c| c.is_whitespace()).peekable();
    Some(match rest.peek().copied() {
        Some(q @ ('"' | '\'')) => rest.skip(1).take_while(|c| *c != q).collect(),
        _ => rest
            .take_while(|c| !c.is_whitespace() && *c != '>')
            .collect(),
    })
}

/// 不分大小寫比對。
fn word_is(chars: &[char], word: &str) -> bool {
    chars.len() == word.len()
        && chars
            .iter()
            .zip(word.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// 找 `</tag`（不分大小寫）。HTML 規定不管在字串還是註解裡，遇到它就結束。
fn find_end_tag(chars: &[char], from: usize, tag: &str) -> Option<usize> {
    let len = tag.len();
    (from..chars.len()).find(|&i| {
        matches_at(chars, i, "</")
            && chars
                .get(i + 2..i + 2 + len)
                .is_some_and(|w| word_is(w, tag))
            && chars
                .get(i + 2 + len)
                .is_none_or(|c| c.is_whitespace() || matches!(c, '>' | '/'))
    })
}

fn highlight_markup(
    lang: &Language,
    chars: &[char],
    mut i: usize,
    mut state: State,
    mut out: Vec<(Range<usize>, Kind)>,
) -> (Vec<(Range<usize>, Kind)>, State) {
    let (open, close) = lang.block.unwrap_or(("<!--", "-->"));
    loop {
        match state {
            State::EmbedTag(mut embed) => {
                let j = scan_attributes(chars, i, &mut embed, &mut out);
                if j >= chars.len() {
                    return (out, State::EmbedTag(embed));
                }
                out.push((j..j + 1, Kind::Keyword));
                // `<script … />`（SVG、Vue）沒有內容
                let empty = j > 0 && chars[j - 1] == '/';
                state = match embed {
                    Some(e) if !empty => State::Embedded(e, Carry::Normal),
                    _ => State::Normal,
                };
                i = j + 1;
                continue;
            }
            State::Embedded(embed, carry) => {
                let end = find_end_tag(chars, i, embed.tag());
                let body = &chars[i..end.unwrap_or(chars.len())];
                let (spans, next) = highlight_chars(embed.language(), body, carry.into());
                out.extend(spans.into_iter().map(|(r, k)| (r.start + i..r.end + i, k)));
                match end {
                    Some(p) => i = p,
                    None => return (out, State::Embedded(embed, next.into())),
                }
                state = State::Normal;
            }
            _ => {}
        }
        if i >= chars.len() {
            return (out, State::Normal);
        }
        if matches_at(chars, i, open) {
            match find_from(chars, i + open.chars().count(), close) {
                Some(p) => {
                    let end = p + close.chars().count();
                    out.push((i..end, Kind::Comment));
                    i = end;
                    continue;
                }
                None => {
                    out.push((i..chars.len(), Kind::Comment));
                    return (out, State::Block);
                }
            }
        }
        if chars[i] == '<'
            && chars
                .get(i + 1)
                .is_some_and(|c| is_ident_start(*c) || matches!(c, '/' | '!' | '?'))
        {
            // 標籤名稱（含 < 與 /）
            let mut j = i + 1;
            if matches!(chars.get(j), Some('/' | '!' | '?')) {
                j += 1;
            }
            while j < chars.len() && (is_ident(chars[j]) || matches!(chars[j], '-' | ':' | '.')) {
                j += 1;
            }
            out.push((i..j, Kind::Keyword));
            if lang.embeds {
                let embed = [Embed::Css, Embed::Js]
                    .into_iter()
                    .find(|e| word_is(&chars[i + 1..j], e.tag()));
                if embed.is_some() {
                    state = State::EmbedTag(embed);
                    i = j;
                    continue;
                }
            }
            j = scan_attributes(chars, j, &mut None, &mut out);
            if j < chars.len() {
                out.push((j..j + 1, Kind::Keyword));
                j += 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
}

/// CSS 裡一段敘述（到 `{`、`;`、`}` 或行尾）是什麼。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CssPart {
    /// 後面接著 `{`。
    Selector,
    /// 到行尾還看不出來：可能是分行寫的選擇器，也可能是上一行的值還沒寫完。
    Unsure,
    /// 屬性名稱，到這個位置為止。
    Property(usize),
    Value,
}

/// 用來分辨 `a:hover` 與 `color:red`、分行寫的選擇器與值。
const HTML_TAGS: &[&str] = &[
    "a", "article", "aside", "body", "button", "code", "dd", "details", "div", "dl", "dt", "em",
    "fieldset", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr",
    "html", "iframe", "img", "input", "label", "li", "main", "nav", "ol", "option", "p", "pre",
    "section", "select", "span", "strong", "summary", "svg", "table", "tbody", "td", "textarea",
    "tfoot", "th", "thead", "tr", "ul", "video",
];

/// 從 `i` 開始的 CSS 名稱（可以有 `-`，也包含 SCSS 的 `$變數`）的結尾；不是名稱就回傳 `i`。
fn css_name_end(chars: &[char], i: usize) -> usize {
    let lead = chars[i..]
        .iter()
        .take_while(|c| matches!(c, '-' | '$'))
        .count();
    match chars.get(i + lead) {
        Some(c) if is_ident_start(*c) => {}
        _ => return i,
    }
    chars[i..]
        .iter()
        .position(|c| !is_ident(*c) && !matches!(c, '-' | '$'))
        .map_or(chars.len(), |n| i + n)
}

fn css_part(lang: &Language, chars: &[char], i: usize) -> CssPart {
    if chars[i] == '@' {
        return CssPart::Value;
    }
    let (mut j, mut depth) = (i, 0usize);
    let end = loop {
        let Some(&c) = chars.get(j) else { break None };
        if let Some((open, close)) = lang.block
            && matches_at(chars, j, open)
        {
            let from = j + open.chars().count();
            j = find_from(chars, from, close).map_or(chars.len(), |p| p + close.chars().count());
            continue;
        }
        match c {
            '"' | '\'' => {
                j = scan_string(chars, j + 1, c).0;
                continue;
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '{' | '}' | ';' if depth == 0 => break Some(c),
            _ => {}
        }
        j += 1;
    };
    if end == Some('{') {
        return CssPart::Selector;
    }
    let name_end = css_name_end(chars, i);
    let colon = name_end
        + chars[name_end..]
            .iter()
            .take_while(|c| c.is_whitespace())
            .count();
    if name_end > i && chars.get(colon) == Some(&':') && chars.get(colon + 1) != Some(&':') {
        let spaced = chars.get(colon + 1).is_none_or(|c| c.is_whitespace());
        let is_tag = HTML_TAGS.iter().any(|t| word_is(&chars[i..name_end], t));
        if end.is_some() || spaced || !is_tag {
            return CssPart::Property(name_end);
        }
    }
    match end {
        None => CssPart::Unsure,
        Some(_) => CssPart::Value,
    }
}

/// CSS：屬性名稱（函式色）、選擇器的類別與 id（型別色）、標籤與 `@規則`（關鍵字色）、數值與色碼。
fn highlight_css(
    lang: &Language,
    chars: &[char],
    mut i: usize,
    mut out: Vec<(Range<usize>, Kind)>,
) -> (Vec<(Range<usize>, Kind)>, State) {
    let mut part = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some((open, close)) = lang.block
            && matches_at(chars, i, open)
        {
            let Some(p) = find_from(chars, i + open.chars().count(), close) else {
                out.push((i..chars.len(), Kind::Comment));
                return (out, State::Block);
            };
            let end = p + close.chars().count();
            out.push((i..end, Kind::Comment));
            i = end;
            continue;
        }
        if matches!(c, '{' | '}' | ';') {
            part = None;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let now = *part.get_or_insert_with(|| css_part(lang, chars, i));
        if let CssPart::Property(end) = now {
            out.push((i..end, Kind::Function));
            part = Some(CssPart::Value);
            i = end;
            continue;
        }
        if lang.quotes.contains(&c) {
            let (end, _) = scan_string(chars, i + 1, c);
            out.push((i..end, Kind::String));
            i = end;
            continue;
        }
        if matches!(c, '@' | '.' | '#') {
            let name_end = css_name_end(chars, i + 1);
            // 色碼：#fff、#1a2b3c
            let hex_end = i
                + 1
                + chars[i + 1..]
                    .iter()
                    .take_while(|c| is_ident(**c) || **c == '-')
                    .count();
            let is_hex = c == '#'
                && now != CssPart::Selector
                && matches!(hex_end - i, 4 | 5 | 7 | 9)
                && chars[i + 1..hex_end].iter().all(char::is_ascii_hexdigit);
            if is_hex {
                out.push((i..hex_end, Kind::Number));
                i = hex_end;
                continue;
            }
            if name_end > i + 1 && (c == '@' || now != CssPart::Value) {
                let kind = if c == '@' { Kind::Keyword } else { Kind::Type };
                out.push((i..name_end, kind));
                i = name_end;
                continue;
            }
        }
        if c.is_ascii_digit() {
            let mut j = i + 1;
            while j < chars.len()
                && (chars[j].is_ascii_alphanumeric()
                    || chars[j] == '%'
                    || (chars[j] == '.' && chars.get(j + 1).is_some_and(char::is_ascii_digit)))
            {
                j += 1;
            }
            out.push((i..j, Kind::Number));
            i = j;
            continue;
        }
        let end = css_name_end(chars, i);
        if end == i {
            i += 1;
            continue;
        }
        let word = &chars[i..end];
        let before = i.checked_sub(1).map(|p| chars[p]);
        if chars.get(end) == Some(&'(') {
            out.push((i..end, Kind::Function));
            i = end;
            // 沒加引號的網址整個當成字串，裡面的 ; 和 // 都不是語法
            if word_is(word, "url") && !matches!(chars.get(end + 1), Some('"' | '\'')) {
                let close = find_from(chars, end + 1, ")").unwrap_or(chars.len());
                if close > end + 1 {
                    out.push((end + 1..close, Kind::String));
                }
                i = close;
            }
            continue;
        }
        let is_tag = match now {
            CssPart::Selector => true,
            CssPart::Unsure => HTML_TAGS.iter().any(|t| word_is(word, t)),
            _ => false,
        };
        if lang.keywords.iter().any(|k| word_is(word, k)) {
            out.push((i..end, Kind::Keyword));
        } else if now != CssPart::Value && before == Some(':') {
            out.push((i..end, Kind::Function));
        } else if is_tag && before != Some('[') {
            out.push((i..end, Kind::Keyword));
        }
        i = end;
    }
    (out, State::Normal)
}
fn highlight_markdown(chars: &[char]) -> Vec<(Range<usize>, Kind)> {
    let mut out = Vec::new();
    let indent = chars.iter().take_while(|c| **c == ' ').count();
    let rest = &chars[indent..];
    if rest.first() == Some(&'#') {
        let hashes = rest.iter().take_while(|c| **c == '#').count();
        if hashes <= 6 && rest.get(hashes).is_none_or(|c| *c == ' ') {
            out.push((indent..chars.len(), Kind::Keyword));
            return out;
        }
    }
    if matches_at(chars, indent, "```") || matches_at(chars, indent, "~~~") {
        out.push((indent..chars.len(), Kind::Comment));
        return out;
    }
    if matches!(rest.first(), Some('-' | '*' | '+')) && rest.get(1) == Some(&' ') {
        out.push((indent..indent + 1, Kind::Keyword));
    }
    // 行內程式碼 `...`
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`'
            && let Some(end) = chars[i + 1..].iter().position(|c| *c == '`')
        {
            out.push((i..i + 1 + end + 1, Kind::String));
            i += end + 2;
            continue;
        }
        i += 1;
    }
    out
}

/// 一行裡每個字元的種類（長度等於字元數）。
pub fn kinds_of(lang: &Language, line: &str, state: State) -> Vec<Kind> {
    let n = line.chars().count();
    let mut kinds = vec![Kind::Plain; n];
    for (range, kind) in highlight_line(lang, line, state).0 {
        for k in kinds.iter_mut().take(range.end.min(n)).skip(range.start) {
            *k = kind;
        }
    }
    kinds
}

/// 這個 crate 用到的所有介面字串（中文原文）。翻譯表在各個應用程式裡，
/// 用這份清單檢查翻譯有沒有缺漏。
pub const STRINGS: &[&str] = &[
    "{key} 要寫 true 或 false，不是「{value}」",
    "有 interpolation_in 但缺少 interpolation",
    "缺少 extensions",
    "缺少 name",
    "第 {} 行：不認得的設定「{}」",
    "第 {} 行：需要「鍵 = 值」",
    "第 {} 行：block_comment 要寫「開頭, 結尾」兩項",
    "第 {} 行：indent 只能是 none、brace、python",
    "第 {} 行：interpolation 要寫「開頭, 結尾」兩項，例如 {}",
    "第 {} 行：mode 只能是 code、markup、markdown、css、config",
    "第 {} 行：wrap 只能是 align、hang",
    "無法讀取語言檔 {label}",
    "語言檔 {label} 有誤，已略過：{e}",
    "interpolation_in 只能是 backtick、double、fstring，不是「{other}」",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// 內建的語言，不受使用者語言影響。
    fn builtin(stem: &str) -> &'static Language {
        let i = BUILTIN_FILES.iter().position(|(s, _)| *s == stem);
        &BUILTIN[i.expect(stem)].1
    }

    /// `languages/` 的檔案都有列進來、都能解析，副檔名也不互相搶。
    #[test]
    fn builtin_files_are_complete_and_do_not_overlap() {
        assert_eq!(BUILTIN.len(), BUILTIN_FILES.len());
        let on_disk = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/languages"))
            .unwrap()
            .count();
        assert_eq!(
            on_disk,
            BUILTIN_FILES.len(),
            "languages/ 裡有沒列進來的檔案"
        );
        let mut exts: Vec<&String> = BUILTIN.iter().flat_map(|(e, _)| e).collect();
        let total = exts.len();
        exts.sort();
        exts.dedup();
        assert_eq!(exts.len(), total, "同一個副檔名不能屬於兩種內建語言");
    }

    #[test]
    fn extensions_can_match_the_start_of_a_file_name() {
        let (exts, _) = parse_language("name = A\nextensions = .x, .Env.*, *").unwrap();
        assert_eq!(exts, vec!["x", ".env.*", "*"]);
        let langs = [(exts.as_slice(), builtin("config"))];
        let hit = |n: &str| pick(langs.iter().copied(), n).is_some();
        assert!(hit(".env.local") && hit("a.x"));
        assert!(!hit("env.local") && !hit("other"), "單獨的 * 不算數");
        // 有副檔名符合的語言優先
        assert_eq!(language_for_name(".env.json").map(|l| l.name), Some("JSON"));
    }

    #[test]
    fn user_language_can_use_css_char_literals_and_embeds() {
        let lang = |t: &str| {
            parse_language(&format!("name = A\nextensions = a\n{t}"))
                .unwrap()
                .1
        };
        let r = kinds(&lang("mode = css"), "p { color: #fff }");
        assert!(r.contains(&("color".into(), Kind::Function)), "{r:?}");
        let r = kinds(&lang("char_literals = true"), "f<'a>('x', \"s\")");
        let strings: Vec<_> = r.iter().filter(|(_, k)| *k == Kind::String).collect();
        assert_eq!(strings.len(), 2, "{r:?}");
        let state = |t: &str| highlight_line(&lang(t), "<style>", State::Normal).1;
        assert_eq!(state("mode = markup"), State::Normal);
        assert_eq!(
            state("mode = markup\nembeds = true"),
            State::Embedded(Embed::Css, Carry::Normal)
        );
    }

    fn kinds(lang: &Language, line: &str) -> Vec<(String, Kind)> {
        let chars: Vec<char> = line.chars().collect();
        highlight_line(lang, line, State::Normal)
            .0
            .into_iter()
            .map(|(r, k)| (chars[r].iter().collect(), k))
            .collect()
    }

    #[test]
    fn language_is_picked_by_extension() {
        let p = |s: &str| language_for(Some(Path::new(s))).map(|l| l.name);
        assert_eq!(p("a/main.rs"), Some("Rust"));
        assert_eq!(p("X.PY"), Some("Python"));
        assert_eq!(p("index.html"), Some("HTML/XML"));
        assert_eq!(p("notes.txt"), None);
        assert_eq!(p("Makefile"), None);
        assert!(language_for(None).is_none());
    }

    #[test]
    fn dotenv_and_friends_use_the_config_highlighting() {
        let p = |s: &str| language_for(Some(Path::new(s))).map(|l| l.name);
        for n in [
            ".env",
            ".env.local",
            ".env.production",
            ".env.example",
            ".ENV.Example",
            "prod.env",
            ".flaskenv",
            ".editorconfig",
            ".gitconfig",
            ".gitattributes",
            ".npmrc",
            ".dockerignore",
        ] {
            assert_eq!(p(n), Some("設定檔"), "{n}");
        }
        assert_eq!(p(".envrc"), Some("Shell"));
        assert_eq!(p("environment.txt"), None);
        let r = kinds(builtin("config"), "API_KEY=\"abc\" # note");
        assert!(r.contains(&("API_KEY".into(), Kind::Function)));
        assert!(r.contains(&("\"abc\"".into(), Kind::String)));
        assert!(r.contains(&("# note".into(), Kind::Comment)));
    }

    #[test]
    fn rust_tokens() {
        let r = kinds(
            builtin("rust"),
            r#"let x: Vec<u8> = foo("hi", 42); // note"#,
        );
        assert!(r.contains(&("let".into(), Kind::Keyword)));
        assert!(r.contains(&("Vec".into(), Kind::Type)));
        assert!(r.contains(&("foo".into(), Kind::Function)));
        assert!(r.contains(&("\"hi\"".into(), Kind::String)));
        assert!(r.contains(&("42".into(), Kind::Number)));
        assert!(r.contains(&("// note".into(), Kind::Comment)));
    }

    #[test]
    fn rust_lifetimes_are_not_strings_but_char_literals_are() {
        let r = kinds(builtin("rust"), "fn f<'a>(x: &'a str) -> char { 'x' }");
        assert!(r.contains(&("'x'".into(), Kind::String)));
        assert!(
            !r.iter()
                .any(|(t, k)| *k == Kind::String && t.contains("'a")),
            "{r:?}"
        );
        let r = kinds(builtin("rust"), r"let n = '\n'; let s = '\'';");
        assert!(r.contains(&(r"'\n'".into(), Kind::String)));
    }

    #[test]
    fn keywords_inside_strings_and_comments_stay_plain() {
        let r = kinds(builtin("rust"), r#"let s = "fn if"; // for while"#);
        assert_eq!(
            r.iter().filter(|(_, k)| *k == Kind::Keyword).count(),
            1,
            "{r:?}"
        );
    }

    #[test]
    fn string_escapes_do_not_end_the_string() {
        let r = kinds(builtin("rust"), r#"let s = "a\"b"; let t = 1;"#);
        assert!(r.contains(&(r#""a\"b""#.into(), Kind::String)));
        assert!(r.contains(&("1".into(), Kind::Number)));
    }

    #[test]
    fn block_comments_carry_across_lines() {
        let (spans, st) = highlight_line(builtin("rust"), "x /* start", State::Normal);
        assert_eq!(st, State::Block);
        assert_eq!(spans, vec![(2..10, Kind::Comment)]);
        let (spans, st) = highlight_line(builtin("rust"), "still inside", State::Block);
        assert_eq!((spans, st), (vec![(0..12, Kind::Comment)], State::Block));
        let (spans, st) = highlight_line(builtin("rust"), "end */ let", State::Block);
        assert_eq!(st, State::Normal);
        assert_eq!(spans[0], (0..6, Kind::Comment));
        assert!(
            spans
                .iter()
                .any(|(r, k)| *r == (7..10) && *k == Kind::Keyword)
        );
    }

    #[test]
    fn python_triple_quotes_and_hash_comments() {
        let (spans, st) = highlight_line(builtin("python"), "x = \"\"\"doc", State::Normal);
        assert_eq!(st, State::Triple('"'));
        assert!(spans.contains(&(4..10, Kind::String)));
        let (_, st) = highlight_line(builtin("python"), "end\"\"\" + 1", State::Triple('"'));
        assert_eq!(st, State::Normal);
        let r = kinds(builtin("python"), "def f(x): # hi");
        assert!(r.contains(&("def".into(), Kind::Keyword)));
        assert!(r.contains(&("# hi".into(), Kind::Comment)));
    }

    #[test]
    fn javascript_template_strings_span_lines() {
        let (_, st) = highlight_line(builtin("javascript"), "const a = `one", State::Normal);
        assert_eq!(st, State::InterpStr('`'));
        let (spans, st) = highlight_line(builtin("javascript"), "two` + 3", State::InterpStr('`'));
        assert_eq!(st, State::Normal);
        assert_eq!(spans[0], (0..4, Kind::String));
    }

    #[test]
    fn template_string_expressions_are_code() {
        let r = kinds(builtin("javascript"), "`a ${x + 1} b`");
        assert_eq!(
            r,
            vec![
                ("`a ${".to_string(), Kind::String),
                ("1".to_string(), Kind::Number),
                ("} b`".to_string(), Kind::String),
            ]
        );
        let r = kinds(builtin("javascript"), "`${ if (f(a)) { 1 } }` + 2");
        assert!(r.contains(&("if".into(), Kind::Keyword)));
        assert!(r.contains(&("f".into(), Kind::Function)), "{r:?}");
        assert!(
            r.contains(&("2".into(), Kind::Number)),
            "運算式結束後回到程式碼：{r:?}"
        );
    }

    #[test]
    fn expressions_can_hold_strings_and_nested_templates() {
        // 字串裡的 } 不算運算式結尾；巢狀樣板字串也要配對
        let r = kinds(builtin("javascript"), "`${ a ? \"}\" : `y${z}` } tail` + 7");
        assert!(r.contains(&("\"}\"".into(), Kind::String)), "{r:?}");
        assert!(r.contains(&("7".into(), Kind::Number)), "{r:?}");
        let tail = r
            .iter()
            .find(|(t, _)| t.ends_with("tail`"))
            .expect("結尾的字串色");
        assert_eq!(tail.1, Kind::String);
    }

    #[test]
    fn expressions_continue_across_lines() {
        let (spans, st) = highlight_line(builtin("javascript"), "const s = `v ${", State::Normal);
        assert_eq!(st, State::InterpExpr('`'));
        assert_eq!(spans.last().unwrap().1, Kind::String);
        let (spans, st) = highlight_line(
            builtin("javascript"),
            "  foo(1)} end`; let",
            State::InterpExpr('`'),
        );
        assert_eq!(st, State::Normal);
        let r = kinds(builtin("javascript"), "foo(1)}"); // 只是確認運算式的 foo 會是函式
        assert!(r.iter().any(|(t, k)| t == "foo" && *k == Kind::Function));
        assert!(spans.iter().any(|(_, k)| *k == Kind::Function));
        assert!(
            spans.iter().any(|(_, k)| *k == Kind::Keyword),
            "後面的 let 回到程式碼"
        );
        // 運算式整行都沒結束：維持在運算式裡
        let (_, st) = highlight_line(
            builtin("javascript"),
            "  still going",
            State::InterpExpr('`'),
        );
        assert_eq!(st, State::InterpExpr('`'));
    }

    #[test]
    fn python_fstrings_color_expressions_but_plain_strings_do_not() {
        let r = kinds(builtin("python"), r#"print(f"n={len(x)} {{lit}}", "{no}")"#);
        assert!(r.contains(&("len".into(), Kind::Function)), "{r:?}");
        // 沒有 f 前綴的字串、與跳脫的 {{ }}，整段都是字串
        assert!(r.contains(&("\"{no}\"".into(), Kind::String)), "{r:?}");
        assert!(
            r.iter()
                .any(|(t, k)| t.contains("{{lit}}") && *k == Kind::String),
            "{r:?}"
        );
        let r = kinds(builtin("python"), "x = rf'{a + 1}'");
        assert!(
            r.contains(&("1".into(), Kind::Number)),
            "rf 前綴也算：{r:?}"
        );
        let r = kinds(builtin("python"), "x = self'{a + 1}'"); // 前面是識別字：不是前綴
        assert!(!r.contains(&("1".into(), Kind::Number)), "{r:?}");
        // f-string 到行尾沒結束也不會卡在字串狀態
        let (_, st) = highlight_line(builtin("python"), "x = f\"abc {y", State::Normal);
        assert_eq!(st, State::InterpExpr('"'));
        let (_, st) = highlight_line(builtin("python"), "z}\"", State::InterpExpr('"'));
        assert_eq!(st, State::Normal);
    }

    #[test]
    fn shell_double_quotes_interpolate_single_quotes_do_not() {
        // 雙引號裡 ${…} 的內容是程式碼（if 是關鍵字），單引號整段都是字串
        let r = kinds(builtin("shell"), "echo \"${if} x\" '${if}'");
        assert_eq!(
            r.iter().filter(|(_, k)| *k == Kind::Keyword).count(),
            1,
            "{r:?}"
        );
        assert!(r.contains(&("'${if}'".into(), Kind::String)), "{r:?}");
    }

    #[test]
    fn user_language_can_declare_interpolation() {
        let base = "name = Rb\nextensions = rb\nquotes = \", '\nkeywords = if end\n";
        let (_, lang) = parse_language(&format!(
            "{base}interpolation = #{{, }}\ninterpolation_in = double\n"
        ))
        .unwrap();
        let r = kinds(&lang, "\"a #{if} b\" '#{if}'");
        assert!(r.contains(&("if".into(), Kind::Keyword)), "{r:?}");
        assert!(r.contains(&("'#{if}'".into(), Kind::String)), "{r:?}");
        let err = |t: &str| parse_language(&format!("{base}{t}")).err().unwrap();
        assert!(err("interpolation = ${").contains("interpolation"));
        assert!(err("interpolation = ${, }\ninterpolation_in = weird").contains("weird"));
        assert!(err("interpolation_in = double").contains("interpolation"));
    }

    fn name_of(head: &str) -> Option<&'static str> {
        detect(head).map(|l| l.name)
    }

    #[test]
    fn content_detection_for_unnamed_documents() {
        assert_eq!(name_of("#!/usr/bin/env python3\nprint(1)"), Some("Python"));
        assert_eq!(name_of("#!/bin/bash\necho hi"), Some("Shell"));
        assert_eq!(
            name_of("#!/usr/bin/env node"),
            Some("JavaScript/TypeScript")
        );
        assert_eq!(name_of("#!/usr/bin/perl"), None, "不認得的直譯器不亂猜");
        assert_eq!(name_of("\u{feff}  <!DOCTYPE html>\n<p>"), Some("HTML/XML"));
        assert_eq!(name_of("<?xml version=\"1.0\"?>"), Some("HTML/XML"));
        assert_eq!(name_of("<div>hello</div>"), Some("HTML/XML"));
        assert_eq!(name_of("{\n  \"a\": 1\n}"), Some("JSON"));
        assert_eq!(name_of("[1, 2, 3]"), Some("JSON"));
        assert_eq!(name_of("[{\"a\":1}]"), Some("JSON"));
        assert_eq!(name_of("[section]\nkey = 1"), None, "ini 的區段不是 JSON");
        assert_eq!(name_of("{ not json"), None);
        assert_eq!(name_of("just some notes"), None);
        assert_eq!(name_of(""), None);
        // <?php 要有對應的自訂語言才認得（內建沒有 PHP）
        assert_eq!(
            name_of("<?php echo 1;"),
            language_for_name("x.php").map(|l| l.name)
        );
    }

    #[test]
    fn language_list_has_unique_names_and_every_name_resolves() {
        let all = all_languages();
        assert!(all.len() >= 14);
        let mut names: Vec<_> = all.iter().map(|l| l.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all.len(), "名稱不能重複");
        for l in &all {
            assert_eq!(language_named(l.name).map(|x| x.name), Some(l.name));
        }
        assert_eq!(language_named("Rust").unwrap().line_comment(), Some("//"));
        assert_eq!(language_named("Python").unwrap().line_comment(), Some("#"));
        assert_eq!(language_named("CSS").unwrap().line_comment(), None);
    }

    #[test]
    fn numbers_need_a_word_boundary() {
        let r = kinds(builtin("rust"), "let a1 = 0x1F + 3.5 + x2;");
        assert!(r.contains(&("0x1F".into(), Kind::Number)));
        assert!(r.contains(&("3.5".into(), Kind::Number)));
        assert!(!r.iter().any(|(t, _)| t == "1" || t == "2"), "{r:?}");
    }

    #[test]
    fn cjk_text_is_indexed_by_characters_not_bytes() {
        let r = kinds(builtin("rust"), r#"let 名稱 = "你好"; // 註解"#);
        assert!(r.contains(&(r#""你好""#.into(), Kind::String)));
        assert!(r.contains(&("// 註解".into(), Kind::Comment)));
        let ks = kinds_of(builtin("rust"), r#"a "你好" b"#, State::Normal);
        assert_eq!(ks.len(), 8);
        assert_eq!(ks[2], Kind::String);
        assert_eq!(ks[5], Kind::String);
        assert_eq!(ks[7], Kind::Plain);
    }

    #[test]
    fn sql_is_case_insensitive() {
        let r = kinds(builtin("sql"), "SeLeCt * From t WHERE x = 1 -- c");
        assert_eq!(
            r.iter().filter(|(_, k)| *k == Kind::Keyword).count(),
            3,
            "{r:?}"
        );
        assert!(r.contains(&("-- c".into(), Kind::Comment)));
    }

    #[test]
    fn markup_tags_attributes_and_comments() {
        let r = kinds(builtin("html"), r#"<div class="a">text</div> <!-- c -->"#);
        assert!(r.contains(&("<div".into(), Kind::Keyword)));
        assert!(r.contains(&("class".into(), Kind::Function)));
        assert!(r.contains(&("\"a\"".into(), Kind::String)));
        assert!(r.contains(&("</div".into(), Kind::Keyword)));
        assert!(r.contains(&("<!-- c -->".into(), Kind::Comment)));
        let (_, st) = highlight_line(builtin("html"), "<!-- open", State::Normal);
        assert_eq!(st, State::Block);
    }

    /// 逐行接著分詞，回傳每一行的結果與最後的狀態。
    fn lines(lang: &Language, text: &str) -> (Vec<Vec<(String, Kind)>>, State) {
        let mut state = State::Normal;
        let mut all = Vec::new();
        for line in text.lines() {
            let chars: Vec<char> = line.chars().collect();
            let (spans, next) = highlight_line(lang, line, state);
            let ordered = spans.windows(2).all(|w| w[0].0.end <= w[1].0.start);
            assert!(ordered, "範圍要由左到右、不重疊：{line} {spans:?}");
            all.push(
                spans
                    .into_iter()
                    .map(|(r, k)| (chars[r].iter().collect(), k))
                    .collect(),
            );
            state = next;
        }
        (all, state)
    }

    fn has(line: &[(String, Kind)], text: &str, kind: Kind) -> bool {
        line.iter().any(|(t, k)| t == text && *k == kind)
    }

    #[test]
    fn html_colors_embedded_css_and_javascript() {
        let _registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let (r, st) = lines(
            builtin("html"),
            "<style>\n  .box { color: #fff; }\n  /* 還沒\n  完 */ p { margin: 0 }\n</style>\n\
             <SCRIPT>\n  const a = `x ${b}\n  y`; // </div>\n  let s = \"<p>\";</Script><b>let</b>",
        );
        assert_eq!(st, State::Normal);
        assert!(has(&r[1], ".box", Kind::Type), "{r:?}");
        assert!(has(&r[1], "color", Kind::Function), "{r:?}");
        assert!(has(&r[1], "#fff", Kind::Number), "{r:?}");
        assert!(has(&r[2], "/* 還沒", Kind::Comment), "{r:?}");
        assert!(has(&r[3], "  完 */", Kind::Comment), "{r:?}");
        assert!(has(&r[3], "margin", Kind::Function), "{r:?}");
        assert!(has(&r[4], "</style", Kind::Keyword), "{r:?}");
        assert!(has(&r[6], "const", Kind::Keyword), "{r:?}");
        assert!(has(&r[7], "  y`", Kind::String), "{r:?}");
        assert!(has(&r[7], "// </div>", Kind::Comment), "{r:?}");
        assert!(has(&r[8], "\"<p>\"", Kind::String), "{r:?}");
        assert!(has(&r[8], "</Script", Kind::Keyword), "{r:?}");
        let lets = r[8].iter().filter(|(t, _)| t == "let").count();
        assert_eq!(lets, 1, "標籤外的文字不上色：{r:?}");
    }

    #[test]
    fn embedded_code_ends_at_the_end_tag_whatever_is_open() {
        let _registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        for text in [
            "<script>/* open</script>",
            "<script>`open\n</script >",
            "<style>/* open\n</style>",
            "<script src='a.js'></script>",
            "<script src='a.js' />",
        ] {
            assert_eq!(lines(builtin("html"), text).1, State::Normal, "{text}");
        }
        let (_, st) = lines(builtin("html"), "<script>\n</scripts>");
        assert_eq!(st, State::Embedded(Embed::Js, Carry::Normal));
    }

    #[test]
    fn script_type_decides_the_embedded_language() {
        let _registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let embedded = |text: &str| match lines(builtin("html"), text).1 {
            State::Embedded(e, _) => Some(e),
            _ => None,
        };
        assert_eq!(embedded("<script type=module>"), Some(Embed::Js));
        assert_eq!(embedded("<script type='text/javascript'>"), Some(Embed::Js));
        assert_eq!(
            embedded("<script type=\"application/ld+json\">"),
            Some(Embed::Json)
        );
        assert_eq!(embedded("<script type=\"text/x-template\">"), None);
        assert_eq!(embedded("<style type=\"text/css\">"), Some(Embed::Css));
        // 屬性分行寫
        assert_eq!(embedded("<script\n  defer\n>"), Some(Embed::Js));
        assert_eq!(
            embedded("<script\n  type=\"importmap\"\n>"),
            Some(Embed::Json)
        );
    }

    #[test]
    fn xml_style_elements_are_not_css() {
        let xml = language_for_name("styles.xml").unwrap();
        let (r, st) = lines(xml, "<style name=\"A\">\n<item name=\"b\">1</item>");
        assert_eq!(st, State::Normal);
        assert!(has(&r[1], "<item", Kind::Keyword), "{r:?}");
    }

    #[test]
    fn css_properties_selectors_and_values() {
        let r = kinds(
            builtin("css"),
            "a:hover, #nav > li.on { color:red; width: calc(1.5em + 50%) }",
        );
        for (text, kind) in [
            ("a", Kind::Keyword),
            ("hover", Kind::Function),
            ("#nav", Kind::Type),
            ("li", Kind::Keyword),
            (".on", Kind::Type),
            ("color", Kind::Function),
            ("width", Kind::Function),
            ("calc", Kind::Function),
            ("1.5em", Kind::Number),
            ("50%", Kind::Number),
        ] {
            assert!(has(&r, text, kind), "{text} {r:?}");
        }
        assert!(!r.iter().any(|(t, _)| t == "red"), "{r:?}");
        let r = kinds(builtin("css"), "@media (max-width: 600px) {");
        assert!(has(&r, "@media", Kind::Keyword), "{r:?}");
        assert!(has(&r, "600px", Kind::Number), "{r:?}");
        let r = kinds(builtin("css"), "  --main-color: #1a2b3c !important;");
        assert!(has(&r, "--main-color", Kind::Function), "{r:?}");
        assert!(has(&r, "#1a2b3c", Kind::Number), "{r:?}");
        assert!(has(&r, "important", Kind::Keyword), "{r:?}");
        let r = kinds(
            builtin("css"),
            "background: url(data:image/png;base64,AA//B=) no-repeat;",
        );
        assert!(
            has(&r, "data:image/png;base64,AA//B=", Kind::String),
            "{r:?}"
        );
        // 分行寫的選擇器與值
        assert!(has(&kinds(builtin("css"), "h1,"), "h1", Kind::Keyword));
        assert!(has(&kinds(builtin("css"), "a:hover,"), "a", Kind::Keyword));
        assert!(kinds(builtin("css"), "  Helvetica,").is_empty());
        assert!(has(
            &kinds(builtin("css"), "  #fff 10%,"),
            "#fff",
            Kind::Number
        ));
    }

    #[test]
    fn markdown_headings_fences_and_inline_code() {
        assert_eq!(
            kinds(builtin("markdown"), "## Title"),
            vec![("## Title".into(), Kind::Keyword)]
        );
        assert_eq!(
            kinds(builtin("markdown"), "```rust"),
            vec![("```rust".into(), Kind::Comment)]
        );
        let r = kinds(builtin("markdown"), "- use `cargo` now");
        assert!(r.contains(&("-".into(), Kind::Keyword)));
        assert!(r.contains(&("`cargo`".into(), Kind::String)));
        assert!(
            kinds(builtin("markdown"), "#hashtag").is_empty(),
            "# 後面沒有空白不是標題"
        );
    }

    #[test]
    fn config_files_sections_keys_and_url_hashes() {
        let r = kinds(builtin("config"), "[package]");
        assert_eq!(r, vec![("[package]".into(), Kind::Type)]);
        let r = kinds(builtin("config"), "name = \"x\" # trailing");
        assert!(r.contains(&("name".into(), Kind::Function)));
        assert!(r.contains(&("# trailing".into(), Kind::Comment)));
        let r = kinds(builtin("config"), "url = http://a/b#frag");
        assert!(!r.iter().any(|(_, k)| *k == Kind::Comment), "{r:?}");
        assert_eq!(
            kinds(builtin("config"), "# whole line"),
            vec![("# whole line".into(), Kind::Comment)]
        );
        let r = kinds(builtin("config"), "enabled: true");
        assert!(r.contains(&("true".into(), Kind::Keyword)));
    }

    #[test]
    fn json_keys_values_and_keywords() {
        let r = kinds(builtin("json"), r#"{"a": [1, true, null, "x"]}"#);
        assert_eq!(r.iter().filter(|(_, k)| *k == Kind::String).count(), 2);
        assert_eq!(r.iter().filter(|(_, k)| *k == Kind::Keyword).count(), 2);
        assert!(r.contains(&("1".into(), Kind::Number)));
    }

    const PHP_CONF: &str = "\
# 範例
name = Zed
extensions = .ZZ, zzfile
line_comment = //, #
block_comment = /*, */
quotes = \", '
keywords = if else
keywords = while, return
capital_types = true
";

    #[test]
    fn parses_a_user_language_file() {
        let (exts, lang) = parse_language(PHP_CONF).unwrap();
        assert_eq!(exts, vec!["zz", "zzfile"], "副檔名去掉開頭的點並轉小寫");
        assert_eq!(lang.name, "Zed");
        assert_eq!(lang.line_comments, &["//", "#"]);
        assert_eq!(lang.block, Some(("/*", "*/")));
        assert_eq!(lang.quotes, &['"', '\'']);
        assert_eq!(
            lang.keywords,
            &["if", "else", "while", "return"],
            "多行 keywords 會合併"
        );
        assert!(lang.capital_types);
        let r = kinds(&lang, "if foo(Bar, \"s\") # c");
        assert!(r.contains(&("if".into(), Kind::Keyword)));
        assert!(r.contains(&("foo".into(), Kind::Function)));
        assert!(r.contains(&("Bar".into(), Kind::Type)));
        assert!(r.contains(&("# c".into(), Kind::Comment)));
    }

    #[test]
    fn bad_user_language_files_report_what_is_wrong() {
        let err = |t: &str| parse_language(t).err().unwrap();
        assert!(err("extensions = a").contains("name"));
        assert!(err("name = A").contains("extensions"));
        assert!(err("name = A\nextensions = a\nbogus = 1").contains("bogus"));
        assert!(err("name = A\nextensions = a\nmode = fancy").contains("mode"));
        assert!(err("name = A\nextensions = a\nblock_comment = /*").contains("block_comment"));
        assert!(err("name = A\nextensions = a\ncapital_types = maybe").contains("true"));
        assert!(err("name = A\nextensions = a\njust words").contains("第 3 行"));
    }

    /// 會改全域使用者語言登錄表的測試要輪流跑（平行跑會互相蓋掉對方載入的語言）。
    static REGISTRY: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn user_languages_load_from_a_folder_and_win_over_builtin() {
        let _lock = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("feditor-syntax-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("zed.conf"), PHP_CONF).unwrap();
        // 蓋掉內建的 .lua，再放一個壞檔與一個非 .conf 的檔案
        std::fs::write(
            dir.join("lua.conf"),
            "name = MyLua\nextensions = lua\nkeywords = foo\n",
        )
        .unwrap();
        std::fs::write(dir.join("broken.conf"), "name = X").unwrap();
        std::fs::write(dir.join("readme.txt"), "ignored").unwrap();
        let messages = load_user_languages(std::slice::from_ref(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(messages.len(), 1, "只有壞檔會有訊息：{messages:?}");
        assert!(messages[0].contains("broken.conf"));
        let p = |s: &str| language_for(Some(Path::new(s))).map(|l| l.name);
        assert_eq!(p("a.zz"), Some("Zed"));
        assert_eq!(p("ZZFILE"), Some("Zed"), "完整檔名也可以");
        assert_eq!(p("x.lua"), Some("MyLua"), "自訂語言優先於內建");
        assert_eq!(p("x.rs"), Some("Rust"));
    }

    /// 重新載入（`feditor install syntax` 裝好之後）：新增的馬上認得、改過的換成新內容、刪掉的不再有，
    /// 沒變的沿用同一份語言（不重複洩漏）。全域登錄表只有這個測試會改，所以放在同一個測試裡依序做。
    #[test]
    fn user_languages_can_be_reloaded_without_restarting() {
        let _lock = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        let dir =
            std::env::temp_dir().join(format!("feditor-syntax-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = |s: &str| language_for(Some(Path::new(s))).map(|l| l.name);
        let by = |s: &str| language_for(Some(Path::new(s))).map(|l| l as *const Language);

        std::fs::write(
            dir.join("a.conf"),
            "name = Alpha\nextensions = reloadaa\nkeywords = one\n",
        )
        .unwrap();
        assert!(load_user_languages(std::slice::from_ref(&dir)).is_empty());
        assert_eq!(p("x.reloadaa"), Some("Alpha"));
        assert_eq!(p("x.reloadbb"), None);
        let alpha = by("x.reloadaa");

        // 新增一個語言檔：新的馬上認得，沒動的 Alpha 還是同一份（沒有重新洩漏）
        std::fs::write(dir.join("b.conf"), "name = Beta\nextensions = reloadbb\n").unwrap();
        assert!(load_user_languages(std::slice::from_ref(&dir)).is_empty());
        assert_eq!(p("x.reloadbb"), Some("Beta"));
        assert_eq!(by("x.reloadaa"), alpha, "內容沒變的語言沿用同一份");
        assert!(all_languages().iter().any(|l| l.name == "Beta"));

        // 改了內容：換成新的
        std::fs::write(dir.join("a.conf"), "name = Alpha2\nextensions = reloadaa\n").unwrap();
        load_user_languages(std::slice::from_ref(&dir));
        assert_eq!(p("x.reloadaa"), Some("Alpha2"));

        // 刪掉：不再認得；壞掉的檔案只留訊息，其他照常
        std::fs::remove_file(dir.join("b.conf")).unwrap();
        std::fs::write(dir.join("bad.conf"), "name = X").unwrap();
        let messages = load_user_languages(std::slice::from_ref(&dir));
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(p("x.reloadbb"), None);
        assert_eq!(p("x.reloadaa"), Some("Alpha2"));
        assert!(!all_languages().iter().any(|l| l.name == "Beta"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod dotfile_tests {
    use super::*;

    #[test]
    fn shell_rc_files_without_extension_are_shell() {
        for n in [
            ".zshrc",
            ".bashrc",
            ".zprofile",
            ".bash_profile",
            ".profile",
            ".zshenv",
            "zshrc",
        ] {
            assert_eq!(language_for_name(n).map(|l| l.name), Some("Shell"), "{n}");
        }
    }
}

#[cfg(test)]
mod strings_tests {
    #[test]
    fn strings_lists_every_translatable_literal_in_this_crate() {
        let source = include_str!("lib.rs");
        let body = source.split("#[cfg(test)]").next().unwrap();
        let mut used = std::collections::BTreeSet::new();
        for line in body.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for call in ["t(\"", "tf!(\""] {
                for (at, _) in line.match_indices(call) {
                    // 前面是英數字代表只是別的函式名稱結尾（例如 expect(）
                    let boundary = line[..at]
                        .chars()
                        .next_back()
                        .is_none_or(|c| !c.is_alphanumeric() && c != '_');
                    if let (true, Some(key)) = (boundary, line[at + call.len()..].split('"').next())
                    {
                        used.insert(key);
                    }
                }
            }
        }
        // `tf!(` 換行寫的情形：字串在下一行
        let mut lines = body.lines().map(str::trim);
        while let Some(line) = lines.next() {
            if line.ends_with("tf!(")
                && let Some(key) = lines.next().and_then(|l| l.strip_prefix('"'))
            {
                used.insert(key.split('"').next().unwrap());
            }
        }
        let listed: std::collections::BTreeSet<&str> = super::STRINGS.iter().copied().collect();
        assert_eq!(used, listed);
    }
}

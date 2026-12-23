//! 翻譯掛鉤：egui-kit 的介面字串一律以中文原文當 key，翻譯表留在各個應用程式。
//! 應用程式啟動時用 [`set_translator`] 接上自己的查表函式；沒接就原樣顯示中文。

use std::sync::OnceLock;

type Translator = fn(&'static str) -> &'static str;

static TRANSLATOR: OnceLock<Translator> = OnceLock::new();

/// 接上應用程式的翻譯函式。只有第一次呼叫有效；函式本身可以依目前語言回傳不同結果。
pub fn set_translator(f: Translator) {
    let _ = TRANSLATOR.set(f);
}

pub fn t(zh: &'static str) -> &'static str {
    TRANSLATOR.get().map_or(zh, |f| f(zh))
}

/// 把範本裡的 `{名稱}` 換成對應的值。沒有對應的名稱就原樣保留。
pub fn fill(template: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 依序把範本裡的 `{}` 換成 `args`。多出來的 `{}` 原樣保留。
pub fn fill_positional(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = args.iter();
    let mut rest = template;
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        match next.next() {
            Some(v) => out.push_str(v),
            None => out.push_str("{}"),
        }
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// 有參數的介面字串：`tf!("已取代 {n} 筆", n = count)` 或 `tf!("「{}」已儲存", name)`。
#[macro_export]
macro_rules! tf {
    ($zh:literal $(, $k:ident = $v:expr)+ $(,)?) => {
        $crate::fill($crate::t($zh), &[$((stringify!($k), ($v).to_string())),+])
    };
    ($zh:literal, $($v:expr),+ $(,)?) => {
        $crate::fill_positional($crate::t($zh), &[$(($v).to_string()),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_translator_text_is_unchanged_and_placeholders_are_filled() {
        assert_eq!(t("取消"), "取消");
        assert_eq!(tf!("已取代 {n} 筆", n = 3), "已取代 3 筆");
        assert_eq!(fill("{missing} 與 {n", &[]), "{missing} 與 {n");
    }
}

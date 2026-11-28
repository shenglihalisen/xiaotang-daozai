//! 「自动」往哪个方向翻：文字以中文为主就译成英文，否则译成中文。
//!
//! 一段英文里夹几个中文（人名、括号里的术语）不能把方向翻过去，否则就是把文字
//! 「翻」成它本来就在的语言，回来一模一样。

/// 一个汉字大致抵 1.5 个英文词，所以平均每个英文词至少这么多汉字才算中文。
const HAN_PER_WORD: f64 = 1.5;

/// 一次最多翻这么多字符。
pub const MAX_CHARS: usize = 5000;

/// `auto_target` 的结果：「en」或「zh」。
pub fn auto_target(text: &str) -> &'static str {
    let (han, words) = count_scripts(text);
    let is_chinese = if han == 0 && words == 0 {
        // 只有代码、链接、数字或标点：出现任何汉字就算中文。
        text.chars().any(is_han)
    } else {
        han as f64 >= words as f64 * HAN_PER_WORD
    };
    if is_chinese { "en" } else { "zh" }
}

/// 方向的中文说法，用在窗口标题栏上。
pub fn direction_label(target: &str) -> &'static str {
    if target == "en" { "中 → 英" } else { "英 → 中" }
}

/// 正文里的汉字数与拉丁词数；反引号里的代码、链接和邮箱地址不计，
/// 因为它们在哪种语言里都原样保留。
fn count_scripts(text: &str) -> (usize, usize) {
    let mut prose = String::with_capacity(text.len());
    let mut in_code = false;
    for ch in text.chars() {
        if ch == '`' {
            in_code = !in_code;
            prose.push(' ');
        } else if in_code {
            continue;
        } else if matches!(ch, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FF0F}' | '\u{FF1A}'..='\u{FF20}') {
            // 中文标点紧贴下一个词、中间没有空格，在这里断开，
            // 免得「：」后面的链接把前面的中文一起带走。
            prose.push(' ');
        } else {
            prose.push(ch);
        }
    }

    let (mut han, mut words) = (0, 0);
    for token in prose.split_whitespace().filter(|token| !is_link_or_address(token)) {
        let mut in_word = false;
        for ch in token.chars() {
            if is_han(ch) {
                han += 1;
                in_word = false;
            } else if is_latin_letter(ch) {
                if !in_word {
                    words += 1;
                }
                in_word = true;
            } else {
                in_word = false;
            }
        }
    }
    (han, words)
}

fn is_link_or_address(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || token
            .split_once('@')
            .is_some_and(|(name, domain)| !name.is_empty() && domain.contains('.'))
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic() || (ch.is_alphabetic() && ('\u{00C0}'..='\u{024F}').contains(&ch))
}

fn is_han(ch: char) -> bool {
    matches!(ch,
        '\u{3400}'..='\u{4DBF}'   // 扩展 A
        | '\u{4E00}'..='\u{9FFF}' // 基本区
        | '\u{F900}'..='\u{FAFF}' // 兼容汉字
        | '\u{20000}'..='\u{2EBEF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_texts_go_to_the_other_language() {
        assert_eq!(auto_target("The quick brown fox jumps over the lazy dog."), "zh");
        assert_eq!(auto_target("今天天气很好，我们去公园散步吧。"), "en");
    }

    #[test]
    fn a_long_english_text_with_a_little_chinese_goes_to_chinese() {
        let text = "Our team met with 张伟 from the Shanghai office to review the quarterly \
            roadmap. We agreed to ship the new onboarding flow first, then revisit the \
            pricing page (定价页) once the analytics are in.";
        assert_eq!(auto_target(text), "zh");
        assert_eq!(auto_target("Please call me 小明, thanks!"), "zh");
    }

    #[test]
    fn chinese_with_english_terms_goes_to_english() {
        assert_eq!(auto_target("我在用 React 和 TypeScript 写一个桌面应用。"), "en");
        assert_eq!(auto_target("这个 bug 只在 production environment 里出现"), "en");
    }

    #[test]
    fn code_links_numbers_and_addresses_do_not_count() {
        let text = "请看这个函数 `fn parse(shortcut: &str) -> Option<Binding>` \
            的说明：https://docs.example.com/very/long/english/path?with=query 或者发邮件到 \
            someone@example.com，版本 3.0.1。";
        assert_eq!(auto_target(text), "en");
        assert_eq!(auto_target("See https://例子.cn/文档 for details on the release notes."), "zh");
    }

    #[test]
    fn texts_without_words_fall_back_to_any_chinese() {
        assert_eq!(auto_target("12345 + 67890 = ?"), "zh");
        assert_eq!(auto_target("`代码` 123"), "en");
    }

    #[test]
    fn the_label_matches_the_direction() {
        assert_eq!(direction_label("en"), "中 → 英");
        assert_eq!(direction_label("zh"), "英 → 中");
    }
}

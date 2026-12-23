//! 地域（`Locale`）ごとの、日付の書式と名前。値は JDK 25 の表示に合わせてある。
//! 文字の表示に対応する言語は、日本語と英語だけ

use crate::value::{day_of_week_name, month_name, NativeValue};

/// 指定がないときの地域
pub(crate) const DEFAULT_LOCALE: &str = "ja_JP";

/// 言語の名前（コード、日本語、英語）
const LANGUAGES: [(&str, &str, &str); 21] = [
    ("ja", "日本語", "Japanese"),
    ("en", "英語", "English"),
    ("fr", "フランス語", "French"),
    ("de", "ドイツ語", "German"),
    ("it", "イタリア語", "Italian"),
    ("ko", "韓国語", "Korean"),
    ("zh", "中国語", "Chinese"),
    ("es", "スペイン語", "Spanish"),
    ("pt", "ポルトガル語", "Portuguese"),
    ("ru", "ロシア語", "Russian"),
    ("ar", "アラビア語", "Arabic"),
    ("hi", "ヒンディー語", "Hindi"),
    ("vi", "ベトナム語", "Vietnamese"),
    ("th", "タイ語", "Thai"),
    ("id", "インドネシア語", "Indonesian"),
    ("nl", "オランダ語", "Dutch"),
    ("sv", "スウェーデン語", "Swedish"),
    ("tr", "トルコ語", "Turkish"),
    ("pl", "ポーランド語", "Polish"),
    ("el", "ギリシャ語", "Greek"),
    ("la", "ラテン語", "Latin"),
];

/// 国と地域の名前（コード、日本語、英語）
const COUNTRIES: [(&str, &str, &str); 28] = [
    ("JP", "日本", "Japan"),
    ("US", "アメリカ合衆国", "United States"),
    ("GB", "イギリス", "United Kingdom"),
    ("FR", "フランス", "France"),
    ("DE", "ドイツ", "Germany"),
    ("IT", "イタリア", "Italy"),
    ("KR", "韓国", "South Korea"),
    ("CN", "中国", "China"),
    ("TW", "台湾", "Taiwan"),
    ("CA", "カナダ", "Canada"),
    ("ES", "スペイン", "Spain"),
    ("PT", "ポルトガル", "Portugal"),
    ("BR", "ブラジル", "Brazil"),
    ("AU", "オーストラリア", "Australia"),
    ("NZ", "ニュージーランド", "New Zealand"),
    ("IN", "インド", "India"),
    ("RU", "ロシア", "Russia"),
    ("MX", "メキシコ", "Mexico"),
    ("VN", "ベトナム", "Vietnam"),
    ("TH", "タイ", "Thailand"),
    ("ID", "インドネシア", "Indonesia"),
    ("NL", "オランダ", "Netherlands"),
    ("SE", "スウェーデン", "Sweden"),
    ("CH", "スイス", "Switzerland"),
    ("AT", "オーストリア", "Austria"),
    ("BE", "ベルギー", "Belgium"),
    ("SG", "シンガポール", "Singapore"),
    ("HK", "中華人民共和国香港特別行政区", "Hong Kong SAR China"),
];

/// 言語と国を、`Locale.toString()` の形にする
pub(crate) fn locale_tag(language: &str, country: &str) -> String {
    let separator = if country.is_empty() { "" } else { "_" };
    format!("{language}{separator}{country}")
}

/// `ja-JP`・`ja_JP.UTF-8`・`zh-Hans-CN` などを、`Locale.toString()` の形にする。地域として読めなければ `None`
pub fn parse_locale(text: &str) -> Option<String> {
    let text = text.split(['.', '@']).next().unwrap_or_default();
    let mut parts = text.split(['-', '_']);
    let language = parts.next().filter(|l| matches!(l.len(), 2 | 3) && l.chars().all(|c| c.is_ascii_alphabetic()))?;
    let mut country = String::new();
    for part in parts {
        let is_word = !part.is_empty() && part.len() <= 8 && part.chars().all(|c| c.is_ascii_alphanumeric());
        if !is_word {
            return None;
        }
        if country.is_empty() && part.len() == 2 {
            country = part.to_uppercase();
        }
    }
    Some(locale_tag(&language.to_lowercase(), &country))
}

pub(crate) fn split_locale(locale: &str) -> (&str, &str) {
    locale.split_once('_').unwrap_or((locale, ""))
}

/// 9月を `Sept` と略す地域か
fn has_long_september(locale: &str) -> bool {
    matches!(locale, "en_GB" | "en_AU" | "en_NZ" | "en_IN")
}

/// `DayOfWeek` と `Month` の `getDisplayName`。`width` は 0 が FULL、1 が SHORT、2 が NARROW
pub(crate) fn display_name(value: &NativeValue, width: usize, locale: &str) -> Option<String> {
    let name = title_case(match value {
        NativeValue::DayOfWeek(day) => day_of_week_name(*day),
        NativeValue::Month(month) => month_name(*month),
        _ => return None,
    });
    Some(match (split_locale(locale).0, value) {
        ("ja", NativeValue::DayOfWeek(day)) => {
            let day = "月火水木金土日".chars().nth(usize::from(*day) - 1)?;
            format!("{day}{}", if width == 0 { "曜日" } else { "" })
        }
        ("ja", NativeValue::Month(month)) => format!("{month}{}", if width == 2 { "" } else { "月" }),
        ("", NativeValue::Month(month)) if width == 2 => month.to_string(),
        ("en" | "", _) if width == 2 => name[..1].to_string(),
        ("en", NativeValue::Month(9)) if width == 1 && has_long_september(locale) => "Sept".to_string(),
        ("en", _) if width == 0 => name,
        ("en" | "", _) => name[..3].to_string(),
        _ => return None,
    })
}

/// `MONDAY` を `Monday` にする
pub(crate) fn title_case(name: &str) -> String {
    let (first, rest) = name.split_at(1);
    format!("{first}{}", rest.to_lowercase())
}

/// 午前と午後の表記
pub(crate) fn am_pm(locale: &str) -> Option<[&'static str; 2]> {
    Some(match (split_locale(locale).0, locale) {
        ("ja", _) => ["午前", "午後"],
        (_, "en_CA") => ["a.m.", "p.m."],
        (_, "en_GB" | "en_AU" | "en_NZ" | "en_IN") => ["am", "pm"],
        ("en" | "", _) => ["AM", "PM"],
        _ => return None,
    })
}

/// `FormatStyle` の定数の番号（0 が FULL、3 が SHORT）から、日付と時刻の書式を決める
pub(crate) fn localized_pattern(locale: &str, date: Option<u8>, time: Option<u8>) -> Option<String> {
    let (dates, times, separator) = match locale {
        "ja" | "ja_JP" => (
            ["y年M月d日EEEE", "y年M月d日", "y/MM/dd", "y/MM/dd"],
            ["H時mm分ss秒 zzzz", "H:mm:ss z", "H:mm:ss", "H:mm"],
            " ",
        ),
        "en" | "en_US" => (["EEEE, MMMM d, y", "MMMM d, y", "MMM d, y", "M/d/yy"], TIMES_12, ", "),
        "en_CA" => (["EEEE, MMMM d, y", "MMMM d, y", "MMM d, y", "y-MM-dd"], TIMES_12, ", "),
        "en_AU" => (["EEEE, d MMMM y", "d MMMM y", "d MMM y", "d/M/yy"], TIMES_12, ", "),
        "en_GB" => (["EEEE, d MMMM y", "d MMMM y", "d MMM y", "dd/MM/y"], TIMES_24, ", "),
        "" => (["y MMMM d, EEEE", "y MMMM d", "y MMM d", "y-MM-dd"], TIMES_24, " "),
        _ => return None,
    };
    let parts: Vec<&str> = [
        date.map(|style| dates[usize::from(style)]),
        time.map(|style| times[usize::from(style)]),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(parts.join(separator))
}

/// 時刻と `AM` の間は、改行されない細い空白（U+202F）
const TIMES_12: [&str; 4] = ["h:mm:ss\u{202f}a zzzz", "h:mm:ss\u{202f}a z", "h:mm:ss\u{202f}a", "h:mm\u{202f}a"];
const TIMES_24: [&str; 4] = ["HH:mm:ss zzzz", "HH:mm:ss z", "HH:mm:ss", "HH:mm"];

/// 通貨の記号
pub(crate) fn currency(locale: &str) -> Option<&'static str> {
    Some(match locale {
        "ja_JP" => "￥",
        "en_US" | "en_CA" | "en_AU" => "$",
        "en_GB" => "£",
        "ja" | "en" => "¤",
        "" => "¤\u{a0}",
        _ => return None,
    })
}

/// `getDisplayLanguage`・`getDisplayCountry`・`getDisplayName`。`shown_in` は、表示に使う言語の地域
pub(crate) fn locale_name(method: &str, locale: &str, shown_in: &str) -> Option<String> {
    let (language, country) = split_locale(locale);
    let is_japanese = match split_locale(shown_in).0 {
        "ja" => true,
        "en" | "" => false,
        _ => return None,
    };
    let find = |table: &[(&str, &str, &str)], code: &str| {
        if code.is_empty() {
            return Some(String::new());
        }
        let (_, japanese, english) = table.iter().find(|(c, ..)| *c == code)?;
        Some(if is_japanese { japanese } else { english }.to_string())
    };
    match method {
        "getDisplayLanguage" => find(&LANGUAGES, language),
        "getDisplayCountry" => find(&COUNTRIES, country),
        _ => {
            let (language, country) = (find(&LANGUAGES, language)?, find(&COUNTRIES, country)?);
            Some(match (language.is_empty(), country.is_empty()) {
                (false, false) => format!("{language} ({country})"),
                _ => language + &country,
            })
        }
    }
}

/// 数の桁区切りと小数点の記号。JDK の値を確かめていない地域では `None`
pub(crate) fn number_symbols(locale: &str) -> Option<(char, char)> {
    const NO_BREAK_SPACE: char = '\u{a0}';
    const NARROW_SPACE: char = '\u{202f}';
    let (language, country) = split_locale(locale);
    if !country.is_empty() && !COUNTRIES.iter().any(|(code, ..)| *code == country) {
        return None;
    }
    Some(match (language, country) {
        ("en" | "de" | "it", "CH") => ('\u{2019}', '.'),
        ("en", "FR") => (NARROW_SPACE, ','),
        ("en", "PT" | "SE") | ("fr", "CA") | ("de", "AT") | ("pt", "FR" | "PT" | "CH") => (NO_BREAK_SPACE, ','),
        ("en", "DE" | "AT" | "IT" | "ES" | "ID" | "NL" | "BE") => ('.', ','),
        ("es", "JP" | "US" | "BR" | "MX") => (',', '.'),
        ("ja" | "en" | "ko" | "zh" | "hi" | "th" | "la" | "ar" | "", _) => (',', '.'),
        ("de" | "it" | "es" | "pt" | "tr" | "vi" | "id" | "nl" | "el", _) => ('.', ','),
        ("ru" | "pl" | "sv", _) => (NO_BREAK_SPACE, ','),
        ("fr", _) => (NARROW_SPACE, ','),
        _ => return None,
    })
}

/// `1,234.5` の区切りの記号を置き換える
pub(crate) fn localize_number(text: &str, (group, decimal): (char, char)) -> String {
    if (group, decimal) == (',', '.') {
        return text.to_string();
    }
    let localize = |c| match c {
        ',' => group,
        '.' => decimal,
        _ => c,
    };
    text.chars().map(localize).collect()
}

/// `NumberFormat` の結果。`text` は `-1,234.5` の形
pub(crate) fn number_format(text: &str, is_percent: bool, locale: &str) -> Option<String> {
    let (language, country) = split_locale(locale);
    // 向きを表す見えない文字が付くので、対応しない
    if language == "ar" {
        return None;
    }
    let text = localize_number(text, number_symbols(locale)?);
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) if language == "sv" => ("\u{2212}", digits),
        Some(digits) => ("-", digits),
        None => ("", text.as_str()),
    };
    let has_space = match (language, country) {
        ("de" | "fr", "CH") | ("es", "JP" | "US" | "BR" | "MX") => false,
        ("en", "DE" | "AT" | "SE") => true,
        _ => matches!(language, "de" | "es" | "fr" | "ru" | "sv"),
    };
    Some(match (is_percent, language) {
        (false, _) => format!("{sign}{digits}"),
        (true, "tr") => format!("{sign}%{digits}"),
        (true, _) => format!("{sign}{digits}{}%", if has_space { "\u{a0}" } else { "" }),
    })
}

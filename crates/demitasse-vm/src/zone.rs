//! タイムゾーンの時差と名前。値は JDK 25 の表示に合わせてある

use crate::locale::split_locale;
use crate::stdlib_time::days_from_civil;
use crate::value::civil_from_days;

/// 夏時間の始まりと終わりの決まり
#[derive(Clone, Copy, PartialEq)]
enum Summer {
    None,
    America,
    Europe,
    Australia,
    NewZealand,
}

/// 略称（標準時、夏時間）、日本語の名前（標準時、夏時間）、英語の名前（標準時、夏時間）
type Names = [&'static str; 6];

const JAPAN: Names = ["JST", "", "日本標準時", "", "Japan Standard Time", ""];
const INDOCHINA: Names = ["GMT+07:00", "", "インドシナ時間", "", "Indochina Time", ""];
const EAST_AUSTRALIA: Names = [
    "AEST",
    "AEDT",
    "オーストラリア東部標準時",
    "オーストラリア東部夏時間",
    "Australian Eastern Standard Time",
    "Australian Eastern Daylight Time",
];
const EASTERN: Names =
    ["EST", "EDT", "アメリカ東部標準時", "アメリカ東部夏時間", "Eastern Standard Time", "Eastern Daylight Time"];
const MOUNTAIN: Names =
    ["MST", "MDT", "アメリカ山地標準時", "アメリカ山地夏時間", "Mountain Standard Time", "Mountain Daylight Time"];
const PACIFIC: Names =
    ["PST", "PDT", "アメリカ太平洋標準時", "アメリカ太平洋夏時間", "Pacific Standard Time", "Pacific Daylight Time"];
const CENTRAL_EUROPE: Names = [
    "CET",
    "CEST",
    "中央ヨーロッパ標準時",
    "中央ヨーロッパ夏時間",
    "Central European Standard Time",
    "Central European Summer Time",
];
const GREENWICH: Names = ["GMT", "BST", "グリニッジ標準時", "英国夏時間", "Greenwich Mean Time", "British Summer Time"];
const UNIVERSAL: Names = ["UTC", "", "協定世界時", "", "Coordinated Universal Time", ""];

/// 名前、標準時の時差（分）、夏時間、この決まりが使える最初の年、表示
type Zone = (&'static str, i32, Summer, i32, Names);

const ZONES: [Zone; 40] = [
    ("Asia/Tokyo", 540, Summer::None, 1952, JAPAN),
    ("Japan", 540, Summer::None, 1952, JAPAN),
    ("Asia/Seoul", 540, Summer::None, 1989, ["KST", "", "韓国標準時", "", "Korean Standard Time", ""]),
    ("Asia/Shanghai", 480, Summer::None, 1992, ["CST", "", "中国標準時", "", "China Standard Time", ""]),
    ("Asia/Hong_Kong", 480, Summer::None, 1980, ["HKT", "", "香港標準時", "", "Hong Kong Standard Time", ""]),
    ("Asia/Taipei", 480, Summer::None, 1980, ["CST", "", "台北標準時", "", "Taiwan Standard Time", ""]),
    ("Asia/Singapore", 480, Summer::None, 1982, ["GMT+08:00", "", "シンガポール標準時", "", "Singapore Standard Time", ""]),
    ("Asia/Manila", 480, Summer::None, 1991, ["PST", "", "フィリピン標準時", "", "Philippine Standard Time", ""]),
    ("Asia/Bangkok", 420, Summer::None, 1921, INDOCHINA),
    ("Asia/Ho_Chi_Minh", 420, Summer::None, 1976, INDOCHINA),
    ("Asia/Jakarta", 420, Summer::None, 1964, ["WIB", "", "インドネシア西部時間", "", "Western Indonesia Time", ""]),
    ("Asia/Kolkata", 330, Summer::None, 1946, ["IST", "", "インド標準時", "", "India Standard Time", ""]),
    ("Asia/Dubai", 240, Summer::None, 1920, ["GMT+04:00", "", "湾岸標準時", "", "Gulf Standard Time", ""]),
    ("Australia/Sydney", 600, Summer::Australia, 2008, EAST_AUSTRALIA),
    ("Australia/Brisbane", 600, Summer::None, 1993, EAST_AUSTRALIA),
    (
        "Pacific/Auckland",
        720,
        Summer::NewZealand,
        2008,
        [
            "NZST",
            "NZDT",
            "ニュージーランド標準時",
            "ニュージーランド夏時間",
            "New Zealand Standard Time",
            "New Zealand Daylight Time",
        ],
    ),
    (
        "Pacific/Honolulu",
        -600,
        Summer::None,
        1948,
        ["HST", "", "ハワイ・アリューシャン標準時", "", "Hawaii-Aleutian Standard Time", ""],
    ),
    ("America/New_York", -300, Summer::America, 2007, EASTERN),
    ("America/Toronto", -300, Summer::America, 2007, EASTERN),
    (
        "America/Chicago",
        -360,
        Summer::America,
        2007,
        ["CST", "CDT", "アメリカ中部標準時", "アメリカ中部夏時間", "Central Standard Time", "Central Daylight Time"],
    ),
    ("America/Denver", -420, Summer::America, 2007, MOUNTAIN),
    ("America/Phoenix", -420, Summer::None, 1968, MOUNTAIN),
    ("America/Los_Angeles", -480, Summer::America, 2007, PACIFIC),
    ("America/Vancouver", -480, Summer::America, 2007, PACIFIC),
    (
        "America/Anchorage",
        -540,
        Summer::America,
        2007,
        ["AKST", "AKDT", "アラスカ標準時", "アラスカ夏時間", "Alaska Standard Time", "Alaska Daylight Time"],
    ),
    ("Europe/London", 0, Summer::Europe, 1996, GREENWICH),
    ("Europe/Paris", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Berlin", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Madrid", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Rome", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Amsterdam", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Zurich", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Vienna", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    ("Europe/Stockholm", 60, Summer::Europe, 1996, CENTRAL_EUROPE),
    (
        "Europe/Athens",
        120,
        Summer::Europe,
        1996,
        [
            "EET",
            "EEST",
            "東ヨーロッパ標準時",
            "東ヨーロッパ夏時間",
            "Eastern European Standard Time",
            "Eastern European Summer Time",
        ],
    ),
    ("Africa/Johannesburg", 120, Summer::None, 1945, ["SAST", "", "南アフリカ標準時", "", "South Africa Standard Time", ""]),
    ("UTC", 0, Summer::None, i32::MIN, UNIVERSAL),
    ("Etc/UTC", 0, Summer::None, i32::MIN, UNIVERSAL),
    ("GMT", 0, Summer::None, i32::MIN, GREENWICH),
    ("UT", 0, Summer::None, i32::MIN, ["UT", "", "UT", "", "UT", ""]),
];

/// `month` 月 `day` 日以降で最初の日曜日の、`minutes` 分の時点の UTC の秒
fn sunday(year: i32, month: u8, day: u8, minutes: i32) -> i64 {
    let days = days_from_civil(year, month, day);
    // 1970年1月1日は木曜日
    let to_sunday = (3 - days).rem_euclid(7);
    (days + to_sunday) * 86_400 + i64::from(minutes) * 60
}

/// `+9`・`+09:00`・`-0530` などの、秒で表した時差
fn parse_offset(text: &str) -> Option<i32> {
    let (sign, rest) = match (text.strip_prefix('+'), text.strip_prefix('-')) {
        (Some(rest), _) => (1, rest),
        (_, Some(rest)) => (-1, rest),
        _ => return None,
    };
    let is_valid = match rest.len() {
        1 | 2 | 4 | 6 => rest.bytes().all(|b| b.is_ascii_digit()),
        5 | 8 => rest.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_digit() }),
        _ => false,
    };
    if !is_valid {
        return None;
    }
    let digits = rest.replace(':', "");
    let part = |i: usize| digits.get(i..i + 2).map_or(Some(0), |part| part.parse::<i32>().ok());
    let hours = if digits.len() == 1 { digits.parse().ok()? } else { part(0)? };
    let (minutes, seconds) = (part(2)?, part(4)?);
    let total = hours * 3600 + minutes * 60 + seconds;
    (minutes < 60 && seconds < 60 && total <= 18 * 3600).then_some(sign * total)
}

/// `+09:00` の形。`colon` がなければ `+0900`
pub(crate) fn offset_text(offset: i32, colon: &str) -> String {
    let (sign, seconds) = (if offset < 0 { '-' } else { '+' }, offset.abs());
    let mut text = format!("{sign}{:02}{colon}{:02}", seconds / 3600, seconds / 60 % 60);
    if seconds % 60 != 0 {
        text.push_str(&format!("{colon}{:02}", seconds % 60));
    }
    text
}

/// `ZoneId.of` に渡された名前を、`getId()` の形にする。対応していない名前なら `None`
pub(crate) fn zone_id(text: &str) -> Option<String> {
    if text == "Z" || ZONES.iter().any(|(id, ..)| *id == text) {
        return Some(text.to_string());
    }
    let prefix = ["UTC", "GMT", "UT"].into_iter().find(|prefix| text.starts_with(prefix)).unwrap_or_default();
    Some(match (parse_offset(&text[prefix.len()..])?, prefix) {
        (0, "") => "Z".to_string(),
        (0, _) => prefix.to_string(),
        (offset, _) => format!("{prefix}{}", offset_text(offset, ":")),
    })
}

/// `Asia/Tokyo` のような地域か、`UTC+09:00` のような名前か。`+09:00` のような時差だけのものなら false
pub(crate) fn is_region(id: &str) -> bool {
    !(id == "Z" || id.starts_with(['+', '-']))
}

/// UTC の `epoch` 秒の時点の時差。古い年で、時差が分からなければ `None`
pub(crate) fn offset_at(id: &str, epoch: i64) -> Option<i32> {
    let offset = rule_offset(id, epoch)?;
    is_known(id, epoch + i64::from(offset)).then_some(offset)
}

/// その地域の時計で `local` 秒の年に、`ZONES` の決まりが使えるか
fn is_known(id: &str, local: i64) -> bool {
    let (year, ..) = civil_from_days(local.div_euclid(86_400));
    ZONES.iter().all(|(zone, _, _, since, _)| *zone != id || year >= *since)
}

fn rule_offset(id: &str, epoch: i64) -> Option<i32> {
    let Some((_, minutes, summer, ..)) = ZONES.iter().find(|(zone, ..)| *zone == id) else {
        let digits = id.trim_start_matches(|c: char| c.is_ascii_uppercase());
        return if digits.is_empty() { Some(0) } else { parse_offset(digits) };
    };
    let standard = minutes * 60;
    let (year, ..) = civil_from_days((epoch + i64::from(standard)).div_euclid(86_400));
    let is_summer = match summer {
        Summer::None => false,
        Summer::America => {
            (sunday(year, 3, 8, 120 - minutes)..sunday(year, 11, 1, 60 - minutes)).contains(&epoch)
        }
        Summer::Europe => (sunday(year, 3, 25, 60)..sunday(year, 10, 25, 60)).contains(&epoch),
        Summer::Australia => !(sunday(year, 4, 1, 120 - minutes)..sunday(year, 10, 1, 120 - minutes)).contains(&epoch),
        Summer::NewZealand => !(sunday(year, 4, 1, 120 - minutes)..sunday(year, 9, 24, 120 - minutes)).contains(&epoch),
    };
    Some(standard + if is_summer { 3600 } else { 0 })
}

/// その地域の時計で `local` 秒のときの、時計の秒と時差。
/// 夏時間の始まりに飛ばされる時刻は1時間進め、終わりに2回ある時刻は1回目とする
pub(crate) fn resolve(id: &str, local: i64) -> Option<(i64, i32)> {
    if !is_known(id, local) {
        return None;
    }
    let earlier = rule_offset(id, local - 86_400)?;
    let later = rule_offset(id, local + 86_400)?;
    for offset in [earlier, later] {
        if rule_offset(id, local - i64::from(offset))? == offset {
            return Some((local, offset));
        }
    }
    Some((local + i64::from(later - earlier), later))
}

/// 書式の `z`（略称）と `zzzz`（名前）。表示できない言語なら `None`
pub(crate) fn zone_name(id: &str, offset: i32, is_full: bool, locale: &str) -> Option<String> {
    let Some((_, minutes, _, _, names)) = ZONES.iter().find(|(zone, ..)| *zone == id) else {
        return Some(id.to_string());
    };
    let language = match (split_locale(locale).0, locale) {
        ("ja", _) => 1,
        // 英語の略称は国によって違うので、値を確かめた国だけに対応する
        (_, "en" | "en_US" | "en_GB") => 2,
        _ => return None,
    };
    if !is_full && locale == "en_GB" {
        if id == "Asia/Dubai" {
            return Some("GST".to_string());
        }
        if id.starts_with("America/") || id == "Pacific/Honolulu" {
            return Some(format!("GMT{}", offset_text(offset, ":")));
        }
    }
    let is_summer = offset != minutes * 60;
    // JDK の日本語では、これらの地域の夏時間の略称が標準時と同じになる
    let is_same = !is_full && language == 1 && matches!(id, "America/New_York" | "America/Toronto" | "America/Denver");
    Some(names[if is_full { language * 2 } else { 0 } + usize::from(is_summer && !is_same)].to_string())
}

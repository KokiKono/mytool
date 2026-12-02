//! 選んでいる行の中身を全部見せるプレビューの規則。GPUI にも OS の時計にも依存しない。
//!
//! - コピーした時刻は「今日 5:17」「昨日 23:40」「12月1日 9:05」「2025年12月1日 9:05」の形にする
//!   （[`copied_at_label`]）。日付の区切りは利用者の地域の時刻で決めるので、時差は [`TimeZone`] から受け取る
//! - 文字数は「1,234 文字」の形にする（[`char_count_label`]）。改行の CRLF は 1 文字と数える
//! - 本文は改行をそのまま残し、タブだけ空白にする（[`detail_text`]）。長すぎる文字列は
//!   [`DETAIL_CHARS_LIMIT`] 文字で切る
//! - 検索語に一致した部分の位置は [`match_ranges`] が返す。一覧の絞り込み（大文字と小文字を区別しない）と同じ基準で探す

use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

/// プレビューに出す文字数の上限。これより長い文字列は先頭だけを出し、そのことを書き添える。
/// 何 MB もある文字列を丸ごと組むと、描き直すたびに画面が止まるため
pub const DETAIL_CHARS_LIMIT: usize = 50_000;

/// タブを置き換える空白の数。
const TAB_SPACES: &str = "    ";

/// 利用者の地域の、協定世界時（UTC）からのずれ。夏時間で変わる地域があるので、時刻ごとに聞く
pub trait TimeZone {
    /// `at` の時点での、UTC からのずれ（秒。日本なら 9 × 3600）
    fn utc_offset(&self, at: SystemTime) -> i32;
}

/// いつも同じずれの時差。テストとデモで使う
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedOffset(pub i32);

impl TimeZone for FixedOffset {
    fn utc_offset(&self, _: SystemTime) -> i32 {
        self.0
    }
}

/// 地域の時刻での日付と時刻
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalTime {
    /// 1970-01-01 から数えた日
    day: i64,
    year: i64,
    month: u32,
    date: u32,
    hour: u32,
    minute: u32,
}

impl LocalTime {
    fn at(time: SystemTime, zone: &dyn TimeZone) -> Self {
        let utc = match time.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        let secs = utc + i64::from(zone.utc_offset(time));
        let day = secs.div_euclid(86_400);
        let of_day = secs.rem_euclid(86_400);
        let (year, month, date) = civil_from_days(day);
        Self {
            day,
            year,
            month,
            date,
            hour: (of_day / 3_600) as u32,
            minute: (of_day % 3_600 / 60) as u32,
        }
    }
}

/// 1970-01-01 から数えた日を、年・月・日にする（グレゴリオ暦）。
/// 計算は <https://howardhinnant.github.io/date_algorithms.html#civil_from_days> と同じ
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let date = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, date)
}

/// コピーした時刻 `at` を、今 `now` から見た形にする。同じ日なら「今日 5:17」、前の日なら「昨日 23:40」、
/// それより前の今年なら「12月1日 9:05」、去年より前なら「2025年12月1日 9:05」。
/// 日付は `zone` の地域の時刻で区切る。時計が戻っていて `at` が明日以降になるときは日付で出す
pub fn copied_at_label(at: SystemTime, now: SystemTime, zone: &dyn TimeZone) -> String {
    let at = LocalTime::at(at, zone);
    let now = LocalTime::at(now, zone);
    let clock = format!("{}:{:02}", at.hour, at.minute);
    if at.day == now.day {
        format!("今日 {clock}")
    } else if at.day + 1 == now.day {
        format!("昨日 {clock}")
    } else if at.year == now.year {
        format!("{}月{}日 {clock}", at.month, at.date)
    } else {
        format!("{}年{}月{}日 {clock}", at.year, at.month, at.date)
    }
}

/// 文字数。改行の CRLF は 1 文字と数える（一覧の 1 行の表示と同じ数え方）
pub fn char_count(text: &str) -> usize {
    text.chars().count() - text.matches("\r\n").count()
}

/// 「1,234 文字」のような文字数の表記
pub fn char_count_label(text: &str) -> String {
    format!("{} 文字", group_digits(char_count(text)))
}

/// 長すぎる文字列の先頭だけを出したときに、プレビューの下に添える一言
pub fn cut_notice() -> String {
    format!(
        "長いので先頭の {} 文字だけを出しています",
        group_digits(DETAIL_CHARS_LIMIT)
    )
}

/// 3 桁ごとに「,」で区切る
fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// プレビューに出す本文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    /// 改行は `\n` にそろえ、タブは空白にしたもの
    pub text: String,
    /// [`DETAIL_CHARS_LIMIT`] で切ったなら true
    pub cut: bool,
}

/// プレビューに出す形にする。前後の空白も改行もそのまま残す（中身を全部見せるため）。CRLF と CR は `\n` にし、
/// タブは空白 4 つにする（等幅の文字で桁がそろうように）。[`DETAIL_CHARS_LIMIT`] 文字を超えたら先頭だけにする
pub fn detail_text(text: &str) -> Detail {
    let mut out = String::with_capacity(text.len().min(DETAIL_CHARS_LIMIT * 4));
    let mut chars = text.chars().peekable();
    let mut n = 0;
    while let Some(c) = chars.next() {
        if n == DETAIL_CHARS_LIMIT {
            return Detail {
                text: out,
                cut: true,
            };
        }
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\t' => out.push_str(TAB_SPACES),
            c => out.push(c),
        }
        n += 1;
    }
    Detail {
        text: out,
        cut: false,
    }
}

/// `text` の中で `query` に一致する部分の位置（バイトの範囲）を前から順に返す。重なる一致は前のほうだけを取る。
/// 一覧の絞り込みと同じく、前後の空白を無視し、大文字と小文字を区別しない。`query` が空なら何も返さない
pub fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.trim().to_lowercase().chars().collect();
    if query.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut from = 0;
    for (start, _) in text.char_indices() {
        if start < from {
            continue;
        }
        if let Some(end) = match_at(text, start, &query) {
            ranges.push(start..end);
            from = end;
        }
    }
    ranges
}

/// `text` の `start` から `query`（小文字）が始まるなら、一致した部分の終わりの位置を返す。
/// 1 文字を小文字にすると 2 文字になる字（「İ」など）があるので、小文字にした字を順に突き合わせる
fn match_at(text: &str, start: usize, query: &[char]) -> Option<usize> {
    let mut want = query.iter();
    let mut next = want.next();
    for (i, c) in text[start..].char_indices() {
        for lower in c.to_lowercase() {
            match next {
                Some(&q) if q == lower => next = want.next(),
                _ => return None,
            }
        }
        if next.is_none() {
            return Some(start + i + c.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const JST: FixedOffset = FixedOffset(9 * 3_600);

    /// 日本時間の `y` 年 `m` 月 `d` 日 `h` 時 `min` 分
    fn jst(y: i64, m: u32, d: u32, h: u32, min: u32) -> SystemTime {
        let days = days_from_civil(y, m, d);
        let secs = days * 86_400 + i64::from(h) * 3_600 + i64::from(min) * 60 - 9 * 3_600;
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    }

    /// テストで時刻を作るための、civil_from_days の逆
    fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = i64::from(m);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    #[test]
    fn days_are_turned_into_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // うるう年の 2 月 29 日と、その次の日
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(
            civil_from_days(days_from_civil(2024, 2, 29) + 1),
            (2024, 3, 1)
        );
        assert_eq!(
            civil_from_days(days_from_civil(2026, 12, 31)),
            (2026, 12, 31)
        );
    }

    #[test]
    fn copies_from_today_show_today_and_the_time() {
        let now = jst(2026, 12, 3, 14, 0);
        // 時は 0 を詰めず、分は 2 桁にする
        assert_eq!(
            copied_at_label(jst(2026, 12, 3, 5, 17), now, &JST),
            "今日 5:17"
        );
        assert_eq!(
            copied_at_label(jst(2026, 12, 3, 0, 0), now, &JST),
            "今日 0:00"
        );
        assert_eq!(
            copied_at_label(jst(2026, 12, 3, 13, 59), now, &JST),
            "今日 13:59"
        );
    }

    #[test]
    fn copies_from_yesterday_show_yesterday() {
        // 日付が変わった直後でも、前の日の 23:40 は「昨日」
        let now = jst(2026, 12, 3, 0, 5);
        assert_eq!(
            copied_at_label(jst(2026, 12, 2, 23, 40), now, &JST),
            "昨日 23:40"
        );
        // 月の変わり目
        assert_eq!(
            copied_at_label(jst(2026, 11, 30, 9, 5), jst(2026, 12, 1, 8, 0), &JST),
            "昨日 9:05"
        );
    }

    #[test]
    fn older_copies_show_the_date_and_the_year_only_when_it_differs() {
        let now = jst(2026, 12, 3, 14, 0);
        assert_eq!(
            copied_at_label(jst(2026, 12, 1, 9, 5), now, &JST),
            "12月1日 9:05"
        );
        assert_eq!(
            copied_at_label(jst(2026, 1, 1, 0, 0), now, &JST),
            "1月1日 0:00"
        );
        assert_eq!(
            copied_at_label(jst(2025, 12, 31, 23, 59), jst(2026, 1, 1, 0, 30), &JST),
            "昨日 23:59"
        );
        assert_eq!(
            copied_at_label(jst(2025, 12, 1, 9, 5), now, &JST),
            "2025年12月1日 9:05"
        );
    }

    #[test]
    fn the_day_boundary_follows_the_time_zone() {
        // UTC で 2026-12-02 20:00 は、日本では 12 月 3 日 5:00、UTC のままなら 12 月 2 日 20:00
        let at = jst(2026, 12, 3, 5, 0);
        let now = jst(2026, 12, 3, 14, 0); // UTC では 12 月 3 日 5:00
        assert_eq!(copied_at_label(at, now, &JST), "今日 5:00");
        assert_eq!(copied_at_label(at, now, &FixedOffset(0)), "昨日 20:00");
        // 西側の地域（UTC-5）。ずれが負でも日付と時刻が合う
        assert_eq!(
            copied_at_label(at, now, &FixedOffset(-5 * 3_600)),
            "昨日 15:00"
        );
    }

    #[test]
    fn a_copy_in_the_future_shows_the_date() {
        // 時計が戻ったなどで明日の時刻になっていても「今日」にはしない
        let now = jst(2026, 12, 3, 14, 0);
        assert_eq!(
            copied_at_label(jst(2026, 12, 4, 1, 0), now, &JST),
            "12月4日 1:00"
        );
    }

    #[test]
    fn char_counts_are_grouped_by_thousands() {
        assert_eq!(char_count_label("a"), "1 文字");
        assert_eq!(char_count_label("あいう"), "3 文字");
        assert_eq!(char_count_label(&"x".repeat(999)), "999 文字");
        assert_eq!(char_count_label(&"x".repeat(1_000)), "1,000 文字");
        assert_eq!(char_count_label(&"あ".repeat(1_234)), "1,234 文字");
        assert_eq!(char_count_label(&"x".repeat(1_234_567)), "1,234,567 文字");
    }

    #[test]
    fn char_counts_include_newlines_and_count_crlf_once() {
        // 「a」「改行」「b」で 3 文字。CRLF でも LF でも同じ数にする
        assert_eq!(char_count("a\nb"), 3);
        assert_eq!(char_count("a\r\nb"), 3);
        assert_eq!(char_count("a\rb"), 3);
        // 前後の空白も中身なので数える
        assert_eq!(char_count("  a  "), 5);
    }

    #[test]
    fn detail_text_keeps_every_line() {
        let detail = detail_text("  SELECT id\r\nFROM t\rWHERE\tx = 1\n");
        assert_eq!(detail.text, "  SELECT id\nFROM t\nWHERE    x = 1\n");
        assert!(!detail.cut);
    }

    #[test]
    fn detail_text_cuts_very_long_text() {
        let long = "あ".repeat(DETAIL_CHARS_LIMIT + 10);
        let detail = detail_text(&long);
        assert_eq!(detail.text.chars().count(), DETAIL_CHARS_LIMIT);
        assert!(detail.cut);
        // ちょうど上限なら切らない
        let exact = detail_text(&"a".repeat(DETAIL_CHARS_LIMIT));
        assert!(!exact.cut);
        assert_eq!(cut_notice(), "長いので先頭の 50,000 文字だけを出しています");
    }

    #[test]
    fn matches_are_found_ignoring_case() {
        let text = "SELECT id FROM t;\nselect name";
        assert_eq!(match_ranges(text, "select"), [0..6, 18..24]);
        assert_eq!(match_ranges(text, "  Select "), [0..6, 18..24]);
        assert_eq!(match_ranges(text, "nothing"), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges(text, ""), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges(text, "   "), Vec::<Range<usize>>::new());
    }

    #[test]
    fn matches_are_byte_ranges_on_char_boundaries() {
        let text = "資料は前日までに共有します。資料";
        let ranges = match_ranges(text, "資料");
        assert_eq!(ranges.len(), 2);
        for r in &ranges {
            assert_eq!(&text[r.clone()], "資料");
        }
    }

    #[test]
    fn overlapping_matches_take_the_earlier_one() {
        assert_eq!(match_ranges("aaaa", "aa"), [0..2, 2..4]);
        assert_eq!(match_ranges("aaa", "aa"), vec![0..2; 1]);
    }

    #[test]
    fn matches_cover_whole_letters_that_grow_when_lowered() {
        // 「İ」は小文字にすると 2 文字（i と結合文字）になる。一覧の絞り込みは小文字にした文字列で探すので、
        // プレビューの一致も同じく「i̇」で見つかり、元の「İ」1 文字分を範囲にする
        let text = "xİy";
        let ranges = match_ranges(text, "i\u{307}");
        assert_eq!(ranges, vec![1..3; 1]);
        assert_eq!(&text[ranges[0].clone()], "İ");
        // 「İ」の前半（i）だけでは強調しない。一覧の絞り込みでは合うが、文字の途中で切れた範囲は返せないため
        assert_eq!(match_ranges(text, "xi"), Vec::<Range<usize>>::new());
    }
}

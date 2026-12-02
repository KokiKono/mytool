//! ランチャーの検索欄に打った計算式を読んで、答えを出す。
//!
//! - 使えるのは数（小数点と、3 桁ごとの「,」を含む）と `+ - * / ( )`。全角の数字・記号と `× ÷ −` も読む
//! - 計算は分数（分子・分母とも `i128`）で行う。`f64` だと `0.1 + 0.2` が `0.30000000000000004` になり、
//!   10 桁目より上に誤差が出る大きな数もあるため。答えは最後に小数 10 桁へ四捨五入する
//! - 読めない式の知らせには、何文字目かを付ける。数え方は検索欄に打った文字列の先頭（「=」を含む）から 1 文字目とする

use std::fmt;

/// 計算式の答えか、出せなかった理由。ランチャーの候補の一番上に出す 1 行の中身。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalcRow {
    Answer(Answer),
    Problem(CalcError),
}

/// 計算の答え。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// 画面に出す形。3 桁ごとに「,」を付ける（`1,234.5`）
    pub shown: String,
    /// クリップボードに入れる形。「,」を付けない（`1234.5`）。貼り付けた先で数として読めるようにするため
    pub copied: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalcError {
    /// 「=」だけで、式が無い
    Empty,
    /// 計算に使えない文字
    BadChar {
        pos: usize,
        ch: char,
    },
    /// 数として読めない並び（`1.2.3`、`12,34`）
    BadNumber {
        pos: usize,
        text: String,
    },
    /// 数が来るはずの所に、演算子や「)」が来た
    MissingNumber {
        pos: usize,
        ch: char,
    },
    /// 数や「(」が、演算子を挟まずに続いた（`2(3)`、`1 2`）
    MissingOperator {
        pos: usize,
        ch: char,
    },
    /// 式が演算子や「(」で終わった
    UnexpectedEnd,
    /// 「(」が閉じていない
    UnclosedParen {
        pos: usize,
    },
    /// 対応する「(」の無い「)」
    UnmatchedParen {
        pos: usize,
    },
    DivideByZero,
    /// 分子か分母が `i128` に収まらない
    TooLarge,
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "「=」のあとに計算式を入力してください"),
            Self::BadChar { pos, ch } => write!(f, "{pos} 文字目の「{ch}」は計算に使えません"),
            Self::BadNumber { pos, text } => {
                write!(f, "{pos} 文字目からの「{text}」を数として読めません")
            }
            Self::MissingNumber { pos, ch } => {
                write!(f, "{pos} 文字目の「{ch}」の前に数がありません")
            }
            Self::MissingOperator { pos, ch } => {
                write!(f, "{pos} 文字目の「{ch}」の前に演算子がありません")
            }
            Self::UnexpectedEnd => write!(f, "式が途中で終わっています"),
            Self::UnclosedParen { pos } => write!(f, "{pos} 文字目の「(」が閉じていません"),
            Self::UnmatchedParen { pos } => {
                write!(f, "{pos} 文字目の「)」に対応する「(」がありません")
            }
            Self::DivideByZero => write!(f, "0 では割れません"),
            Self::TooLarge => write!(f, "数が大きすぎて計算できません"),
        }
    }
}

impl CalcError {
    /// 式として読めなかった（打ち間違い・打ちかけ）か。0 で割った・大きすぎたは、読めたうえで計算できなかったもの
    pub fn is_unreadable(&self) -> bool {
        !matches!(self, Self::DivideByZero | Self::TooLarge)
    }
}

/// 検索欄の文字から、候補の一番上に出す行を作る。2 つ目の値は「計算式としてだけ扱う」（アプリを探さない）か。
///
/// - 「=」（全角も）で始めたら、計算式としてだけ扱う。読めなければ、どこが読めないかを返す
/// - 「=」が無いときは、数字と演算子か括弧を含み、計算に使える文字だけでできていて、式として読めるときだけ行を出す。
///   打ちかけの式（`1+`）やアプリの名前に知らせを出すと、アプリを探しているときに邪魔になるため。
///   ただし 0 で割ったなど、読めたが計算できなかったときは理由を出す
pub fn row_for_query(query: &str) -> (Option<CalcRow>, bool) {
    let trimmed = query.trim_start();
    let lead = query.chars().count() - trimmed.chars().count();
    if let Some(rest) = trimmed
        .strip_prefix('=')
        .or_else(|| trimmed.strip_prefix('＝'))
    {
        let row = match evaluate_at(rest, lead + 1) {
            Ok(answer) => CalcRow::Answer(answer),
            Err(e) => CalcRow::Problem(e),
        };
        return (Some(row), true);
    }
    if !looks_like_expression(query) {
        return (None, false);
    }
    let row = match evaluate(query) {
        Ok(answer) => Some(CalcRow::Answer(answer)),
        Err(e) if e.is_unreadable() => None,
        Err(e) => Some(CalcRow::Problem(e)),
    };
    (row, false)
}

/// 計算に使える文字だけでできていて、数字と、演算子か括弧を 1 つ以上含む。
/// 数字だけ（`2024`）は式として扱わない。アプリの名前に数字が入ることがあり、答えの行が毎回出ると邪魔になるため
pub fn looks_like_expression(query: &str) -> bool {
    let chars: Vec<char> = query.chars().map(normalize).collect();
    let usable = chars.iter().all(|c| {
        c.is_ascii_digit() || matches!(c, '+' | '-' | '*' | '/' | '(' | ')' | '.' | ',' | ' ')
    });
    usable
        && chars.iter().any(char::is_ascii_digit)
        && chars
            .iter()
            .any(|c| matches!(c, '+' | '-' | '*' | '/' | '(' | ')'))
}

/// 式を計算する。何文字目かは `text` の先頭を 1 文字目として数える
pub fn evaluate(text: &str) -> Result<Answer, CalcError> {
    evaluate_at(text, 0)
}

/// `offset` は `text` の前にある文字の数。知らせの「何文字目」を、検索欄全体で数えるのに使う
fn evaluate_at(text: &str, offset: usize) -> Result<Answer, CalcError> {
    let tokens = lex(text, offset)?;
    if tokens.is_empty() {
        return Err(CalcError::Empty);
    }
    let mut parser = Parser { tokens, next: 0 };
    let value = parser.expr()?;
    if let Some(token) = parser.peek() {
        return Err(match token.kind {
            Kind::Close => CalcError::UnmatchedParen { pos: token.pos },
            _ => CalcError::MissingOperator {
                pos: token.pos,
                ch: token.ch,
            },
        });
    }
    Ok(value.answer())
}

/// 全角の数字・記号と、よく使う別の書き方の記号を、半角の 1 文字にそろえる。1 文字を 1 文字にするので、何文字目かはずれない
fn normalize(c: char) -> char {
    match c {
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
        '＋' => '+',
        // 全角のハイフン・数学のマイナス・日本語入力で「-」を打つと出る長音
        '－' | '−' | 'ー' => '-',
        '＊' | '×' => '*',
        '／' | '÷' => '/',
        '（' => '(',
        '）' => ')',
        '．' => '.',
        '，' => ',',
        '　' | '\t' => ' ',
        other => other,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Num(Ratio),
    Op(char),
    Open,
    Close,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    /// 検索欄の何文字目か（1 から）
    pos: usize,
    /// 知らせに出す文字。打ったまま（全角なら全角）
    ch: char,
}

fn lex(text: &str, offset: usize) -> Result<Vec<Token>, CalcError> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let pos = offset + i + 1;
        let kind = match normalize(ch) {
            ' ' => {
                i += 1;
                continue;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                while i < chars.len() && matches!(normalize(chars[i]), '0'..='9' | '.' | ',') {
                    i += 1;
                }
                let typed: String = chars[start..i].iter().collect();
                let num = parse_number(&typed).ok_or(CalcError::BadNumber {
                    pos,
                    text: typed.clone(),
                })??;
                tokens.push(Token {
                    kind: Kind::Num(num),
                    pos,
                    ch,
                });
                continue;
            }
            c @ ('+' | '-' | '*' | '/') => Kind::Op(c),
            '(' => Kind::Open,
            ')' => Kind::Close,
            _ => return Err(CalcError::BadChar { pos, ch }),
        };
        tokens.push(Token { kind, pos, ch });
        i += 1;
    }
    Ok(tokens)
}

/// 数を読む。読めない並びなら `None`、読めたが大きすぎれば `Some(Err)`。
/// 「,」は整数部の 3 桁ごとの区切りとしてだけ認める（`1,234`）。`12,34` のような並びは打ち間違いとみなす
fn parse_number(typed: &str) -> Option<Result<Ratio, CalcError>> {
    let text: String = typed.chars().map(normalize).collect();
    let (int, frac) = match text.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (text.as_str(), ""),
    };
    if frac.contains(['.', ',']) || (int.is_empty() && frac.is_empty()) {
        return None;
    }
    if int.contains(',') {
        let mut groups = int.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 || groups.any(|g| g.len() != 3) {
            return None;
        }
    }
    let digits: String = int
        .chars()
        .filter(|c| *c != ',')
        .chain(frac.chars())
        .collect();
    let digits = digits.trim_start_matches('0');
    let num = if digits.is_empty() {
        0
    } else {
        match digits.parse::<i128>() {
            Ok(n) => n,
            Err(_) => return Some(Err(CalcError::TooLarge)),
        }
    };
    let Some(den) = u32::try_from(frac.len())
        .ok()
        .and_then(|n| 10i128.checked_pow(n))
    else {
        return Some(Err(CalcError::TooLarge));
    };
    Some(Ratio::new(num, den))
}

/// 演算子の優先順位どおりに読む。
/// - 式 = 項 (`+` か `-` 項)*
/// - 項 = 単項 (`*` か `/` 単項)*
/// - 単項 = (`-` か `+`) 単項 | 数 | `(` 式 `)`
struct Parser {
    tokens: Vec<Token>,
    next: usize,
}

impl Parser {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.next).copied()
    }

    fn expr(&mut self) -> Result<Ratio, CalcError> {
        let mut value = self.term()?;
        while let Some(Token {
            kind: Kind::Op(op @ ('+' | '-')),
            ..
        }) = self.peek()
        {
            self.next += 1;
            let rhs = self.term()?;
            value = if op == '+' {
                value.add(rhs)?
            } else {
                value.sub(rhs)?
            };
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<Ratio, CalcError> {
        let mut value = self.unary()?;
        while let Some(Token {
            kind: Kind::Op(op @ ('*' | '/')),
            ..
        }) = self.peek()
        {
            self.next += 1;
            let rhs = self.unary()?;
            value = if op == '*' {
                value.mul(rhs)?
            } else {
                value.div(rhs)?
            };
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<Ratio, CalcError> {
        let Some(token) = self.peek() else {
            return Err(CalcError::UnexpectedEnd);
        };
        self.next += 1;
        match token.kind {
            Kind::Op('-') => self.unary()?.neg(),
            Kind::Op('+') => self.unary(),
            Kind::Num(n) => Ok(n),
            Kind::Open => {
                let value = self.expr()?;
                match self.peek() {
                    Some(Token {
                        kind: Kind::Close, ..
                    }) => {
                        self.next += 1;
                        Ok(value)
                    }
                    Some(other) => Err(CalcError::MissingOperator {
                        pos: other.pos,
                        ch: other.ch,
                    }),
                    None => Err(CalcError::UnclosedParen { pos: token.pos }),
                }
            }
            Kind::Op(_) | Kind::Close => Err(CalcError::MissingNumber {
                pos: token.pos,
                ch: token.ch,
            }),
        }
    }
}

/// 分母の上限。答えを小数にするとき、余りを 10 倍しても `u128` に収まるようにする
const MAX_DEN: i128 = 10i128.pow(37);

/// 約分した分数。分母は常に正。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ratio {
    num: i128,
    den: i128,
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    // 呼ぶ側は分母（0 でない i128）を渡すので、i128 に収まる
    a as i128
}

impl Ratio {
    fn new(num: i128, den: i128) -> Result<Self, CalcError> {
        if den == 0 {
            return Err(CalcError::DivideByZero);
        }
        let g = gcd(num, den);
        let (mut num, mut den) = (num / g, den / g);
        if den < 0 {
            num = num.checked_neg().ok_or(CalcError::TooLarge)?;
            den = den.checked_neg().ok_or(CalcError::TooLarge)?;
        }
        if den > MAX_DEN {
            return Err(CalcError::TooLarge);
        }
        Ok(Self { num, den })
    }

    fn neg(self) -> Result<Self, CalcError> {
        Ok(Self {
            num: self.num.checked_neg().ok_or(CalcError::TooLarge)?,
            den: self.den,
        })
    }

    fn add(self, rhs: Self) -> Result<Self, CalcError> {
        let g = gcd(self.den, rhs.den);
        let too_large = || CalcError::TooLarge;
        let num = self
            .num
            .checked_mul(rhs.den / g)
            .ok_or_else(too_large)?
            .checked_add(rhs.num.checked_mul(self.den / g).ok_or_else(too_large)?)
            .ok_or_else(too_large)?;
        let den = (self.den / g).checked_mul(rhs.den).ok_or_else(too_large)?;
        Self::new(num, den)
    }

    fn sub(self, rhs: Self) -> Result<Self, CalcError> {
        self.add(rhs.neg()?)
    }

    fn mul(self, rhs: Self) -> Result<Self, CalcError> {
        // 先に約分しておくと、掛けたときに収まらなくなりにくい
        let g1 = gcd(self.num, rhs.den);
        let g2 = gcd(rhs.num, self.den);
        let num = (self.num / g1)
            .checked_mul(rhs.num / g2)
            .ok_or(CalcError::TooLarge)?;
        let den = (self.den / g2)
            .checked_mul(rhs.den / g1)
            .ok_or(CalcError::TooLarge)?;
        Self::new(num, den)
    }

    fn div(self, rhs: Self) -> Result<Self, CalcError> {
        if rhs.num == 0 {
            return Err(CalcError::DivideByZero);
        }
        self.mul(Self::new(rhs.den, rhs.num)?)
    }

    /// 小数 10 桁へ四捨五入し（0.5 は 0 から遠いほうへ）、末尾の 0 を除いた形にする
    fn answer(self) -> Answer {
        const PLACES: usize = 10;
        let den = self.den as u128;
        let mut int = self.num.unsigned_abs() / den;
        let mut rem = self.num.unsigned_abs() % den;
        let mut frac: u64 = 0;
        for _ in 0..PLACES {
            rem *= 10;
            frac = frac * 10 + (rem / den) as u64;
            rem %= den;
        }
        if rem * 2 >= den {
            frac += 1;
            if frac == 10u64.pow(PLACES as u32) {
                frac = 0;
                int += 1;
            }
        }
        let negative = self.num < 0 && (int != 0 || frac != 0);
        let sign = if negative { "-" } else { "" };
        let frac = format!("{frac:0PLACES$}");
        let frac = frac.trim_end_matches('0');
        let point = if frac.is_empty() { "" } else { "." };
        Answer {
            shown: format!("{sign}{}{point}{frac}", group_thousands(&int.to_string())),
            copied: format!("{sign}{int}{point}{frac}"),
        }
    }
}

/// `1234567` → `1,234,567`
fn group_thousands(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        evaluate(text).unwrap().shown
    }

    fn error(text: &str) -> String {
        evaluate(text).unwrap_err().to_string()
    }

    #[test]
    fn multiplies_and_divides_before_adding_and_subtracting() {
        assert_eq!(shown("1+2*3"), "7");
        assert_eq!(shown("10-4/2"), "8");
        // 同じ優先順位は左から: (8 / 4) / 2 = 1、(10 - 3) - 2 = 5
        assert_eq!(shown("8/4/2"), "1");
        assert_eq!(shown("10-3-2"), "5");
    }

    #[test]
    fn evaluates_nested_parentheses_first() {
        assert_eq!(shown("(1+2)*3"), "9");
        // 内側から: 2+3=5 → 5*4=20 → 20-1=19 → 19*2=38
        assert_eq!(shown("((2+3)*4-1)*2"), "38");
        assert_eq!(shown(" ( ( 7 ) ) "), "7");
    }

    #[test]
    fn reads_unary_minus_and_plus() {
        assert_eq!(shown("-5+3"), "-2");
        // 単項のマイナスは掛け算より強く結び付く: 2 * (-3) = -6
        assert_eq!(shown("2*-3"), "-6");
        assert_eq!(shown("-(2+3)"), "-5");
        // 二重のマイナスは打ち消し合う
        assert_eq!(shown("--4"), "4");
        assert_eq!(shown("+4"), "4");
    }

    #[test]
    fn reads_full_width_digits_and_symbols() {
        // 全角の「（１＋２）×３」は (1+2)*3 = 9
        assert_eq!(shown("（１＋２）×３"), "9");
        assert_eq!(shown("１０÷４"), "2.5");
        assert_eq!(shown("７－２＊３"), "1");
        // 日本語入力のまま「-」を打つと出る長音「ー」もマイナスとして読む
        assert_eq!(shown("５ー３"), "2");
        assert_eq!(shown("１．５／０．５"), "3");
    }

    #[test]
    fn computes_decimals_exactly() {
        // 浮動小数だと 0.30000000000000004 になるが、分数で計算するので 0.3
        assert_eq!(shown("0.1+0.2"), "0.3");
        assert_eq!(shown(".5*4"), "2");
        assert_eq!(shown("1.5*1.5"), "2.25");
    }

    #[test]
    fn rounds_to_ten_places_and_drops_trailing_zeros() {
        // 1/3 = 0.33333333333… → 11 桁目が 3 なので切り捨て
        assert_eq!(shown("1/3"), "0.3333333333");
        // 2/3 = 0.66666666666… → 11 桁目が 6 なので切り上げ
        assert_eq!(shown("2/3"), "0.6666666667");
        assert_eq!(shown("-2/3"), "-0.6666666667");
        // 0.99999999999 は 11 桁目で切り上げて、整数の 1 になる
        assert_eq!(shown("0.99999999999"), "1");
        // 10 桁目より下だけの値は 0。マイナスの 0 にはしない
        assert_eq!(shown("-0.00000000001"), "0");
        assert_eq!(shown("2.50"), "2.5");
    }

    #[test]
    fn groups_thousands_when_shown_but_not_when_copied() {
        let a = evaluate("1234567.891*1").unwrap();
        assert_eq!(a.shown, "1,234,567.891");
        assert_eq!(a.copied, "1234567.891");
        assert_eq!(shown("999+1"), "1,000");
        assert_eq!(shown("-1000*1000"), "-1,000,000");
        assert_eq!(shown("100"), "100");
    }

    #[test]
    fn accepts_thousands_separators_in_input() {
        assert_eq!(shown("1,234+1"), "1,235");
        assert_eq!(shown("１，０００＊２"), "2,000");
        assert_eq!(
            error("12,34+1"),
            "1 文字目からの「12,34」を数として読めません"
        );
    }

    #[test]
    fn refuses_to_divide_by_zero() {
        assert_eq!(evaluate("1/0"), Err(CalcError::DivideByZero));
        assert_eq!(evaluate("5/(2-2)"), Err(CalcError::DivideByZero));
        assert_eq!(error("1/0"), "0 では割れません");
    }

    #[test]
    fn says_where_the_expression_cannot_be_read() {
        assert_eq!(error("1+*2"), "3 文字目の「*」の前に数がありません");
        assert_eq!(error("1+"), "式が途中で終わっています");
        assert_eq!(error("(1+2"), "1 文字目の「(」が閉じていません");
        assert_eq!(error("1+2)"), "4 文字目の「)」に対応する「(」がありません");
        assert_eq!(error("2(3)"), "2 文字目の「(」の前に演算子がありません");
        assert_eq!(error("1 2"), "3 文字目の「2」の前に演算子がありません");
        assert_eq!(
            error("1.2.3"),
            "1 文字目からの「1.2.3」を数として読めません"
        );
        assert_eq!(error("."), "1 文字目からの「.」を数として読めません");
        assert_eq!(error("2^3"), "2 文字目の「^」は計算に使えません");
        assert_eq!(error("sqrt(4)"), "1 文字目の「s」は計算に使えません");
        assert_eq!(error("()"), "2 文字目の「)」の前に数がありません");
        // 全角で打った文字は、打ったまま出す
        assert_eq!(error("１＋＊２"), "3 文字目の「＊」の前に数がありません");
        assert_eq!(error(""), "「=」のあとに計算式を入力してください");
    }

    #[test]
    fn reports_numbers_too_large_to_compute() {
        assert_eq!(
            evaluate("99999999999999999999*99999999999999999999"),
            Err(CalcError::TooLarge)
        );
        assert_eq!(
            evaluate("1234567890123456789012345678901234567890"),
            Err(CalcError::TooLarge)
        );
        // 大きいが収まる数は、桁を落とさずに出す
        assert_eq!(
            shown("12345678901234567890*10"),
            "123,456,789,012,345,678,900"
        );
    }

    fn row(query: &str) -> (Option<String>, bool) {
        let (row, only) = row_for_query(query);
        let text = row.map(|r| match r {
            CalcRow::Answer(a) => format!("= {}", a.shown),
            CalcRow::Problem(e) => e.to_string(),
        });
        (text, only)
    }

    #[test]
    fn plain_queries_show_an_answer_only_for_readable_expressions() {
        assert_eq!(row("1+2"), (Some("= 3".into()), false));
        assert_eq!(row("（１＋２）×３"), (Some("= 9".into()), false));
        // アプリの名前、数字だけ、打ちかけの式には行を出さない
        assert_eq!(row("calc"), (None, false));
        assert_eq!(row("2024"), (None, false));
        assert_eq!(row("1+"), (None, false));
        assert_eq!(row("Tea Timer 2"), (None, false));
        assert_eq!(row(""), (None, false));
        // 読めたが計算できない式は理由を出す
        assert_eq!(row("1/0"), (Some("0 では割れません".into()), false));
    }

    #[test]
    fn equals_prefix_treats_the_query_only_as_an_expression() {
        assert_eq!(row("=1+2"), (Some("= 3".into()), true));
        assert_eq!(row("＝２＊３"), (Some("= 6".into()), true));
        // 数字だけでも答えを出す
        assert_eq!(row("=2024"), (Some("= 2,024".into()), true));
        // 何文字目かは「=」を含めて数える
        assert_eq!(row("=1+"), (Some("式が途中で終わっています".into()), true));
        assert_eq!(
            row(" =1+*2"),
            (Some("5 文字目の「*」の前に数がありません".into()), true)
        );
        assert_eq!(
            row("=calc"),
            (Some("2 文字目の「c」は計算に使えません".into()), true)
        );
        assert_eq!(
            row("="),
            (Some("「=」のあとに計算式を入力してください".into()), true)
        );
    }
}

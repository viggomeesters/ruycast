//! Offline answers for sums, units, number bases, dates and time zones.
//!
//! Precision comes first: every form must match the whole query, and anything
//! that could be a name, version, phone number or date someone searches for
//! gives no answer. No currency, no network and no logging.
//!
//! Number rule. When a number holds both separators, the last one is the
//! decimal mark (`1,234.5` and `1.234,5`). A separator that repeats groups
//! thousands (`1.234.567`). One separator followed by anything other than
//! three digits is the decimal mark (`3,5`, `0.125`). Only `1.234` and `1,234`
//! stay ambiguous: they follow the other numbers in the query, else the
//! decimal mark of the Mac's region. Two styles in one query give no answer.
mod dates;
mod number;
mod units;
mod zones;

use number::Number;
use std::path::{Path, PathBuf};

const MAX_QUERY: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The result, exactly as it is copied.
    pub text: String,
    /// How the query was read, so a misread separator or day is visible.
    pub detail: String,
}
pub struct Context {
    /// Unix seconds.
    pub now: i64,
    /// Decimal mark of the user's region, `.` or `,`.
    pub decimal: char,
    /// The system time zone database.
    pub zoneinfo: PathBuf,
    /// The local zone's file.
    pub localtime: PathBuf,
}
impl Context {
    pub fn system(now: i64, decimal: char) -> Self {
        Self {
            now,
            decimal,
            zoneinfo: Path::new("/usr/share/zoneinfo").into(),
            localtime: Path::new("/etc/localtime").into(),
        }
    }
}

pub fn answer(query: &str, context: &Context) -> Option<Answer> {
    let query = query.trim();
    if query.is_empty() || query.len() > MAX_QUERY {
        return None;
    }
    let lower = query.to_lowercase();
    // Every remaining form holds a number or a function, except `time in …` and `days until …`.
    if !lower.contains(|c: char| c.is_ascii_digit() || c == '(') {
        return zones::answer(&lower, context).or_else(|| dates::answer(&lower, context));
    }
    arithmetic(&lower, context)
        .or_else(|| bases(&lower, context))
        .or_else(|| units::answer(query, context))
        .or_else(|| zones::answer(&lower, context))
        .or_else(|| dates::answer(&lower, context))
}

/// Splits `value in target` at every separator word, first one first.
/// Separators may overlap: `12 in in cm`.
fn conversions(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.char_indices().flat_map(move |(at, _)| {
        [" in ", " to ", " naar ", " as ", " als ", "->", "→"]
            .into_iter()
            .filter(move |word| text[at..].starts_with(word))
            .map(move |word| (text[..at].trim(), text[at + word.len()..].trim()))
    })
}

fn arithmetic(text: &str, context: &Context) -> Option<Answer> {
    // A leading or trailing `=` says this is a sum, whatever it looks like.
    let stripped = text.strip_suffix('=').or_else(|| text.strip_prefix('=')).map(str::trim);
    let forced = stripped.is_some();
    let text = stripped.unwrap_or(text);
    if !forced && looks_like_a_name(text) {
        return None;
    }
    let sum = evaluate(text, context.decimal, forced)?;
    (sum.operations > 0).then(|| Answer {
        text: sum.value.format(sum.decimal),
        detail: sum.reading,
    })
}

/// Numbers with only `-` or `/` between them, at least one without spaces, are
/// more often a date, range, ratio, phone number, address or product code than
/// a sum: `2023/2024`, `9.30-17.00`, `747-400`. So is a spaced date. One
/// division that cannot be a day, month or year is a sum after all: `100/4`.
fn looks_like_a_name(text: &str) -> bool {
    let mark = |c: char| matches!(c, '-' | '–' | '−' | '/');
    if text.starts_with('+') {
        return true;
    }
    if !text.chars().all(|c| c.is_ascii_digit() || mark(c) || matches!(c, '.' | ',' | ' ')) {
        return false;
    }
    if let Some((Ok(a), Ok(b))) = text.split_once('/').map(|(a, b)| (a.parse::<u32>(), b.parse::<u32>())) {
        if a > 31 && !(1900..=2100).contains(&a) && a != b {
            return false;
        }
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.windows(3).any(|w| w[0].is_ascii_digit() && mark(w[1]) && w[2].is_ascii_digit()) {
        return true;
    }
    let parts: Vec<Option<u32>> = text.split(mark).map(|part| part.trim().parse().ok()).collect();
    let [Some(a), Some(b), Some(c)] = parts[..] else { return false };
    let (day, year) = (|n| (1..=31).contains(&n), |n| (1900..=2100).contains(&n));
    day(b) && ((day(a) && year(c)) || (year(a) && day(c)))
}

fn bases(text: &str, context: &Context) -> Option<Answer> {
    conversions(text).find_map(|(left, right)| {
        let prefixed = ["0x", "0b", "0o"].iter().any(|p| left.contains(p));
        let base = match right {
            "hex" | "hexadecimal" | "hexadecimaal" => 16,
            "binary" | "bin" | "binair" => 2,
            "octal" | "octaal" => 8,
            // Without a prefix this converts nothing, and `dec` is a month.
            "decimal" | "decimaal" | "dec" if prefixed => 10,
            _ => return None,
        };
        if looks_like_a_name(left) {
            return None;
        }
        let sum = evaluate(left, context.decimal, false)?;
        let value = sum.value.integer()?;
        let (sign, size) = (if value < 0 { "-" } else { "" }, value.unsigned_abs());
        Some(Answer {
            text: match base {
                16 => format!("{sign}0x{size:X}"),
                8 => format!("{sign}0o{size:o}"),
                2 => format!("{sign}0b{size:b}"),
                _ => format!("{sign}{size}"),
            },
            detail: format!("{} · base {base}", sum.reading),
        })
    })
}

struct Sum {
    value: Number,
    operations: usize,
    reading: String,
    decimal: char,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Literal(String),
    Based(i128, String),
    Word(String),
    /// `+ - * / ^ % ( ) ,` and `°`; `,` is always an argument separator here.
    Mark(char),
}

/// The value of a whole expression, or nothing when any part is not a sum.
fn evaluate(text: &str, decimal: char, leading_zeros: bool) -> Option<Sum> {
    let tokens = tokenize(text)?;
    let decimal = style(&tokens, decimal)?;
    let mut parser = Parser { tokens: &tokens, at: 0, operations: 0, decimal, leading_zeros };
    let value = parser.sum()?;
    if parser.at != tokens.len() || value.percent {
        return None;
    }
    let reading = reading(&tokens, decimal);
    Some(Sum { value: value.number, operations: parser.operations, reading, decimal })
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = vec![];
    let mut calls: Vec<bool> = vec![];
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        if c.is_whitespace() {
            at += 1;
            continue;
        }
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        if c.is_ascii_digit() || (c == '.' && digit(next)) {
            let radix = match (c, next) {
                ('0', Some('x')) => 16,
                ('0', Some('b')) => 2,
                ('0', Some('o')) => 8,
                _ => 10,
            };
            let start = at;
            if radix != 10 {
                at += 2;
                while chars.get(at).is_some_and(|c| c.is_ascii_alphanumeric()) {
                    at += 1;
                }
                let digits: String = chars[start + 2..at].iter().collect();
                let value = i128::from_str_radix(&digits, radix).ok()?;
                let sign: String = chars[start..start + 2].iter().collect();
                tokens.push(Token::Based(value, format!("{sign}{}", digits.to_uppercase())));
                continue;
            }
            // In `max(1,2)` the comma separates; `max(1,5; 2)` uses `;` instead.
            let list = calls.last() == Some(&true) && !text.contains(';');
            while let Some(&c) = chars.get(at) {
                let separator = c == '.' || (c == ',' && !list);
                if !c.is_ascii_digit() && !(separator && digit(chars.get(at + 1).copied())) {
                    break;
                }
                at += 1;
            }
            tokens.push(Token::Literal(chars[start..at].iter().collect()));
            continue;
        }
        if c.is_alphabetic() {
            let start = at;
            while chars.get(at).is_some_and(|c| c.is_alphanumeric()) {
                at += 1;
            }
            let word: String = chars[start..at].iter().collect();
            if word == "x" {
                // Only a spaced x multiplies: 1920x1080 is a size.
                let spaced = |c: Option<&char>| c.is_some_and(|c| c.is_whitespace());
                if start == 0 || !spaced(chars.get(start - 1)) || !spaced(chars.get(at)) {
                    return None;
                }
                tokens.push(Token::Mark('*'));
            } else {
                tokens.push(Token::Word(word));
            }
            continue;
        }
        at += 1;
        tokens.push(Token::Mark(match c {
            '*' if next == Some('*') => {
                at += 1;
                '^'
            }
            '*' | '×' | '·' => '*',
            '/' | '÷' => '/',
            '-' | '−' | '–' => '-',
            ',' | ';' => ',',
            '√' => {
                tokens.push(Token::Word("sqrt".into()));
                continue;
            }
            '+' | '^' | '%' | '°' => c,
            '(' => {
                calls.push(matches!(tokens.last(), Some(Token::Word(_))));
                c
            }
            ')' => {
                calls.pop();
                c
            }
            _ => return None,
        }));
    }
    Some(tokens)
}

/// The decimal mark this literal proves, or none when it could be either.
fn literal_style(text: &str) -> Option<Option<char>> {
    let other = |c| if c == '.' { ',' } else { '.' };
    let Some(last) = text.rfind(['.', ',']) else { return Some(None) };
    let mark = text[last..].chars().next()?;
    let (head, tail) = (&text[..last], &text[last + 1..]);
    if head.contains(other(mark)) {
        return (!head.contains(mark) && grouped(head, other(mark))).then_some(Some(mark));
    }
    if head.contains(mark) {
        return grouped(text, mark).then(|| Some(other(mark)));
    }
    let ambiguous = tail.len() == 3 && (1..=3).contains(&head.len()) && !head.starts_with('0');
    Some((!ambiguous).then_some(mark))
}
fn grouped(text: &str, mark: char) -> bool {
    let mut groups = text.split(mark);
    groups.next().is_some_and(|g| (1..=3).contains(&g.len()) && !g.starts_with('0'))
        && groups.all(|g| g.len() == 3)
}
fn style(tokens: &[Token], fallback: char) -> Option<char> {
    let mut found = None;
    for token in tokens {
        let Token::Literal(text) = token else { continue };
        if let Some(mark) = literal_style(text)? {
            if found.is_some_and(|f| f != mark) {
                return None;
            }
            found = Some(mark);
        }
    }
    Some(found.unwrap_or(fallback))
}
/// The digits without grouping and with a period as decimal mark.
fn plain(text: &str, decimal: char) -> String {
    let text: String = text
        .chars()
        .filter_map(|c| match c {
            '.' | ',' if c == decimal => Some('.'),
            '.' | ',' => None,
            c => Some(c),
        })
        .collect();
    if text.starts_with('.') { format!("0{text}") } else { text }
}
fn number(text: &str, decimal: char, leading_zeros: bool) -> Option<Number> {
    let plain = plain(text, decimal);
    // 06… and 020… are phone numbers, 007 is a name.
    if plain.len() > 1 && plain.starts_with('0') && !plain.starts_with("0.") && !leading_zeros {
        return None;
    }
    Number::parse(&plain)
}

fn reading(tokens: &[Token], decimal: char) -> String {
    let mut text = String::new();
    let mut unary = true;
    for (at, token) in tokens.iter().enumerate() {
        let mut operator = false;
        match token {
            // As typed, without the grouping that was read away.
            Token::Literal(literal) => {
                let digits = plain(literal, decimal);
                text.push_str(&if decimal == ',' { digits.replace('.', ",") } else { digits });
            }
            Token::Based(_, literal) => text.push_str(literal),
            Token::Word(word) if matches!(word.as_str(), "of" | "van" | "mod") => {
                text.push_str(&format!(" {word} "));
                operator = true;
            }
            Token::Word(word) => {
                let bracket = tokens.get(at + 1) == Some(&Token::Mark('('));
                let root = matches!(word.as_str(), "sqrt" | "wortel") && !bracket;
                text.push_str(match word.as_str() {
                    _ if root => "√",
                    "deg" => "°",
                    word => word,
                });
            }
            Token::Mark(',') => text.push_str("; "),
            Token::Mark('-') if unary => text.push('−'),
            Token::Mark(mark @ ('+' | '-' | '*' | '/')) => {
                let sign = match mark { '-' => '−', '*' => '×', '/' => '÷', _ => '+' };
                text.push_str(&format!(" {sign} "));
            }
            Token::Mark(mark) => text.push(*mark),
        }
        unary = operator || matches!(token, Token::Mark(c) if !matches!(c, ')' | '%' | '°'));
    }
    text
}

#[derive(Clone, Copy)]
struct Value {
    number: Number,
    percent: bool,
}
impl Value {
    /// A percentage outside `a ± b%` is just that fraction.
    fn plain(self) -> Option<Number> {
        if self.percent { self.number.divide(Number::whole(100)) } else { Some(self.number) }
    }
}
struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    operations: usize,
    decimal: char,
    leading_zeros: bool,
}
impl Parser<'_> {
    fn mark(&mut self, marks: &[char]) -> Option<char> {
        match self.tokens.get(self.at) {
            Some(Token::Mark(c)) if marks.contains(c) => {
                self.at += 1;
                Some(*c)
            }
            _ => None,
        }
    }
    fn word(&mut self, words: &[&str]) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Word(w)) if words.contains(&w.as_str()));
        self.at += usize::from(found);
        found
    }
    fn sum(&mut self) -> Option<Value> {
        let mut left = self.product()?;
        while let Some(mark) = self.mark(&['+', '-']) {
            let right = self.product()?;
            self.operations += 1;
            if left.percent {
                return None;
            }
            // 100 + 19% adds nineteen percent of the hundred.
            let amount = if right.percent {
                left.number.multiply(right.number)?.divide(Number::whole(100))?
            } else {
                right.number
            };
            left.number = if mark == '+' { left.number.add(amount)? } else { left.number.subtract(amount)? };
        }
        Some(left)
    }
    fn product(&mut self) -> Option<Value> {
        let mut left = self.unary()?;
        loop {
            let of = left.percent && self.word(&["of", "van"]);
            let mark = if of { Some('*') } else { self.mark(&['*', '/']) };
            let modulo = mark.is_none() && self.word(&["mod"]);
            if mark.is_none() && !modulo {
                return Some(left);
            }
            let right = self.unary()?.plain()?;
            self.operations += 1;
            let a = left.plain()?;
            left = Value {
                number: match mark {
                    Some('*') => a.multiply(right)?,
                    Some(_) => a.divide(right)?,
                    None => a.remainder(right)?,
                },
                percent: false,
            };
        }
    }
    fn unary(&mut self) -> Option<Value> {
        if self.mark(&['-']).is_some() {
            let value = self.unary()?;
            return Some(Value { number: value.number.negate()?, ..value });
        }
        self.power()
    }
    fn power(&mut self) -> Option<Value> {
        let base = self.postfix()?;
        if self.mark(&['^']).is_none() {
            return Some(base);
        }
        let exponent = self.unary()?.plain()?;
        self.operations += 1;
        Some(Value { number: base.plain()?.power(exponent)?, percent: false })
    }
    fn postfix(&mut self) -> Option<Value> {
        let number = self.primary()?;
        if self.mark(&['°']).is_some() || self.word(&["deg"]) {
            return Some(Value { number: Number::real(number.value().to_radians())?, percent: false });
        }
        Some(Value { number, percent: self.mark(&['%']).is_some() })
    }
    fn primary(&mut self) -> Option<Number> {
        if self.mark(&['(']).is_some() {
            let value = self.sum()?.plain()?;
            self.mark(&[')'])?;
            return Some(value);
        }
        let token = self.tokens.get(self.at)?.clone();
        self.at += 1;
        match token {
            Token::Literal(text) => number(&text, self.decimal, self.leading_zeros),
            Token::Based(value, _) => Some(Number::whole(value)),
            Token::Word(word) if word == "pi" || word == "π" => Number::real(std::f64::consts::PI),
            Token::Word(word) => self.call(&word),
            Token::Mark(_) => None,
        }
    }
    fn call(&mut self, name: &str) -> Option<Number> {
        let root = matches!(name, "sqrt" | "wortel");
        let mut arguments = vec![];
        if self.mark(&['(']).is_some() {
            loop {
                arguments.push(self.sum()?.plain()?);
                if self.mark(&[',']).is_none() {
                    break;
                }
            }
            self.mark(&[')'])?;
        } else if root {
            // √16 and `sqrt 16` read naturally; other functions need brackets.
            arguments.push(self.primary()?);
        } else {
            return None;
        }
        self.operations += 1;
        if matches!(name, "min" | "max") {
            if arguments.len() < 2 {
                return None;
            }
            return arguments.into_iter().reduce(|a, b| {
                if (a.value() < b.value()) == (name == "min") { a } else { b }
            });
        }
        if name == "round" && arguments.len() == 2 {
            let places = u32::try_from(arguments[1].integer()?).ok().filter(|p| *p <= 12)?;
            let scale = Number::whole(10i128.pow(places));
            return arguments[0].multiply(scale)?.round()?.divide(scale);
        }
        let [argument] = arguments[..] else { return None };
        let x = argument.value();
        match name {
            "sqrt" | "wortel" => argument.root(),
            "abs" => argument.absolute(),
            "round" => argument.round(),
            "floor" => argument.floor(),
            "ceil" => argument.ceil(),
            "sin" => Number::trigonometric(x.sin()),
            "cos" => Number::trigonometric(x.cos()),
            "tan" => Number::trigonometric(x.tan()),
            "asin" => Number::real(x.asin()),
            "acos" => Number::real(x.acos()),
            "atan" => Number::real(x.atan()),
            "ln" => Number::real(x.ln()),
            "log" => Number::real(x.log10()),
            "log2" => Number::real(x.log2()),
            "exp" => Number::real(x.exp()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;

//! Numbers that stay exact: a fraction for as long as it fits, and a float
//! only after a root, a trigonometric function or an overflow.
#[derive(Clone, Copy, Debug)]
pub struct Number {
    value: f64,
    /// Lowest terms, denominator above zero.
    exact: Option<(i128, i128)>,
}
/// Digits shown when a result has no short exact form.
const DIGITS: usize = 15;

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
impl Number {
    pub fn whole(value: i128) -> Self {
        Self { value: value as f64, exact: Some((value, 1)) }
    }
    /// Not a number and infinity have no answer. A float a hair away from a
    /// whole number is that number, as in `log(1000)` and `27^(1/3)`.
    pub fn real(value: f64) -> Option<Self> {
        let whole = value.round();
        if whole != 0. && whole.abs() < 1e15 && (value - whole).abs() < 1e-14 * whole.abs() {
            return Some(Self::whole(whole as i128));
        }
        value.is_finite().then_some(Self { value, exact: None })
    }
    fn fraction(numerator: i128, denominator: i128) -> Option<Self> {
        let divisor = i128::try_from(gcd(numerator.unsigned_abs(), denominator.unsigned_abs())).ok().filter(|d| *d != 0)?;
        let (mut n, mut d) = (numerator.checked_div(divisor)?, denominator.checked_div(divisor)?);
        if d < 0 {
            (n, d) = (n.checked_neg()?, d.checked_neg()?);
        }
        (d != 0).then_some(Self { value: n as f64 / d as f64, exact: Some((n, d)) })
    }
    /// `1234.50`, with a period.
    pub fn parse(text: &str) -> Option<Self> {
        let (whole, decimals) = text.split_once('.').unwrap_or((text, ""));
        let exact = || {
            let digits: i128 = format!("{whole}{decimals}").parse().ok()?;
            Self::fraction(digits, 10i128.checked_pow(u32::try_from(decimals.len()).ok()?)?)
        };
        exact().or_else(|| Self::real(text.parse().ok()?))
    }
    pub fn value(self) -> f64 {
        self.value
    }
    pub fn integer(self) -> Option<i128> {
        self.exact.filter(|(_, d)| *d == 1).map(|(n, _)| n)
    }
    fn combine(
        self,
        other: Self,
        exact: impl Fn((i128, i128), (i128, i128)) -> Option<(i128, i128)>,
        real: impl Fn(f64, f64) -> f64,
    ) -> Option<Self> {
        self.exact
            .zip(other.exact)
            .and_then(|(a, b)| exact(a, b))
            .and_then(|(n, d)| Self::fraction(n, d))
            .or_else(|| Self::real(real(self.value, other.value)))
    }
    pub fn negate(self) -> Option<Self> {
        Self::whole(0).subtract(self)
    }
    pub fn add(self, other: Self) -> Option<Self> {
        let exact = |(a, b): (i128, i128), (c, d): (i128, i128)| {
            Some((a.checked_mul(d)?.checked_add(c.checked_mul(b)?)?, b.checked_mul(d)?))
        };
        self.combine(other, exact, |a, b| a + b)
    }
    pub fn subtract(self, other: Self) -> Option<Self> {
        let exact = |(a, b): (i128, i128), (c, d): (i128, i128)| {
            Some((a.checked_mul(d)?.checked_sub(c.checked_mul(b)?)?, b.checked_mul(d)?))
        };
        self.combine(other, exact, |a, b| a - b)
    }
    pub fn multiply(self, other: Self) -> Option<Self> {
        self.combine(other, |(a, b), (c, d)| Some((a.checked_mul(c)?, b.checked_mul(d)?)), |a, b| a * b)
    }
    pub fn divide(self, other: Self) -> Option<Self> {
        if other.value == 0. {
            return None;
        }
        self.combine(other, |(a, b), (c, d)| Some((a.checked_mul(d)?, b.checked_mul(c)?)), |a, b| a / b)
    }
    /// The remainder has the sign of the divisor's size: never negative.
    pub fn remainder(self, other: Self) -> Option<Self> {
        let size = other.absolute()?;
        self.subtract(size.multiply(self.divide(size)?.floor()?)?)
    }
    pub fn power(self, other: Self) -> Option<Self> {
        if self.value == 0. && other.value <= 0. {
            return None;
        }
        let exact = |(a, b): (i128, i128), (c, d): (i128, i128)| {
            let size = u32::try_from(c.unsigned_abs()).ok().filter(|_| d == 1)?;
            let (n, d) = (a.checked_pow(size)?, b.checked_pow(size)?);
            Some(if c < 0 { (d, n) } else { (n, d) })
        };
        self.combine(other, exact, f64::powf)
    }
    pub fn absolute(self) -> Option<Self> {
        if self.value < 0. { self.negate() } else { Some(self) }
    }
    pub fn floor(self) -> Option<Self> {
        match self.exact {
            Some((n, d)) => n.checked_div_euclid(d).map(Self::whole),
            None => Self::rounded(self.value.floor()),
        }
    }
    pub fn ceil(self) -> Option<Self> {
        self.negate()?.floor()?.negate()
    }
    /// A half rounds away from zero.
    pub fn round(self) -> Option<Self> {
        match self.exact {
            Some((n, d)) => {
                let twice = i128::try_from(n.unsigned_abs()).ok()?.checked_mul(2)?.checked_add(d)?;
                let size = Self::whole(twice.checked_div(d.checked_mul(2)?)?);
                if n < 0 { size.negate() } else { Some(size) }
            }
            None => Self::rounded(self.value.round()),
        }
    }
    fn rounded(value: f64) -> Option<Self> {
        if value.abs() < 9e15 { Some(Self::whole(value as i128)) } else { Self::real(value) }
    }
    pub fn root(self) -> Option<Self> {
        let whole = |n: i128| {
            let root = (n as f64).sqrt().round() as i128;
            (n >= 0 && root.checked_mul(root) == Some(n)).then_some(root)
        };
        self.exact
            .and_then(|(n, d)| Self::fraction(whole(n)?, whole(d)?))
            .or_else(|| Self::real(self.value.sqrt()))
    }
    /// Sines and the like, without the noise of an inexact pi: cos(90°) is 0.
    pub fn trigonometric(value: f64) -> Option<Self> {
        let half = (value * 2.).round();
        if (value * 2. - half).abs() < 1e-14 && half.abs() < 1e6 {
            return Self::fraction(half as i128, 2);
        }
        // tan(90°) is undefined, not sixteen quadrillion.
        (value.abs() < 1e14).then(|| Self::real(value))?
    }
    pub fn format(self, decimal: char) -> String {
        let text = self.exact.and_then(terminating).unwrap_or_else(|| significant(self.value));
        if decimal == ',' { text.replace('.', ",") } else { text }
    }
}
/// The full decimal form, when it ends within a readable number of digits.
fn terminating((numerator, denominator): (i128, i128)) -> Option<String> {
    if denominator == 1 {
        return Some(numerator.to_string());
    }
    let (mut scaled, mut places) = (numerator, 0);
    let mut rest = denominator;
    while rest != 1 {
        scaled = scaled.checked_mul(10)?;
        places += 1;
        let divisor = i128::try_from(gcd(scaled.unsigned_abs(), rest.unsigned_abs())).ok()?;
        if divisor == 1 {
            return None;
        }
        (scaled, rest) = (scaled / divisor, rest / divisor);
    }
    let digits = scaled.unsigned_abs().to_string();
    if digits.len() > 24 || places > 24 {
        return None;
    }
    let digits = format!("{digits:0>width$}", width = places + 1);
    let (whole, decimals) = digits.split_at(digits.len() - places);
    let sign = if scaled < 0 { "-" } else { "" };
    Some(format!("{sign}{whole}.{}", decimals.trim_end_matches('0')))
}
fn significant(value: f64) -> String {
    if value == 0. {
        return "0".into();
    }
    let trim = |text: &str| {
        if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text.to_owned() }
    };
    let scientific = format!("{value:.*e}", DIGITS - 1);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-7..DIGITS as i32).contains(&exponent) {
        let places = (DIGITS as i32 - 1 - exponent) as usize;
        trim(&format!("{value:.places$}"))
    } else {
        format!("{}e{exponent}", trim(mantissa))
    }
}

//! Unit conversion with an explicit target: `10 km in miles`.
use super::{conversions, evaluate, looks_like_a_name, number::Number, Answer, Context};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Length,
    Mass,
    Temperature,
    Area,
    Volume,
    Speed,
    Data,
    Time,
    Energy,
    Pressure,
}
use Kind::*;

/// Kind, label, size in the kind's base unit, names. US customary volumes.
/// Months and years are left out: their length is not fixed.
#[rustfmt::skip]
const UNITS: &[(Kind, &str, &str, &[&str])] = &[
    (Length, "mm", "0.001", &["mm", "millimeter", "millimeters", "millimetre", "millimetres"]),
    (Length, "cm", "0.01", &["cm", "centimeter", "centimeters", "centimetre", "centimetres"]),
    (Length, "m", "1", &["m", "meter", "meters", "metre", "metres"]),
    (Length, "km", "1000", &["km", "kilometer", "kilometers", "kilometre", "kilometres"]),
    (Length, "in", "0.0254", &["in", "inch", "inches", "\""]),
    (Length, "ft", "0.3048", &["ft", "foot", "feet", "voet"]),
    (Length, "yd", "0.9144", &["yd", "yard", "yards"]),
    (Length, "mi", "1609.344", &["mi", "mile", "miles", "mijl"]),
    (Length, "nmi", "1852", &["nmi", "nautical mile", "nautical miles", "zeemijl"]),
    (Mass, "mg", "0.000001", &["mg", "milligram", "milligrams"]),
    (Mass, "g", "0.001", &["g", "gram", "grams"]),
    (Mass, "kg", "1", &["kg", "kilo", "kilogram", "kilograms"]),
    (Mass, "t", "1000", &["tonne", "tonnes", "ton"]),
    (Mass, "oz", "0.028349523125", &["oz", "ounce", "ounces"]),
    (Mass, "lb", "0.45359237", &["lb", "lbs", "pound", "pounds"]),
    (Mass, "st", "6.35029318", &["stone"]),
    (Temperature, "°C", "0", &["c", "°c", "celsius"]),
    (Temperature, "°F", "0", &["f", "°f", "fahrenheit"]),
    (Temperature, "K", "0", &["k", "kelvin"]),
    (Area, "cm²", "0.0001", &["cm2", "cm²"]),
    (Area, "m²", "1", &["m2", "m²", "sqm", "square meter", "square meters", "vierkante meter"]),
    (Area, "km²", "1000000", &["km2", "km²", "square kilometer", "square kilometers"]),
    (Area, "ha", "10000", &["ha", "hectare", "hectares"]),
    (Area, "acre", "4046.8564224", &["acre", "acres"]),
    (Area, "ft²", "0.09290304", &["ft2", "ft²", "sqft", "sq ft", "square foot", "square feet"]),
    (Area, "mi²", "2589988.110336", &["mi2", "mi²", "square mile", "square miles"]),
    (Volume, "ml", "0.001", &["ml", "milliliter", "milliliters", "millilitre", "millilitres"]),
    (Volume, "cl", "0.01", &["cl", "centiliter", "centiliters"]),
    (Volume, "dl", "0.1", &["dl", "deciliter", "deciliters"]),
    (Volume, "l", "1", &["l", "liter", "liters", "litre", "litres"]),
    (Volume, "m³", "1000", &["m3", "m³", "cubic meter", "cubic meters", "kuub"]),
    (Volume, "tsp", "0.00492892159375", &["tsp", "teaspoon", "teaspoons"]),
    (Volume, "tbsp", "0.01478676478125", &["tbsp", "tablespoon", "tablespoons"]),
    (Volume, "fl oz", "0.0295735295625", &["fl oz", "floz", "fluid ounce", "fluid ounces"]),
    (Volume, "cup", "0.2365882365", &["cup", "cups"]),
    (Volume, "pint", "0.473176473", &["pint", "pints"]),
    (Volume, "gal", "3.785411784", &["gal", "gallon", "gallons"]),
    (Speed, "m/s", "1", &["m/s", "mps"]),
    (Speed, "km/h", "1000/3600", &["km/h", "kmh", "kph", "km/u"]),
    (Speed, "mph", "0.44704", &["mph", "mi/h"]),
    (Speed, "kn", "1852/3600", &["kn", "knot", "knots", "knopen"]),
    (Data, "bit", "0.125", &["bit", "bits"]),
    (Data, "kbit", "125", &["kbit", "kilobit", "kilobits"]),
    (Data, "Mbit", "125000", &["mbit", "megabit", "megabits"]),
    (Data, "Gbit", "125000000", &["gbit", "gigabit", "gigabits"]),
    (Data, "Tbit", "125000000000", &["tbit", "terabit", "terabits"]),
    (Data, "byte", "1", &["byte", "bytes"]),
    (Data, "kB", "1000", &["kb", "kilobyte", "kilobytes"]),
    (Data, "MB", "1000000", &["mb", "megabyte", "megabytes"]),
    (Data, "GB", "1000000000", &["gb", "gigabyte", "gigabytes"]),
    (Data, "TB", "1000000000000", &["tb", "terabyte", "terabytes"]),
    (Data, "KiB", "1024", &["kib"]),
    (Data, "MiB", "1048576", &["mib"]),
    (Data, "GiB", "1073741824", &["gib"]),
    (Data, "TiB", "1099511627776", &["tib"]),
    (Time, "ms", "0.001", &["ms", "millisecond", "milliseconds", "milliseconde", "milliseconden"]),
    (Time, "s", "1", &["s", "sec", "second", "seconds", "seconde", "seconden"]),
    (Time, "min", "60", &["min", "minute", "minutes", "minuut", "minuten"]),
    (Time, "h", "3600", &["h", "hour", "hours", "uur", "uren"]),
    (Time, "days", "86400", &["day", "days", "dag", "dagen"]),
    (Time, "weeks", "604800", &["week", "weeks", "weken"]),
    (Energy, "J", "1", &["j", "joule", "joules"]),
    (Energy, "kJ", "1000", &["kj", "kilojoule", "kilojoules"]),
    (Energy, "cal", "4.184", &["cal", "calorie", "calories"]),
    (Energy, "kcal", "4184", &["kcal"]),
    (Energy, "Wh", "3600", &["wh"]),
    (Energy, "kWh", "3600000", &["kwh"]),
    (Energy, "MJ", "1000000", &["mj", "megajoule", "megajoules"]),
    (Energy, "BTU", "1055.05585262", &["btu"]),
    (Pressure, "Pa", "1", &["pa", "pascal"]),
    (Pressure, "hPa", "100", &["hpa"]),
    (Pressure, "kPa", "1000", &["kpa"]),
    (Pressure, "mbar", "100", &["mbar", "millibar"]),
    (Pressure, "bar", "100000", &["bar"]),
    (Pressure, "psi", "6894.757293168", &["psi"]),
    (Pressure, "atm", "101325", &["atm"]),
    (Pressure, "mmHg", "133.322387415", &["mmhg"]),
];

type Unit = &'static (Kind, &'static str, &'static str, &'static [&'static str]);

/// A unit as typed. For data the case matters: `Mb` is megabit and `MB` is
/// megabyte. A query without any capitals (`casual`) means bytes; next to
/// capitals, a lower case `mb` could be either and gives no answer.
fn named(name: &str, casual: bool) -> Option<Unit> {
    let lower = name.to_lowercase();
    if matches!(name, "Kb" | "Mb" | "Gb" | "Tb") {
        return find(&lower.replace('b', "bit"));
    }
    let unit = find(&lower)?;
    let abbreviated = unit.0 == Data && (lower.len() == 2 || lower.ends_with("ib"));
    let clear = casual || name == unit.1 || name == lower.to_uppercase();
    (!abbreviated || clear).then_some(unit)
}
fn find(name: &str) -> Option<Unit> {
    UNITS.iter().find(|unit| unit.3.contains(&name))
}
/// `10 km`, `10km` and `3 * 5 km`: the longest unit name that ends the text
/// and follows a number.
fn quantity(text: &str, casual: bool) -> Option<(&str, Unit, &str)> {
    text.char_indices()
        .filter_map(|(at, _)| {
            let head = text[..at].trim_end();
            let name = &text[at..];
            (!name.starts_with(' ') && head.ends_with(|c: char| c.is_ascii_digit() || c == ')'))
                .then(|| Some((head, named(name, casual)?, name)))?
        })
        .next()
}
fn size(unit: Unit) -> Option<Number> {
    let (a, b) = unit.2.split_once('/').unwrap_or((unit.2, "1"));
    Number::parse(a)?.divide(Number::parse(b)?)
}
fn kelvin(value: Number, unit: &str) -> Option<Number> {
    match unit {
        "°C" => value.add(Number::parse("273.15")?),
        "°F" => value.add(Number::parse("459.67")?)?.divide(Number::parse("1.8")?),
        _ => Some(value),
    }
}
fn from_kelvin(value: Number, unit: &str) -> Option<Number> {
    match unit {
        "°C" => value.subtract(Number::parse("273.15")?),
        "°F" => value.multiply(Number::parse("1.8")?)?.subtract(Number::parse("459.67")?),
        _ => Some(value),
    }
}
/// The unit word that goes with a value: `1 day`, `2 days`, `2 dagen`.
pub fn label(unit: &str, one: bool, dutch: bool) -> &str {
    match (unit, one, dutch) {
        ("days", true, false) => "day",
        ("days", true, true) => "dag",
        ("days", false, true) => "dagen",
        ("weeks", true, false) => "week",
        ("weeks", true, true) => "week",
        ("weeks", false, true) => "weken",
        ("cup", false, _) => "cups",
        ("pint", false, _) => "pints",
        ("acre", false, false) => "acres",
        ("byte", false, false) => "bytes",
        ("bit", false, false) => "bits",
        ("h", _, true) => "uur",
        _ => unit,
    }
}
const DUTCH: &[&str] = &["dag", "dagen", "weken", "uur", "uren", "minuut", "minuten", "seconde", "seconden", "voet", "mijl", "knopen", "km/u", "vierkante meter"];

pub fn answer(text: &str, context: &Context) -> Option<Answer> {
    let text = text.trim_end_matches('?');
    // Keyword search is on lower case, unit names keep the typed case.
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let found = conversions(&lower).find_map(|(left, right)| {
        let at = |part: &str| part.as_ptr() as usize - lower.as_ptr() as usize;
        let (left, right) = (text.get(at(left)..at(left) + left.len())?, text.get(at(right)..at(right) + right.len())?);
        let casual = !text.chars().any(char::is_uppercase);
        let target = named(right, casual)?;
        let (amount, unit, name) = quantity(left, casual)?;
        if unit.0 != target.0 || unit.1 == target.1 || looks_like_a_name(amount) {
            return None;
        }
        let sum = evaluate(&amount.to_lowercase(), context.decimal, false)?;
        let result = if unit.0 == Temperature {
            let kelvin = kelvin(sum.value, unit.1)?;
            // Below absolute zero there is nothing to convert.
            if kelvin.value() < 0. {
                return None;
            }
            from_kelvin(kelvin, target.1)?
        } else {
            sum.value.multiply(size(unit)?)?.divide(size(target)?)?
        };
        let dutch = lower.contains(" naar ") || lower.contains(" als ")
            || [name, right].iter().any(|n| DUTCH.contains(&n.to_lowercase().as_str()));
        let one = |n: Number| n.integer() == Some(1);
        Some(Answer {
            text: format!("{} {}", result.format(sum.decimal), label(target.1, one(result), dutch)),
            detail: format!("{} {}", sum.reading, label(unit.1, one(sum.value), dutch)),
        })
    });
    found
}

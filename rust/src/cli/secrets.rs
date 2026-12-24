//! Reads password arguments for `ruycast run --secrets`. They never come from
//! the command line, where other processes and the shell history see them.
use crate::Result;
use serde_json::{Map, Value};
use std::io::{self, BufRead, BufReader, IsTerminal, Read};

use rustcast_core::script_folder::VALUE_BYTES as LIMIT;

/// One line for each name: from a pipe, or typed without being shown.
pub fn read(names: &[&str]) -> Result<Value> {
    if !io::stdin().is_terminal() {
        return lines(names, io::stdin().lock());
    }
    let typed = names.iter().map(|name| Ok(((*name).to_owned(), hidden(name)?.into()))).collect::<Result<Map<_, _>>>()?;
    Ok(Value::Object(typed))
}
fn lines(names: &[&str], input: impl Read) -> Result<Value> {
    let mut values = Map::new();
    let mut input = BufReader::new(input);
    for name in names {
        let mut line = vec![];
        // Room for the end of the line, and one more to see that it is longer.
        let size = input.by_ref().take(LIMIT as u64 + 3).read_until(b'\n', &mut line).map_err(|error| error.to_string())?;
        if size == 0 {
            return Err(format!("Give {} lines on standard input: {}.", names.len(), names.join(", ")));
        }
        if line.pop_if(|last| *last == b'\n').is_some() {
            line.pop_if(|last| *last == b'\r');
        }
        values.insert((*name).into(), checked(name, line)?.into());
    }
    Ok(Value::Object(values))
}
fn checked(name: &str, bytes: Vec<u8>) -> Result<String> {
    if bytes.len() > LIMIT {
        return Err(format!("{name} is longer than {LIMIT} bytes."));
    }
    String::from_utf8(bytes).map_err(|_| "A password must be text.".into())
}
/// macOS asks on the terminal itself and also restores it after Control-C.
#[cfg(target_os = "macos")]
fn hidden(name: &str) -> Result<String> {
    use std::ffi::{c_char, c_int, CStr, CString};
    extern "C" {
        fn readpassphrase(prompt: *const c_char, buffer: *mut c_char, size: usize, flags: c_int) -> *mut c_char;
    }
    const REQUIRE_TERMINAL: c_int = 2;
    let prompt = CString::new(format!("{name}: ")).map_err(|_| "Invalid name.")?;
    // The system cuts what does not fit, so there is room to see it.
    let mut buffer = vec![0u8; LIMIT + 2];
    // SAFETY: the buffer has this size and gets a string that ends in it.
    let answer = unsafe { readpassphrase(prompt.as_ptr(), buffer.as_mut_ptr().cast(), buffer.len(), REQUIRE_TERMINAL) };
    if answer.is_null() {
        return Err("Nothing was typed.".into());
    }
    let text = CStr::from_bytes_until_nul(&buffer).map_err(|_| "The password is too long.")?;
    checked(name, text.to_bytes().to_vec())
}
#[cfg(not(target_os = "macos"))]
fn hidden(_: &str) -> Result<String> {
    Err("Pipe the passwords in, one line each.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn each_line_is_one_password_in_order() {
        assert_eq!(lines(&["Token", "Pin"], "own key\n\nrest".as_bytes()).unwrap(), json!({"Token":"own key","Pin":""}));
        let error = lines(&["Token", "Pin"], "own key".as_bytes()).unwrap_err();
        assert!(error.contains("2 lines") && error.contains("Pin") && !error.contains("own key"), "{error}");
        let longest = "x".repeat(LIMIT);
        assert_eq!(lines(&["A", "B"], format!("{longest}\r\n{longest}").as_bytes()).unwrap(), json!({"A":longest,"B":longest}));
        for long in [format!("{longest}y\n"), format!("{longest}yyyy")] {
            assert!(lines(&["A"], long.as_bytes()).unwrap_err().contains("A is longer"));
        }
    }
}

//! Bounded reading of clipboard exports for `clipboard import`.
use crate::{parse, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufReader, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};

// Count a conservative lower bound of compact JSON while serde consumes the
// original bytes. This bounds strings and Value nodes before AST allocation;
// whitespace and numeric spelling must not invalidate compactable exports.
pub struct ImportReader<R> { pub input:R, remaining:usize, string:bool, escape:bool, unicode:u8, primitive:bool }
impl<R:Read> ImportReader<R> {
    pub fn new(input:R,remaining:usize)->Self {Self{input,remaining,string:false,escape:false,unicode:0,primitive:false}}
}
impl<R:Read> Read for ImportReader<R> {
    fn read(&mut self,buffer:&mut [u8])->io::Result<usize> {
        let count=self.input.read(buffer)?;
        for &byte in &buffer[..count] {
            let charge=if self.string {
                if self.unicode>0 {self.unicode-=1;false}
                else if self.escape {self.escape=false;if byte==b'u'{self.unicode=4;}true}
                else if byte==b'\\' {self.escape=true;false}
                else {if byte==b'"'{self.string=false;}true}
            }else if byte.is_ascii_whitespace(){self.primitive=false;false}
            else if byte==b'"'{self.string=true;self.primitive=false;true}
            else if b"{}[]:,".contains(&byte){self.primitive=false;true}
            else {let first=!self.primitive;self.primitive=true;first};
            if charge {self.remaining=self.remaining.checked_sub(1).ok_or_else(||io::Error::other("Clipboard import exceeds the 1 MiB local request limit before allocation."))?;}
        }
        Ok(count)
    }
}
pub fn clipboard_import_request(raw: &str) -> Result<Value> {
    // The existing transport accepts 1 MiB requests and at most 256 MiB
    // replies/exports. Raw pretty/escaped JSON is not the compact wire frame.
    const EXPORT_BYTES: u64 = 256 * 1024 * 1024;
    const REQUEST_BYTES: usize = 1_048_576;
    let items = if let Some(path) = raw.strip_prefix('@') {
        let mut file = OpenOptions::new().read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path).map_err(|e|format!("Cannot open clipboard import JSON: {e}"))?;
        let before = file.metadata().map_err(|e|e.to_string())?;
        if !before.is_file() { return Err("Clipboard import requires a regular JSON file.".into()); }
        if before.len() > EXPORT_BYTES { return Err("Clipboard import file exceeds the existing 256 MiB export limit.".into()); }
        let mut bounded = BufReader::new((&mut file).take(EXPORT_BYTES + 1));
        let value = serde_json::from_reader(ImportReader::new(&mut bounded,REQUEST_BYTES-1)).map_err(|e|e.to_string())?;
        if bounded.get_ref().limit() == 0 { return Err("Clipboard import file grew beyond 256 MiB while reading.".into()); }
        let after = file.metadata().map_err(|e|e.to_string())?;
        let current = fs::symlink_metadata(path).map_err(|e|e.to_string())?;
        let identity = |m:&fs::Metadata| (m.dev(),m.ino(),m.len(),m.mtime(),m.mtime_nsec(),m.ctime(),m.ctime_nsec());
        if !current.is_file() || identity(&before) != identity(&after) || identity(&before) != identity(&current) {
            return Err("Clipboard import file changed while reading; nothing imported.".into());
        }
        value
    } else { parse(raw.as_bytes())? };
    let mut request = json!({"op":"clipboard.import"});
    request["items"] = items;
    // Count serialized bytes without allocating another potentially huge JSON
    // string, reserving the newline required by the existing local protocol.
    struct WireBudget(usize);
    impl Write for WireBudget {
        fn write(&mut self, bytes:&[u8])->io::Result<usize> {
            self.0=self.0.checked_sub(bytes.len()).ok_or_else(||io::Error::other("Clipboard import exceeds the 1 MiB local request limit."))?;
            Ok(bytes.len())
        }
        fn flush(&mut self)->io::Result<()> { Ok(()) }
    }
    serde_json::to_writer(WireBudget(REQUEST_BYTES - 1),&request).map_err(|e|e.to_string())?;
    Ok(request)
}

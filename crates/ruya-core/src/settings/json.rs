//! A serde_json formatter that writes what System.Text.Json writes with `WriteIndented = true` and
//! the default encoder: CRLF, two-space indent, `"key": value`, floats in shortest round-trip form
//! without a trailing `.0`, and every character outside printable ASCII, plus `"&'+<>\``, escaped
//! as an uppercase `\uXXXX` (UTF-16 units).

use std::io::{self, Write};

use serde_json::ser::{CharEscape, Formatter};

#[derive(Default)]
pub(crate) struct StjFormatter {
    level: usize,
    has_value: bool,
}

impl StjFormatter {
    fn indent<W: ?Sized + Write>(&self, w: &mut W) -> io::Result<()> {
        for _ in 0..self.level {
            w.write_all(b"  ")?;
        }
        Ok(())
    }
}

fn escape_unit<W: ?Sized + Write>(w: &mut W, unit: u16) -> io::Result<()> {
    write!(w, "\\u{unit:04X}")
}

impl Formatter for StjFormatter {
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.level += 1;
        self.has_value = false;
        w.write_all(b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.level -= 1;
        if self.has_value {
            w.write_all(b"\r\n")?;
            self.indent(w)?;
        }
        w.write_all(b"]")
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        w.write_all(if first { b"\r\n" } else { b",\r\n" })?;
        self.indent(w)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.level += 1;
        self.has_value = false;
        w.write_all(b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.level -= 1;
        if self.has_value {
            w.write_all(b"\r\n")?;
            self.indent(w)?;
        }
        w.write_all(b"}")
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        w.write_all(if first { b"\r\n" } else { b",\r\n" })?;
        self.indent(w)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        w.write_all(b": ")
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    // Shortest round-trip, like .NET Core 3+. Settings values are clamped to small ranges, so the
    // exponent forms (.NET "1E+20", Rust "100000000000000000000") never come up.
    fn write_f32<W: ?Sized + Write>(&mut self, w: &mut W, value: f32) -> io::Result<()> {
        write!(w, "{value}")
    }

    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, value: f64) -> io::Result<()> {
        write!(w, "{value}")
    }

    fn write_string_fragment<W: ?Sized + Write>(&mut self, w: &mut W, fragment: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, c) in fragment.char_indices() {
            let plain = matches!(c, ' '..='~') && !matches!(c, '"' | '\\' | '&' | '\'' | '+' | '<' | '>' | '`');
            if plain {
                continue;
            }
            w.write_all(&fragment.as_bytes()[start..i])?;
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                escape_unit(w, *u)?;
            }
            start = i + c.len_utf8();
        }
        w.write_all(&fragment.as_bytes()[start..])
    }

    fn write_char_escape<W: ?Sized + Write>(&mut self, w: &mut W, escape: CharEscape) -> io::Result<()> {
        match escape {
            CharEscape::Quote => escape_unit(w, b'"' as u16),
            CharEscape::ReverseSolidus => w.write_all(b"\\\\"),
            CharEscape::Solidus => w.write_all(b"/"),
            CharEscape::Backspace => w.write_all(b"\\b"),
            CharEscape::FormFeed => w.write_all(b"\\f"),
            CharEscape::LineFeed => w.write_all(b"\\n"),
            CharEscape::CarriageReturn => w.write_all(b"\\r"),
            CharEscape::Tab => w.write_all(b"\\t"),
            CharEscape::AsciiControl(b) => escape_unit(w, b as u16),
        }
    }
}

/// `value` as System.Text.Json would write it, indented.
pub(crate) fn to_string<T: serde::Serialize>(value: &T) -> String {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, StjFormatter::default());
    value.serialize(&mut ser).expect("serializing to memory cannot fail");
    String::from_utf8(out).expect("the formatter writes ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_system_text_json() {
        let s = "a+b & <c> 'd' `e` \"f\" \\ / \n\r\t\u{8}\u{c}\u{1} \u{7f} × – “x” 😀";
        // `~` stands for a backslash, to keep this readable.
        let expected = r#""a~u002Bb ~u0026 ~u003Cc~u003E ~u0027d~u0027 ~u0060e~u0060 ~u0022f~u0022 ~~ / ~n~r~t~b~f~u0001 ~u007F ~u00D7 ~u2013 ~u201Cx~u201D ~uD83D~uDE00""#;
        assert_eq!(expected.replace('~', "\\"), to_string(&s));
    }

    #[test]
    fn floats_have_no_trailing_zero() {
        assert_eq!("[200,0.6,6.5,1.5,4]", to_string(&[200f32, 0.6, 6.5, 1.5, 4.0]).replace(['\r', '\n', ' '], ""));
    }

    #[test]
    fn nesting_and_empties() {
        let v = serde_json::json!({"a": [], "b": {}, "c": [1, {"d": null}]});
        assert_eq!(
            to_string(&v),
            "{\r\n  \"a\": [],\r\n  \"b\": {},\r\n  \"c\": [\r\n    1,\r\n    {\r\n      \"d\": null\r\n    }\r\n  ]\r\n}"
        );
    }
}

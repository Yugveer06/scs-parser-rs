use serde::ser::{Serialize, Serializer};
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};
use serde_json::Error;
use std::fs::File;
use std::io;
use std::io::Write;
use std::path::Path;

// Pretty-prints like `PrettyFormatter`, but writes f32/f64 values JS-style:
// `JSON.stringify` emits integral floats without a trailing ".0" (e.g. 38 not
// 38.0) and serializes NaN/Infinity as `null`. serde_json's formatter always
// emits "38.0", which breaks consumers expecting integers.
pub struct JsFormatter<'a> {
    inner: PrettyFormatter<'a>,
}

impl<'a> JsFormatter<'a> {
    pub fn with_indent(indent: &'a [u8]) -> Self {
        Self {
            inner: PrettyFormatter::with_indent(indent),
        }
    }
}

impl<'a> Formatter for JsFormatter<'a> {
    fn write_f32<W>(&mut self, writer: &mut W, value: f32) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.write_f64(writer, value as f64)
    }

    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if !value.is_finite() {
            return writer.write_all(b"null");
        }
        if value.fract() == 0.0 && value.abs() < 9.223372036854776e18 {
            writer.write_all((value as i64).to_string().as_bytes())
        } else {
            writer.write_all(format!("{}", value).as_bytes())
        }
    }

    fn begin_array<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.begin_array(writer)
    }
    fn end_array<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.end_array(writer)
    }
    fn begin_array_value<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.begin_array_value(writer, first)
    }
    fn end_array_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.end_array_value(writer)
    }
    fn begin_object<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.begin_object(writer)
    }
    fn end_object<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.end_object(writer)
    }
    fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.begin_object_key(writer, first)
    }
    fn begin_object_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.begin_object_value(writer)
    }
    fn end_object_value<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.inner.end_object_value(writer)
    }
}

// Wraps serde_json's serializer so that:
// - f32/f64 values are written JS-style: shortest roundtrip without a
//   trailing ".0" (Rust's Display formatting for floats).
// - uids are handled by the `Uid` newtype in types.rs, which serializes
//   itself as a hex string before reaching this serializer.
pub struct JsSerializer<W: Write, F: Formatter = CompactFormatter> {
    inner: serde_json::Serializer<W, F>,
}

impl<W: Write> JsSerializer<W, JsFormatter<'static>> {
    pub fn new(w: W) -> Self {
        Self {
            inner: serde_json::Serializer::with_formatter(w, JsFormatter::with_indent(b"  ")),
        }
    }
}

impl<'a, W: Write + 'a> Serializer for &'a mut JsSerializer<W, JsFormatter<'static>> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeTuple = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeTupleStruct = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeTupleVariant = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeMap = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeStruct = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;
    type SerializeStructVariant = serde_json::ser::Compound<'a, W, JsFormatter<'static>>;

    fn serialize_bool(self, v: bool) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_bool(v)
    }
    fn serialize_i8(self, v: i8) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_i8(v)
    }
    fn serialize_i16(self, v: i16) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_i16(v)
    }
    fn serialize_i32(self, v: i32) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_i32(v)
    }
    fn serialize_i64(self, v: i64) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_i64(v)
    }
    fn serialize_i128(self, v: i128) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_i128(v)
    }
    fn serialize_u8(self, v: u8) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_u8(v)
    }
    fn serialize_u16(self, v: u16) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_u16(v)
    }
    fn serialize_u32(self, v: u32) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_u32(v)
    }
    fn serialize_u64(self, v: u64) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_u64(v)
    }
    fn serialize_u128(self, v: u128) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_u128(v)
    }
    fn serialize_f32(self, v: f32) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_f32(v)
    }
    fn serialize_f64(self, v: f64) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_f64(v)
    }
    fn serialize_char(self, v: char) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_char(v)
    }
    fn serialize_str(self, v: &str) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_str(v)
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_bytes(v)
    }
    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_none()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_some(value)
    }
    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_unit()
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_unit_struct(name)
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        self.inner
            .serialize_unit_variant(name, variant_index, variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.inner.serialize_newtype_struct(name, value)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.inner
            .serialize_newtype_variant(name, variant_index, variant, value)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        self.inner.serialize_seq(len)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.inner.serialize_tuple(len)
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.inner.serialize_tuple_struct(name, len)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        self.inner
            .serialize_tuple_variant(name, variant_index, variant, len)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        self.inner.serialize_map(len)
    }
    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        self.inner.serialize_struct(name, len)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        self.inner
            .serialize_struct_variant(name, variant_index, variant, len)
    }
}

// Streams a slice of items as a pretty-printed JSON array, one item per
// element at indent level 1. Each item is serialized standalone and every
// line is shifted by 2 spaces, producing byte-identical output to
// pretty-serializing the whole array at once (PrettyFormatter indents each
// nesting level by 2, and the array element indent is the item's line prefix).
pub struct IndentWriter<W: Write> {
    inner: W,
    at_line_start: bool,
}

impl<W: Write> IndentWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            at_line_start: true,
        }
    }
}

impl<W: Write> Write for IndentWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut i = 0;
        while i < buf.len() {
            if self.at_line_start && buf[i] != b'\n' {
                self.inner.write_all(b"  ")?;
                self.at_line_start = false;
            }
            let rest = &buf[i..];
            if rest[0] == b'\n' {
                self.inner.write_all(b"\n")?;
                self.at_line_start = true;
                i += 1;
            } else {
                let len = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
                self.inner.write_all(&rest[..len])?;
                i += len;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub fn write_json_array<T: Serialize>(path: &Path, items: &[T]) -> io::Result<()> {
    let file = File::create(path)?;
    let mut w = io::BufWriter::new(file);
    w.write_all(b"[")?;
    let mut first = true;
    for item in items {
        if !first {
            w.write_all(b",")?;
        }
        w.write_all(b"\n")?;
        let mut indented = IndentWriter::new(&mut w);
        let mut ser = JsSerializer::new(&mut indented);
        item.serialize(&mut ser)
            .map_err(|e| io::Error::other(e.to_string()))?;
        first = false;
    }
    if !first {
        w.write_all(b"\n")?;
    }
    w.write_all(b"]")?;
    w.flush()?;
    Ok(())
}

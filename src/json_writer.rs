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
            let mut buf = itoa::Buffer::new();
            writer.write_all(buf.format(value as i64).as_bytes())
        } else {
            write!(writer, "{value}")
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

const JSON_WRITER_BUF_CAPACITY: usize = 1024 * 1024;

pub fn write_json_array<T: Serialize>(path: &Path, items: &[T]) -> io::Result<()> {
    let file = File::create(path)?;
    let mut w = io::BufWriter::with_capacity(JSON_WRITER_BUF_CAPACITY, file);
    let mut ser = JsSerializer::new(&mut w);
    items
        .serialize(&mut ser)
        .map_err(|e| io::Error::other(e.to_string()))?;
    w.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Uid;
    use serde_json::json;

    fn reference_format_f64(value: f64) -> String {
        if !value.is_finite() {
            "null".to_string()
        } else if value.fract() == 0.0 && value.abs() < 9.223372036854776e18 {
            (value as i64).to_string()
        } else {
            format!("{value}")
        }
    }

    fn js_format_f64(value: f64) -> String {
        let mut out = Vec::new();
        let mut fmt = JsFormatter::with_indent(b"  ");
        fmt.write_f64(&mut out, value).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn js_formatter_f64_matches_reference_across_edge_and_random_values() {
        let edge_cases = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            38.0,
            -42.0,
            0.1,
            0.2,
            0.3,
            -0.5,
            1e-4,
            1e-5,
            1e-6,
            1e-7,
            1e-12,
            -1e-9,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            9.223372036854775e18,
            9.223372036854776e18,
            -9.223372036854776e18,
            1e20,
            -1e25,
            f64::MAX,
            f64::MIN,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            std::f64::consts::PI,
            std::f64::consts::E,
            std::f32::consts::PI as f64,
        ];
        for v in edge_cases {
            assert_eq!(js_format_f64(v), reference_format_f64(v), "value={v:?}");
        }

        // Sweep pseudo-random f64 and f32-widened values covering coordinates,
        // rotations, and subnormal/huge magnitudes.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for i in 0..20_000u64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let v = match i % 4 {
                0 => (state as i32) as f64 / 256.0,
                1 => f32::from_bits(state as u32) as f64,
                2 => f64::from_bits(state),
                _ => ((state as i64) as f64) * 1e-12,
            };
            assert_eq!(
                js_format_f64(v),
                reference_format_f64(v),
                "bits={:#x}",
                v.to_bits()
            );
        }
    }

    #[test]
    fn uid_serializes_identical_to_lowercase_hex() {
        for v in [
            0u64,
            1,
            9,
            10,
            15,
            16,
            0xff,
            0x100,
            0xdead_beef_cafe_babe,
            u64::MAX,
        ] {
            let mut out = Vec::new();
            Uid(v).serialize(&mut JsSerializer::new(&mut out)).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), format!("\"{v:x}\""));
        }
    }

    #[test]
    fn direct_array_serialization_matches_pretty_layout() {
        let path =
            std::env::temp_dir().join(format!("scs-parser-layout-{}.json", std::process::id()));
        let items = vec![
            json!({"uid": Uid(0x1a0f), "x": 38.0, "y": -0.0, "z": 1.25, "nested": [1, 2], "emptyObj": {}, "emptyArr": [], "msg": "line1\nline2"}),
            json!({"uid": Uid(0), "tiny": 1e-7, "bad": f64::NAN}),
        ];
        write_json_array(&path, &items).unwrap();
        let actual = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        let expected = concat!(
            "[\n",
            "  {\n",
            "    \"uid\": \"1a0f\",\n",
            "    \"x\": 38,\n",
            "    \"y\": 0,\n",
            "    \"z\": 1.25,\n",
            "    \"nested\": [\n",
            "      1,\n",
            "      2\n",
            "    ],\n",
            "    \"emptyObj\": {},\n",
            "    \"emptyArr\": [],\n",
            "    \"msg\": \"line1\\nline2\"\n",
            "  },\n",
            "  {\n",
            "    \"uid\": \"0\",\n",
            "    \"tiny\": 0.0000001,\n",
            "    \"bad\": null\n",
            "  }\n",
            "]"
        );
        assert_eq!(actual, expected);
    }
}

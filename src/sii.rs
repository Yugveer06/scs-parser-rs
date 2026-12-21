use serde_json::{Map, Number, Value};
// Deterministic hasher - see archive.rs.
use rustc_hash::FxHashMap as HashMap;

pub fn decrypt_sii(buffer: &[u8]) -> String {
    if buffer.len() >= 6 && &buffer[0..3] == b"3nK" {
        let mut decrypted = Vec::with_capacity(buffer.len() - 6);
        let mut key = buffer[5];
        for &byte in &buffer[6..] {
            let k_ext = key as u32;
            let val = (((k_ext << 2) ^ (k_ext ^ 0xff)) << 3) ^ k_ext ^ (byte as u32);
            decrypted.push(val as u8);
            key = key.wrapping_add(1);
        }
        String::from_utf8_lossy(&decrypted).to_string()
    } else {
        String::from_utf8_lossy(buffer).to_string()
    }
}

pub fn snake_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut capitalize = false;
    for c in s.chars() {
        if c == '_' {
            capitalize = true;
        } else if capitalize {
            out.push(c.to_ascii_uppercase());
            capitalize = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub fn binary_float_to_val(hex_str: &str) -> Value {
    let hex = hex_str.trim_start_matches('&');
    if let Ok(bits) = u32::from_str_radix(hex, 16) {
        if bits == 0x7f7fffff {
            Value::Null
        } else {
            let f = f32::from_bits(bits);
            if let Some(n) = Number::from_f64(f as f64) {
                Value::Number(n)
            } else {
                Value::Null
            }
        }
    } else {
        Value::Null
    }
}

pub fn parse_sii_to_json(sii_path: &str, raw_buffer: &[u8]) -> Option<Value> {
    let mut sii = decrypt_sii(raw_buffer);
    if sii.len() < 10 {
        return None;
    }

    if sii_path.contains("localization.sui") || sii_path.contains("photoalbum.sui") {
        sii = format!("localizationDb : .localization {{{}}}", sii);
    }

    parse_sii_str(&sii)
}

pub fn parse_sii_str(input: &str) -> Option<Value> {
    let mut lexer = SiiLexer::new(input);
    let mut root_map = Map::new();

    while let Some(tok) = lexer.peek() {
        if tok.kind == TokenKind::Eof {
            break;
        }
        if tok.kind == TokenKind::SiiNunit {
            lexer.next(); // consume SiiNunit
            if let Some(t) = lexer.peek() {
                if t.kind == TokenKind::LCurly {
                    lexer.next(); // consume {
                }
            }
            continue;
        }
        if tok.kind == TokenKind::RCurly {
            lexer.next();
            continue;
        }
        if tok.kind == TokenKind::AtInclude {
            lexer.next();
            lexer.consume_string();
            continue;
        }
        if let Some((root_key, child_key, obj_val)) = parse_object(&mut lexer) {
            let root_entry = root_map
                .entry(snake_to_camel(&root_key))
                .or_insert_with(|| Value::Object(Map::new()));

            if let Value::Object(ref mut child_map) = root_entry {
                child_map.insert(child_key, obj_val);
            }
        } else {
            lexer.next();
        }
    }

    if root_map.is_empty() {
        None
    } else {
        Some(Value::Object(root_map))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    SiiNunit,
    LCurly,
    RCurly,
    LSquare,
    RSquare,
    LParen,
    RParen,
    Comma,
    Colon,
    AtInclude,
    Nil,
    String(String),
    HexLiteral(u64),
    BinaryFloat(String),
    Number(f64, String),
    Property(String),
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    _offset: usize,
}

struct SiiLexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    peeked: Option<Token>,
}

impl<'a> SiiLexer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            peeked: None,
        }
    }

    fn peek(&mut self) -> Option<Token> {
        if self.peeked.is_none() {
            self.peeked = Some(self.next_token());
        }
        self.peeked.clone()
    }

    fn next(&mut self) -> Token {
        if let Some(tok) = self.peeked.take() {
            tok
        } else {
            self.next_token()
        }
    }

    fn consume_string(&mut self) -> Option<String> {
        if let Some(tok) = self.peek() {
            if let TokenKind::String(s) = tok.kind {
                self.next();
                return Some(s);
            }
        }
        None
    }

    fn skip_whitespace_and_comments(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if self.bytes[self.pos..].starts_with(&[0xEF, 0xBB, 0xBF]) {
                // UTF-8 BOM (U+FEFF). JS's `\s` regex (used by the TS lexer's
                // WhiteSpace token) treats U+FEFF as whitespace, so some .sui
                // files (e.g. def/country/spain.sui, portugal.sui) have a
                // leading BOM that must be skipped the same way here.
                self.pos += 3;
            } else if b == b'/'
                && self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos + 1] == b'/'
            {
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if b == b'#' {
                self.pos += 1;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if b == b'/'
                && self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos + 1] == b'*'
            {
                self.pos += 2;
                while self.pos + 1 < self.bytes.len() {
                    if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                        self.pos += 2;
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn next_token(&mut self) -> Token {
        self.skip_whitespace_and_comments();
        let offset = self.pos;
        if self.pos >= self.bytes.len() {
            return Token {
                kind: TokenKind::Eof,
                _offset: offset,
            };
        }

        let b = self.bytes[self.pos];
        match b {
            b'{' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::LCurly,
                    _offset: offset,
                }
            }
            b'}' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::RCurly,
                    _offset: offset,
                }
            }
            b'[' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::LSquare,
                    _offset: offset,
                }
            }
            b']' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::RSquare,
                    _offset: offset,
                }
            }
            b'(' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::LParen,
                    _offset: offset,
                }
            }
            b')' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::RParen,
                    _offset: offset,
                }
            }
            b',' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::Comma,
                    _offset: offset,
                }
            }
            b':' => {
                self.pos += 1;
                Token {
                    kind: TokenKind::Colon,
                    _offset: offset,
                }
            }
            b'@' if self.input[self.pos..].starts_with("@include") => {
                self.pos += 8;
                Token {
                    kind: TokenKind::AtInclude,
                    _offset: offset,
                }
            }
            b'&' => {
                let start = self.pos;
                self.pos += 1;
                while self.pos < self.bytes.len() && (self.bytes[self.pos].is_ascii_hexdigit()) {
                    self.pos += 1;
                }
                let s = &self.input[start..self.pos];
                Token {
                    kind: TokenKind::BinaryFloat(s.to_string()),
                    _offset: offset,
                }
            }
            b'"' => {
                self.pos += 1;
                let mut s = String::new();
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos];
                    if c == b'"' {
                        self.pos += 1;
                        break;
                    } else if c == b'\\' && self.pos + 1 < self.bytes.len() {
                        // TS only unescapes \" (sii-visitors quotedStringToString).
                        // Everything else (e.g. \xc3) is kept verbatim.
                        let next = self.bytes[self.pos + 1];
                        if next == b'"' {
                            s.push('"');
                            self.pos += 2;
                        } else {
                            s.push(c as char);
                            s.push(next as char);
                            self.pos += 2;
                        }
                    } else {
                        let ch = self.input[self.pos..].chars().next().unwrap_or('\u{FFFD}');
                        s.push(ch);
                        self.pos += ch.len_utf8();
                    }
                }
                Token {
                    kind: TokenKind::String(s),
                    _offset: offset,
                }
            }
            b'0' if self.pos + 1 < self.bytes.len()
                && (self.bytes[self.pos + 1] == b'x' || self.bytes[self.pos + 1] == b'X') =>
            {
                let start = self.pos;
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_hexdigit() {
                    self.pos += 1;
                }
                let hex_str = &self.input[start + 2..self.pos];
                let val = u64::from_str_radix(hex_str, 16).unwrap_or(0);
                Token {
                    kind: TokenKind::HexLiteral(val),
                    _offset: offset,
                }
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len() {
                    let c = self.bytes[self.pos] as char;
                    if c.is_ascii_whitespace()
                        || "{}[](),:@#\"".contains(c)
                        || (c == '/'
                            && self.pos + 1 < self.bytes.len()
                            && (self.bytes[self.pos + 1] == b'/'
                                || self.bytes[self.pos + 1] == b'*'))
                    {
                        break;
                    }
                    self.pos += 1;
                }
                let s = &self.input[start..self.pos];
                if s == "SiiNunit" {
                    Token {
                        kind: TokenKind::SiiNunit,
                        _offset: offset,
                    }
                } else if s == "nil" {
                    Token {
                        kind: TokenKind::Nil,
                        _offset: offset,
                    }
                } else if let Ok(num) = s.parse::<f64>() {
                    Token {
                        kind: TokenKind::Number(num, s.to_string()),
                        _offset: offset,
                    }
                } else {
                    Token {
                        kind: TokenKind::Property(s.to_string()),
                        _offset: offset,
                    }
                }
            }
        }
    }
}

fn parse_object(lexer: &mut SiiLexer) -> Option<(String, String, Value)> {
    let first_tok = lexer.peek()?;
    let root_key = match first_tok.kind {
        TokenKind::Property(ref s) => s.clone(),
        _ => return None,
    };

    lexer.next(); // consume root property
    if lexer.peek()?.kind != TokenKind::Colon {
        return None;
    }
    lexer.next(); // consume colon

    let child_tok = lexer.next();
    let child_key = match child_tok.kind {
        TokenKind::Property(s) => s,
        TokenKind::String(s) => s,
        TokenKind::Number(_, s) => s,
        _ => return None,
    };

    if lexer.peek()?.kind != TokenKind::LCurly {
        return None;
    }
    lexer.next(); // consume {

    let obj_map = parse_curly_body(lexer);

    Some((root_key, child_key, Value::Object(obj_map)))
}

/// Parses the body of a `{ ... }` block (assuming the opening `{` was already
/// consumed), stopping at (and consuming) the matching `}`.
///
/// Handles both plain `prop : value` assignments and nested named-object
/// syntax like `prop : "name" { ... }` (e.g. `texture : "texture" { source: ... }`
/// in .mat files), which must produce `{ prop: { name: { ... } } }`.
fn parse_curly_body(lexer: &mut SiiLexer) -> Map<String, Value> {
    let mut obj_map = Map::new();
    let mut array_acc: HashMap<String, Vec<Value>> = HashMap::default();

    while let Some(tok) = lexer.peek() {
        if tok.kind == TokenKind::RCurly || tok.kind == TokenKind::Eof {
            lexer.next();
            break;
        }
        if tok.kind == TokenKind::AtInclude {
            lexer.next();
            lexer.consume_string();
            continue;
        }

        if let TokenKind::Property(prop_name) = tok.kind.clone() {
            lexer.next();
            let camel_prop = snake_to_camel(&prop_name);
            let mut is_array = false;

            if let Some(next_tok) = lexer.peek() {
                if next_tok.kind == TokenKind::LSquare {
                    lexer.next(); // consume [
                    is_array = true;
                    if let Some(t) = lexer.peek() {
                        if matches!(t.kind, TokenKind::Number(_, _)) {
                            lexer.next();
                        }
                    }
                    if lexer
                        .peek()
                        .map(|t| t.kind == TokenKind::RSquare)
                        .unwrap_or(false)
                    {
                        lexer.next(); // consume ]
                    }
                }
            }

            if lexer
                .peek()
                .map(|t| t.kind == TokenKind::Colon)
                .unwrap_or(false)
            {
                lexer.next(); // consume :

                if !is_array {
                    let is_nested_start = matches!(
                        lexer.peek().map(|t| t.kind),
                        Some(TokenKind::String(_)) | Some(TokenKind::Property(_))
                    );
                    if is_nested_start {
                        let name_tok = lexer.next();
                        let name = match name_tok.kind {
                            TokenKind::String(s) => s,
                            TokenKind::Property(s) => s,
                            _ => unreachable!(),
                        };
                        if lexer
                            .peek()
                            .map(|t| t.kind == TokenKind::LCurly)
                            .unwrap_or(false)
                        {
                            lexer.next(); // consume {
                            let sub_map = parse_curly_body(lexer);
                            let entry = obj_map
                                .entry(camel_prop)
                                .or_insert_with(|| Value::Object(Map::new()));
                            if let Value::Object(ref mut m) = entry {
                                m.insert(name, Value::Object(sub_map));
                            }
                        } else {
                            // Not actually a nested object - plain string value.
                            obj_map.insert(camel_prop, Value::String(name));
                        }
                        continue;
                    }
                }

                if let Some(val) = parse_value(lexer) {
                    if is_array {
                        array_acc.entry(camel_prop).or_default().push(val);
                    } else {
                        obj_map.insert(camel_prop, val);
                    }
                }
            }
        } else {
            lexer.next();
        }
    }

    for (k, arr) in array_acc {
        obj_map.insert(k, Value::Array(arr));
    }

    obj_map
}

fn parse_value(lexer: &mut SiiLexer) -> Option<Value> {
    let tok = lexer.next();
    match tok.kind {
        TokenKind::Nil => None,
        TokenKind::String(s) => Some(Value::String(s)),
        TokenKind::Number(num, raw_str) => {
            if !raw_str.contains('.') && !raw_str.contains('e') && !raw_str.contains('E') {
                if let Ok(u) = raw_str.parse::<u64>() {
                    if u > 9007199254740991 {
                        // Max safe integer -> lower hex string!
                        return Some(Value::String(format!("{:x}", u)));
                    }
                }
            }
            Number::from_f64(num).map(Value::Number)
        }
        TokenKind::HexLiteral(hex_val) => {
            if hex_val > 9007199254740991 {
                Some(Value::String(format!("{:x}", hex_val)))
            } else {
                Some(Value::Number(Number::from(hex_val)))
            }
        }
        TokenKind::BinaryFloat(s) => Some(binary_float_to_val(&s)),
        TokenKind::Property(s) => Some(Value::String(s)),
        TokenKind::LParen => {
            let mut tuple = Vec::new();
            while let Some(tok) = lexer.peek() {
                if tok.kind == TokenKind::RParen || tok.kind == TokenKind::Eof {
                    lexer.next();
                    break;
                }
                if tok.kind == TokenKind::Comma {
                    lexer.next();
                    continue;
                }
                if let Some(val) = parse_value(lexer) {
                    tuple.push(val);
                }
            }
            Some(Value::Array(tuple))
        }
        TokenKind::LCurly => {
            let mut tuple = Vec::new();
            while let Some(tok) = lexer.peek() {
                if tok.kind == TokenKind::RCurly || tok.kind == TokenKind::Eof {
                    lexer.next();
                    break;
                }
                if tok.kind == TokenKind::Comma {
                    lexer.next();
                    continue;
                }
                if let Some(val) = parse_value(lexer) {
                    tuple.push(val);
                }
            }
            Some(Value::Array(tuple))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_empty_sii() {
        let text = "SiiNunit { }";
        let res = parse_sii_str(text);
        assert!(res.is_none());
    }

    #[test]
    fn test_parse_single_entry_sui() {
        let text = r#"
cargo_data: cargo.bottles
{
    name: "@@cn_bottles@@"
    fragility: 0.9
    group[]: containers
    volume: 3.9
    mass: 715.3
    unit_reward_per_km: 0.635
    unit_load_time: 117
    body_types[]: dryvan
    body_types[]: refrigerated
    body_types[]: insulated
}
"#;
        let res = parse_sii_str(text).expect("Should parse cargo_data");
        let cargo = &res["cargoData"]["cargo.bottles"];
        assert_eq!(cargo["name"], "@@cn_bottles@@");
        assert_eq!(cargo["fragility"], 0.9);
        assert_eq!(cargo["group"], serde_json::json!(["containers"]));
        assert_eq!(
            cargo["bodyTypes"],
            serde_json::json!(["dryvan", "refrigerated", "insulated"])
        );
    }

    #[test]
    fn test_parse_comments() {
        let text = r#"
SiiNunit
{
# For modders: comment
// Another comment
/* Block comment */
climate_profile : climate.reference {
    bad_weather_factor: 0.0
    wetting_factor: 0.4
    drying_factor: 0.01
    map_origin: (39, -96)
}
}
"#;
        let res = parse_sii_str(text).expect("Should parse with comments");
        let profile = &res["climateProfile"]["climate.reference"];
        assert_eq!(profile["badWeatherFactor"], 0.0);
        assert_eq!(profile["wettingFactor"], 0.4);
        assert_eq!(profile["mapOrigin"], serde_json::json!([39.0, -96.0]));
    }

    #[test]
    fn test_parse_binary_float() {
        let text = r#"
binary_float : .test {
 zero: &00000000
 no_data: &7f7fffff
 mixed: (&c72bb452, 120, &c601f2d8)
}
"#;
        let res = parse_sii_str(text).expect("Should parse binary float");
        let test = &res["binaryFloat"][".test"];
        assert_eq!(test["zero"], 0.0);
        assert_eq!(test["noData"], Value::Null);
    }
}

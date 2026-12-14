//! Bounded Valve KeyValues (VDF / ACF) text parser.
//!
//! Parses Steam `libraryfolders.vdf` and `appmanifest_*.acf` documents using
//! only `std`, enforcing hard input size and nesting depth limits.

use std::collections::BTreeMap;

/// Maximum VDF/ACF document size accepted for parsing (4 MiB).
pub(crate) const MAX_VDF_BYTES: usize = 4 * 1024 * 1024;
/// Maximum nesting depth for KeyValues blocks.
const MAX_VDF_DEPTH: usize = 32;

/// A node in a parsed Valve KeyValues document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VdfValue {
    Str(String),
    Map(BTreeMap<String, VdfValue>),
}

impl VdfValue {
    /// Look up a child value by key, matching ASCII case-insensitively.
    pub(crate) fn get_ci(&self, key: &str) -> Option<&VdfValue> {
        let map = self.as_map()?;
        if let Some(v) = map.get(key) {
            return Some(v);
        }
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            Self::Map(_) => None,
        }
    }

    pub(crate) fn as_map(&self) -> Option<&BTreeMap<String, VdfValue>> {
        match self {
            Self::Map(m) => Some(m),
            Self::Str(_) => None,
        }
    }

    pub(crate) fn get_str_ci(&self, key: &str) -> Option<&str> {
        self.get_ci(key)?.as_str()
    }
}

#[derive(Debug)]
enum Token {
    LBrace,
    RBrace,
    Str(String),
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment: // ...
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'{' {
            tokens.push(Token::LBrace);
            i += 1;
            continue;
        }
        if b == b'}' {
            tokens.push(Token::RBrace);
            i += 1;
            continue;
        }
        if b == b'"' {
            i += 1;
            let mut buf = String::new();
            while i < n {
                let ch = text[i..].chars().next().unwrap_or('\0');
                let ch_len = ch.len_utf8();
                if ch == '\\' && i + 1 < n {
                    let next = text[i + 1..].chars().next().unwrap_or('\0');
                    let next_len = next.len_utf8();
                    match next {
                        'n' => buf.push('\n'),
                        't' => buf.push('\t'),
                        '"' => buf.push('"'),
                        '\\' => buf.push('\\'),
                        other => buf.push(other),
                    }
                    i += 1 + next_len;
                    continue;
                }
                if ch == '"' {
                    i += 1;
                    break;
                }
                buf.push(ch);
                i += ch_len;
            }
            tokens.push(Token::Str(buf));
            continue;
        }
        // Unquoted token
        let start = i;
        while i < n {
            let nb = bytes[i];
            if nb.is_ascii_whitespace() || nb == b'{' || nb == b'}' || nb == b'"' {
                break;
            }
            i += 1;
        }
        tokens.push(Token::Str(text[start..i].to_owned()));
    }

    tokens
}

fn parse_block(tokens: &[Token], pos: &mut usize, depth: usize) -> BTreeMap<String, VdfValue> {
    let mut out = BTreeMap::new();
    if depth > MAX_VDF_DEPTH {
        // Skip until matching closing brace so callers stay synchronized.
        let mut skipped = 0usize;
        while *pos < tokens.len() {
            match tokens[*pos] {
                Token::LBrace => skipped += 1,
                Token::RBrace => {
                    *pos += 1;
                    if skipped == 0 {
                        break;
                    }
                    skipped -= 1;
                }
                Token::Str(_) => {}
            }
            *pos += 1;
        }
        return out;
    }

    while *pos < tokens.len() {
        let key = match &tokens[*pos] {
            Token::RBrace => {
                *pos += 1;
                break;
            }
            Token::LBrace => {
                *pos += 1;
                continue;
            }
            Token::Str(s) => {
                *pos += 1;
                s.clone()
            }
        };

        if *pos >= tokens.len() {
            break;
        }

        match &tokens[*pos] {
            Token::LBrace => {
                *pos += 1;
                let child = parse_block(tokens, pos, depth + 1);
                if let Some(VdfValue::Map(existing)) = out.get_mut(&key) {
                    existing.extend(child);
                } else {
                    out.insert(key, VdfValue::Map(child));
                }
            }
            Token::Str(val) => {
                let val = val.clone();
                *pos += 1;
                out.insert(key, VdfValue::Str(val));
            }
            Token::RBrace => {
                break;
            }
        }
    }

    out
}

/// Parse a Valve KeyValues document into a root `VdfValue::Map`.
///
/// Returns an empty map if the input exceeds [`MAX_VDF_BYTES`] or is malformed.
pub(crate) fn parse_vdf(raw: &str) -> VdfValue {
    if raw.len() > MAX_VDF_BYTES {
        return VdfValue::Map(BTreeMap::new());
    }
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let tokens = tokenize(text);
    let mut pos = 0;
    VdfValue::Map(parse_block(&tokens, &mut pos, 0))
}

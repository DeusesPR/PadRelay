//! Iterative, size-, token-, and depth-bounded Valve KeyValues (VDF) parser.
//!
//! Preserves duplicate keys (such as repeated `group`, `preset`, and `binding`
//! blocks) in their original document order without recursion.

/// Maximum accepted VDF byte length (4 MiB).
pub(super) const MAX_VDF_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of tokens accepted in one VDF document.
pub(super) const MAX_VDF_TOKENS: usize = 160_000;
/// Maximum block nesting depth (excluding the synthetic document root).
pub(super) const MAX_VDF_DEPTH: usize = 48;

const ERR_INVALID_VDF: &str = "invalid or incomplete Steam text layout";

/// A node in a parsed Valve KeyValues tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct KvNode {
    pub(super) key: String,
    pub(super) value: String,
    pub(super) children: Vec<KvNode>,
}

static EMPTY_NODE: KvNode = KvNode {
    key: String::new(),
    value: String::new(),
    children: Vec::new(),
};

impl KvNode {
    /// Return the first direct child whose key matches `key` ASCII case-insensitively,
    /// or an empty node if absent.
    pub(super) fn child(&self, key: &str) -> &KvNode {
        self.children
            .iter()
            .find(|c| c.key.eq_ignore_ascii_case(key))
            .unwrap_or(&EMPTY_NODE)
    }

    /// Return the string value of the first direct child matching `key`, or `""`.
    pub(super) fn get(&self, key: &str) -> &str {
        self.child(key).value.as_str()
    }
}

/// Parse a Steam text KeyValues (VDF) document from raw bytes.
pub(super) fn parse_kv(bytes: &[u8]) -> Result<KvNode, String> {
    if bytes.len() > MAX_VDF_BYTES {
        return Err(format!(
            "Steam VDF exceeds maximum size of {MAX_VDF_BYTES} bytes"
        ));
    }
    if bytes.contains(&0) {
        return Err(ERR_INVALID_VDF.to_string());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ERR_INVALID_VDF.to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let raw = text.as_bytes();
    let len = raw.len();

    let mut stack: Vec<KvNode> = Vec::with_capacity(8);
    stack.push(KvNode::default());

    let mut pending_key = String::new();
    let mut token_count: usize = 0;
    let mut i: usize = 0;

    while i < len {
        while i < len && matches!(raw[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i >= len {
            break;
        }

        // Skip `//` line comments.
        if raw[i] == b'/' && i + 1 < len && raw[i + 1] == b'/' {
            i += 2;
            while i < len && raw[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        token_count += 1;
        if token_count > MAX_VDF_TOKENS {
            return Err(format!(
                "Steam VDF exceeds maximum token count of {MAX_VDF_TOKENS}"
            ));
        }

        match raw[i] {
            b'{' => {
                if pending_key.is_empty() {
                    return Err(ERR_INVALID_VDF.to_string());
                }
                if stack.len() > MAX_VDF_DEPTH {
                    return Err(format!(
                        "Steam VDF exceeds maximum nesting depth of {MAX_VDF_DEPTH}"
                    ));
                }
                stack.push(KvNode {
                    key: std::mem::take(&mut pending_key),
                    value: String::new(),
                    children: Vec::new(),
                });
                i += 1;
            }
            b'}' => {
                if !pending_key.is_empty() || stack.len() == 1 {
                    return Err(ERR_INVALID_VDF.to_string());
                }
                let completed = stack.pop().ok_or_else(|| ERR_INVALID_VDF.to_string())?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(completed);
                }
                i += 1;
            }
            b'"' => {
                i += 1;
                let mut buf = Vec::new();
                while i < len && raw[i] != b'"' {
                    if raw[i] == b'\\' && i + 1 < len && matches!(raw[i + 1], b'\\' | b'"') {
                        i += 1;
                    }
                    buf.push(raw[i]);
                    i += 1;
                }
                if i >= len {
                    return Err(ERR_INVALID_VDF.to_string());
                }
                i += 1; // closing quote
                let tok = String::from_utf8(buf).map_err(|_| ERR_INVALID_VDF.to_string())?;
                push_token(&mut stack, &mut pending_key, tok)?;
            }
            _ => {
                let start = i;
                while i < len
                    && !matches!(raw[i], b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'"')
                {
                    i += 1;
                }
                let tok = text[start..i].to_owned();
                push_token(&mut stack, &mut pending_key, tok)?;
            }
        }
    }

    if !pending_key.is_empty() || stack.len() != 1 {
        return Err(ERR_INVALID_VDF.to_string());
    }
    let mut root = stack.pop().ok_or_else(|| ERR_INVALID_VDF.to_string())?;
    if root.children.len() != 1 {
        return Err(ERR_INVALID_VDF.to_string());
    }
    Ok(root.children.remove(0))
}

fn push_token(stack: &mut [KvNode], pending_key: &mut String, tok: String) -> Result<(), String> {
    if pending_key.is_empty() {
        if tok.is_empty() {
            return Err(ERR_INVALID_VDF.to_string());
        }
        *pending_key = tok.to_lowercase();
    } else if let Some(parent) = stack.last_mut() {
        parent.children.push(KvNode {
            key: std::mem::take(pending_key),
            value: tok,
            children: Vec::new(),
        });
    }
    Ok(())
}

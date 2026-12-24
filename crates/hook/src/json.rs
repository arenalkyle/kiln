//! Just enough JSON reading for the statusline wrapper: strings and objects. The hook takes no
//! dependencies, so this stands in for `serde_json`.

/// Deepest nesting read; a settings file or a statusline payload stays far below it.
const MAX_DEPTH: usize = 64;

#[derive(Debug, PartialEq)]
pub enum Value {
    Str(String),
    Obj(Vec<(String, Value)>),
    Bool(bool),
    /// A number, null or array: nothing here reads them.
    Other,
}

impl Value {
    /// The value of `key` in an object (the last one, as JSON readers usually take it).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

struct Reader<'a> {
    rest: std::str::Chars<'a>,
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<char> {
        let trimmed = self.rest.as_str().trim_start();
        self.rest = trimmed.chars();
        self.rest.clone().next()
    }

    fn eat(&mut self, c: char) -> Option<()> {
        (self.peek()? == c).then(|| {
            self.rest.next();
        })
    }

    fn hex4(&mut self) -> Option<u32> {
        (0..4).try_fold(0, |n, _| Some(n * 16 + self.rest.next()?.to_digit(16)?))
    }

    fn string(&mut self) -> Option<String> {
        self.eat('"')?;
        let mut out = String::new();
        loop {
            let text = self.rest.as_str();
            let plain = text.find(['"', '\\'])?;
            out.push_str(&text[..plain]);
            self.rest = text[plain..].chars();
            match self.rest.next()? {
                '"' => return Some(out),
                '\\' => out.push(match self.rest.next()? {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'u' => {
                        let mut code = self.hex4()?;
                        if (0xD800..0xDC00).contains(&code) {
                            (self.rest.next()? == '\\' && self.rest.next()? == 'u').then_some(())?;
                            let low = self.hex4()?.checked_sub(0xDC00)?;
                            code = 0x10000 + ((code - 0xD800) << 10) + low;
                        }
                        char::from_u32(code).unwrap_or('\u{fffd}')
                    }
                    other => other,
                }),
                c => out.push(c),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            '"' => self.string().map(Value::Str),
            '{' => {
                self.eat('{')?;
                let mut fields = Vec::new();
                while self.eat('}').is_none() {
                    let key = self.string()?;
                    self.eat(':')?;
                    fields.push((key, self.value(depth + 1)?));
                    if self.eat(',').is_none() {
                        self.eat('}')?;
                        break;
                    }
                }
                Some(Value::Obj(fields))
            }
            '[' => {
                self.eat('[')?;
                while self.eat(']').is_none() {
                    self.value(depth + 1)?;
                    if self.eat(',').is_none() {
                        self.eat(']')?;
                        break;
                    }
                }
                Some(Value::Other)
            }
            _ => {
                let text = self.rest.as_str();
                let end = text
                    .find(|c: char| c.is_whitespace() || matches!(c, ',' | '}' | ']'))
                    .unwrap_or(text.len());
                (end > 0).then(|| {
                    self.rest = text[end..].chars();
                    match &text[..end] {
                        "true" => Value::Bool(true),
                        "false" => Value::Bool(false),
                        _ => Value::Other,
                    }
                })
            }
        }
    }
}

/// The value `text` starts with; `None` when it is not readable JSON.
pub fn parse(text: &str) -> Option<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Reader { rest: text.chars() }.value(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_objects_and_escapes_are_read() {
        let v = parse(
            r#" { "a": [1, {"b": "]"}, true], "s": {"command": "say \"hi\" \\ \u00e9 \ud83d\ude00"}, "n": -1.5e3 } "#,
        );
        let v = v.as_ref();
        assert_eq!(
            v.and_then(|v| v.get("s"))
                .and_then(|s| s.get("command"))
                .and_then(Value::as_str),
            Some("say \"hi\" \\ é 😀")
        );
        assert_eq!(v.and_then(|v| v.get("n")), Some(&Value::Other));
    }

    #[test]
    fn broken_input_is_none() {
        for bad in ["", "{", "{\"a\"}", "\"open", "{\"a\":}", &"[".repeat(1000)] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}

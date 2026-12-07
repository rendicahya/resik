//! A small JSON reader for the output of tools that have a JSON mode (conda,
//! hf, deno, and others), since Resik has no dependencies. Objects keep their
//! members in order, like PowerShell's ConvertFrom-Json. Numbers are f64,
//! which holds every integer up to 2^53 exactly.

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The member `name` of an object (Get-ResikOptionalProperty).
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Object(members) => members.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }

    /// A number as a whole number of bytes or a count; `None` for anything
    /// else, including negative or fractional numbers.
    pub fn as_u64(&self) -> Option<u64> {
        self.as_f64().filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= 9.007_199_254_740_992e15).map(|n| n as u64)
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The member names of an object, the strings in an array, or a string
    /// itself (Conda.ps1's Get-ResikJsonMemberName).
    pub fn member_names(&self) -> Vec<String> {
        match self {
            Value::Object(members) => members.iter().map(|(key, _)| key.clone()).collect(),
            Value::Array(items) => items.iter().filter_map(|item| item.as_str().map(String::from)).collect(),
            Value::String(text) => vec![text.clone()],
            _ => Vec::new(),
        }
    }
}

/// Parses a complete JSON document (surrounding whitespace allowed).
pub fn parse(text: &str) -> Result<Value, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut parser = Parser { chars: &chars, at: 0 };
    let value = parser.value()?;
    parser.skip_space();
    if parser.at != chars.len() {
        return Err(format!("Unexpected text after the JSON value at character {}.", parser.at));
    }
    Ok(value)
}

/// Parses the first JSON object in `text`. Conda can print a second object
/// after it (for example when a dry run exits).
pub fn first_object(text: &str) -> Result<Value, String> {
    let start = text.find('{').ok_or("No JSON object found.")?;
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for (offset, c) in text[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return parse(&text[start..start + offset + 1]);
                }
            }
            _ => {}
        }
    }
    Err("Incomplete JSON object.".to_string())
}

struct Parser<'a> {
    chars: &'a [char],
    at: usize,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        while self.at < self.chars.len() && matches!(self.chars[self.at], ' ' | '\t' | '\r' | '\n' | '\u{feff}') {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn error<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("Invalid JSON at character {}: {what}.", self.at))
    }

    fn expect(&mut self, word: &str) -> Result<(), String> {
        for expected in word.chars() {
            if self.peek() != Some(expected) {
                return self.error(&format!("expected '{word}'"));
            }
            self.at += 1;
        }
        Ok(())
    }

    fn value(&mut self) -> Result<Value, String> {
        self.skip_space();
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') => Ok(Value::String(self.string()?)),
            Some('t') => self.expect("true").map(|_| Value::Bool(true)),
            Some('f') => self.expect("false").map(|_| Value::Bool(false)),
            Some('n') => self.expect("null").map(|_| Value::Null),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            Some(_) => self.error("unexpected character"),
            None => self.error("unexpected end"),
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.at += 1;
        let mut members = Vec::new();
        self.skip_space();
        if self.peek() == Some('}') {
            self.at += 1;
            return Ok(Value::Object(members));
        }
        loop {
            self.skip_space();
            if self.peek() != Some('"') {
                return self.error("expected a member name");
            }
            let key = self.string()?;
            self.skip_space();
            self.expect(":")?;
            let value = self.value()?;
            members.push((key, value));
            self.skip_space();
            match self.peek() {
                Some(',') => self.at += 1,
                Some('}') => {
                    self.at += 1;
                    return Ok(Value::Object(members));
                }
                _ => return self.error("expected ',' or '}'"),
            }
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.at += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(']') {
            self.at += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.peek() {
                Some(',') => self.at += 1,
                Some(']') => {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                _ => return self.error("expected ',' or ']'"),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let digits: String = self.chars.get(self.at..self.at + 4).unwrap_or_default().iter().collect();
        let code = u32::from_str_radix(&digits, 16).or_else(|_| self.error("invalid \\u escape"))?;
        self.at += 4;
        Ok(code)
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut text = String::new();
        loop {
            let Some(c) = self.peek() else { return self.error("unterminated string") };
            self.at += 1;
            match c {
                '"' => return Ok(text),
                '\\' => {
                    let Some(escape) = self.peek() else { return self.error("unterminated string") };
                    self.at += 1;
                    match escape {
                        '"' | '\\' | '/' => text.push(escape),
                        'b' => text.push('\u{8}'),
                        'f' => text.push('\u{c}'),
                        'n' => text.push('\n'),
                        'r' => text.push('\r'),
                        't' => text.push('\t'),
                        'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code)
                                && self.chars.get(self.at..self.at + 2) == Some(&['\\', 'u'])
                            {
                                self.at += 2;
                                let low = self.hex4()?;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            text.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        _ => return self.error("invalid escape"),
                    }
                }
                _ => text.push(c),
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')) {
            self.at += 1;
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse::<f64>().map(Value::Number).or_else(|_| self.error("invalid number"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_values_in_order() {
        let value =
            parse(r#" {"b": [1, 2.5, -3e2], "a": {"x": null, "y": true}, "s": "q\"\\\u00e9\ud83d\ude00"} "#).unwrap();
        assert_eq!(value.member_names(), ["b", "a", "s"]);
        assert_eq!(value.get("b").unwrap().as_array().unwrap()[2].as_f64(), Some(-300.0));
        assert_eq!(value.get("a").unwrap().get("y").unwrap().as_bool(), Some(true));
        assert_eq!(value.get("s").unwrap().as_str(), Some("q\"\\\u{e9}\u{1F600}"));
        assert_eq!(parse("123456789012").unwrap().as_u64(), Some(123_456_789_012));
        assert_eq!(parse("1.5").unwrap().as_u64(), None);
    }

    #[test]
    fn rejects_invalid_json() {
        assert!(parse("{").is_err());
        assert!(parse("[1,]").is_err());
        assert!(parse("{} x").is_err());
        assert!(parse("'a'").is_err());
    }

    #[test]
    fn reads_the_first_object_and_ignores_what_follows() {
        let value = first_object("noise {\"a\": \"x } {\", \"b\": {\"c\": 1}}\n{\"message\": \"Dry run. Exiting.\"}\n")
            .unwrap();
        assert_eq!(value.get("a").unwrap().as_str(), Some("x } {"));
        assert_eq!(value.get("b").unwrap().get("c").unwrap().as_f64(), Some(1.0));
    }

    #[test]
    fn fails_without_a_complete_object() {
        assert_eq!(first_object("no json").unwrap_err(), "No JSON object found.");
        assert_eq!(first_object("{\"a\": 1").unwrap_err(), "Incomplete JSON object.");
    }
}

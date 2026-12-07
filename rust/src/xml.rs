//! A small XML reader for configuration files (Chocolatey's
//! chocolatey.config, Maven's settings.xml), so Resik needs no XML crate. It
//! reads elements, their attributes, and their text (CDATA included), skips
//! comments and the XML declaration, and rejects a document that is not well formed, the way .NET's
//! XmlDocument.Load does. DTDs are refused rather than processed.

#[derive(Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// All text inside the element, its children's included (InnerText).
    pub text: String,
}

impl Element {
    /// The attribute's value, or "" when it is missing (like
    /// XmlElement.GetAttribute).
    pub fn attribute(&self, name: &str) -> &str {
        self.attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    pub fn has_attribute(&self, name: &str) -> bool {
        self.attributes.iter().any(|(n, _)| n == name)
    }

    /// The name without its namespace prefix (XPath's local-name()).
    pub fn local_name(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }

    /// The child elements named `name`, in document order.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
}

struct Reader<'a> {
    text: &'a str,
    position: usize,
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.')
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.position..]
    }

    fn error(&self, what: &str) -> String {
        let line = self.text[..self.position].matches('\n').count() + 1;
        format!("{what} (line {line}).")
    }

    fn skip_whitespace(&mut self) {
        let rest = self.rest();
        self.position += rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
    }

    /// Skips past `end`, which must follow.
    fn skip_past(&mut self, end: &str, what: &str) -> Result<(), String> {
        match self.rest().find(end) {
            Some(index) => {
                self.position += index + end.len();
                Ok(())
            }
            None => Err(self.error(&format!("Unexpected end of file in {what}"))),
        }
    }

    fn name(&mut self) -> Result<String, String> {
        let rest = self.rest();
        let length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        let name = &rest[..length];
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
            return Err(self.error("Expected a name"));
        }
        self.position += length;
        Ok(name.to_string())
    }

    fn decode(&self, raw: &str) -> Result<String, String> {
        let mut decoded = String::new();
        let mut rest = raw;
        while let Some(start) = rest.find('&') {
            decoded.push_str(&rest[..start]);
            let Some(end) = rest[start..].find(';') else { return Err(self.error("Unterminated entity")) };
            let entity = &rest[start + 1..start + end];
            let character = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let number = if let Some(hex) = entity.strip_prefix("#x") {
                        u32::from_str_radix(hex, 16).ok()
                    } else if let Some(digits) = entity.strip_prefix('#') {
                        digits.parse::<u32>().ok()
                    } else {
                        None
                    };
                    number.and_then(char::from_u32)
                }
            };
            decoded.push(character.ok_or_else(|| self.error(&format!("Unknown entity &{entity};")))?);
            rest = &rest[start + end + 1..];
        }
        decoded.push_str(rest);
        Ok(decoded)
    }

    /// Skips comments, processing instructions, and whitespace.
    fn skip_misc(&mut self) -> Result<(), String> {
        loop {
            self.skip_whitespace();
            if self.rest().starts_with("<!--") {
                self.skip_past("-->", "a comment")?;
            } else if self.rest().starts_with("<?") {
                self.skip_past("?>", "a processing instruction")?;
            } else if self.rest().starts_with("<!") {
                return Err(self.error("Document type definitions are not supported"));
            } else {
                return Ok(());
            }
        }
    }

    /// Reads an element starting at its '<'.
    fn element(&mut self) -> Result<Element, String> {
        self.position += 1;
        let name = self.name()?;
        let mut attributes: Vec<(String, String)> = Vec::new();
        loop {
            let before = self.position;
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.position += 2;
                return Ok(Element { name, attributes, children: Vec::new(), text: String::new() });
            }
            if rest.starts_with('>') {
                self.position += 1;
                break;
            }
            if rest.is_empty() {
                return Err(self.error(&format!("Unexpected end of file in <{name}>")));
            }
            if self.position == before {
                return Err(self.error("Expected whitespace between attributes"));
            }
            let attribute = self.name()?;
            self.skip_whitespace();
            if !self.rest().starts_with('=') {
                return Err(self.error(&format!("Expected '=' after {attribute}")));
            }
            self.position += 1;
            self.skip_whitespace();
            let Some(quote) = self.rest().chars().next().filter(|c| *c == '"' || *c == '\'') else {
                return Err(self.error(&format!("Expected a quoted value for {attribute}")));
            };
            self.position += 1;
            let Some(end) = self.rest().find(quote) else {
                return Err(self.error(&format!("Unexpected end of file in the value of {attribute}")));
            };
            let raw = &self.rest()[..end];
            if raw.contains('<') {
                return Err(self.error(&format!("'<' in the value of {attribute}")));
            }
            let value = self.decode(raw)?;
            self.position += end + 1;
            if attributes.iter().any(|(n, _)| *n == attribute) {
                return Err(self.error(&format!("Duplicate attribute {attribute}")));
            }
            attributes.push((attribute, value));
        }

        let mut children = Vec::new();
        let mut text = String::new();
        loop {
            let rest = self.rest();
            let Some(start) = rest.find('<') else {
                return Err(self.error(&format!("Unexpected end of file: <{name}> is not closed")));
            };
            text.push_str(&self.decode(&rest[..start])?);
            self.position += start;
            let rest = self.rest();
            if rest.starts_with("</") {
                self.position += 2;
                let closing = self.name()?;
                if closing != name {
                    return Err(self.error(&format!("</{closing}> does not close <{name}>")));
                }
                self.skip_whitespace();
                if !self.rest().starts_with('>') {
                    return Err(self.error(&format!("Expected '>' after </{closing}")));
                }
                self.position += 1;
                return Ok(Element { name, attributes, children, text });
            }
            if rest.starts_with("<!--") {
                self.skip_past("-->", "a comment")?;
            } else if let Some(data) = rest.strip_prefix("<![CDATA[") {
                let Some(end) = data.find("]]>") else {
                    return Err(self.error("Unexpected end of file in a CDATA section"));
                };
                text.push_str(&data[..end]);
                self.position += "<![CDATA[".len() + end + "]]>".len();
            } else if rest.starts_with("<?") {
                self.skip_past("?>", "a processing instruction")?;
            } else if rest.starts_with("<!") {
                return Err(self.error("Unexpected '<!'"));
            } else {
                let child = self.element()?;
                text.push_str(&child.text);
                children.push(child);
            }
        }
    }
}

/// Reads and parses a file in UTF-8 (with or without a byte order mark) or
/// UTF-16 LE with a byte order mark. The error says why, without the path.
pub fn load(path: &str) -> Result<Element, String> {
    let bytes = std::fs::read(path).map_err(|e| crate::util::io_reason(&e))?;
    let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => {
            let (pairs, _) = utf16.as_chunks::<2>();
            String::from_utf16_lossy(&pairs.iter().map(|p| u16::from_le_bytes(*p)).collect::<Vec<_>>())
        }
        None => String::from_utf8(bytes).map_err(|_| "The file is not UTF-8.".to_string())?,
    };
    parse(&text)
}

/// Parses a whole document and returns its root element.
pub fn parse(text: &str) -> Result<Element, String> {
    let text = text.strip_prefix(char::from_u32(0xFEFF).unwrap_or(' ')).unwrap_or(text);
    let mut reader = Reader { text, position: 0 };
    reader.skip_misc()?;
    if !reader.rest().starts_with('<') {
        return Err(reader.error("The document has no root element"));
    }
    let root = reader.element()?;
    reader.skip_misc()?;
    if !reader.rest().is_empty() {
        return Err(reader.error("Unexpected content after the root element"));
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_elements_and_attributes() {
        let root = parse(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<!-- c -->\r\n<chocolatey a='1'>\r\n  <config>\r\n    \
             <add key=\"cacheLocation\" value=\"C:\\x &amp; y&#65;\" />\r\n    <add key=\"b\"></add>\r\n  </config>\r\n  \
             <![CDATA[ <ignored> ]]>text\r\n</chocolatey>\r\n",
        )
        .unwrap();
        assert_eq!(root.name, "chocolatey");
        assert_eq!(root.attribute("a"), "1");
        let config = root.children_named("config").next().unwrap();
        let adds: Vec<&Element> = config.children_named("add").collect();
        assert_eq!(adds.len(), 2);
        assert_eq!(adds[0].attribute("value"), r"C:\x & yA");
        assert_eq!(adds[1].attribute("value"), "");
        assert!(!adds[1].has_attribute("value"));
        assert_eq!(root.text.trim(), "<ignored> text");
        let maven = parse(
            "<m:settings xmlns:m='x'><m:localRepository> C:\\r &amp; <!-- c -->s </m:localRepository></m:settings>",
        )
        .unwrap();
        assert_eq!(maven.local_name(), "settings");
        assert_eq!(maven.children[0].local_name(), "localRepository");
        assert_eq!(maven.children[0].text, " C:\\r & s ");
    }

    #[test]
    fn accepts_a_byte_order_mark() {
        let text = format!("{}<a/>", char::from_u32(0xFEFF).unwrap());
        assert_eq!(parse(&text).unwrap().name, "a");
    }

    #[test]
    fn rejects_documents_that_are_not_well_formed() {
        for text in [
            "",
            "<chocolatey><config>",
            "<a></b>",
            "<a/><b/>",
            "<a x=1/>",
            "<a x='1' x='2'/>",
            "<a x='&bogus;'/>",
            "<!DOCTYPE a [<!ENTITY e 'x'>]><a/>",
            "text<a/>",
            "<a>&</a>",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }
}

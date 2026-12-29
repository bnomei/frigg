//! JSON as `tsconfig.json` has it: with comments, and with commas behind the last element.

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number,
    Text(String),
    List(Vec<Json>),
    /// In the order of the text. If a key is there twice, the last one counts.
    Object(Vec<(String, Json)>),
}

/// How deep values can be nested. Manifests need less than ten.
const MAX_DEPTH: usize = 40;

impl Json {
    /// Reads a text and says whether it is damaged. Damage ends the object or list that it is in.
    pub(crate) fn parse(text: &str) -> (Self, bool) {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut reader = Reader {
            text,
            at: 0,
            is_damaged: false,
        };
        let value = reader.value(0);
        reader.skip();
        let is_damaged = reader.is_damaged || value.is_none() || reader.at < text.len();
        (value.unwrap_or(Self::Null), is_damaged)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(entries) => {
                let mut entries = entries.iter().rev();
                entries
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value)
            }
            _ => None,
        }
    }

    /// An object with nothing but these keys.
    pub(crate) fn only(self, keys: &[&str]) -> Self {
        let Self::Object(mut entries) = self else {
            return self;
        };
        let own = keys.iter().filter_map(|key| {
            let (name, value) = entries.iter_mut().rfind(|(name, _)| name == key)?;
            Some((name.clone(), std::mem::replace(value, Self::Null)))
        });
        Self::Object(own.collect())
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn entries(&self) -> &[(String, Self)] {
        match self {
            Self::Object(entries) => entries,
            _ => &[],
        }
    }

    pub(crate) fn list(&self) -> &[Self] {
        match self {
            Self::List(values) => values,
            _ => &[],
        }
    }

    /// The texts in a list, or a single text.
    pub(crate) fn texts(&self) -> Vec<&str> {
        match self {
            Self::Text(text) => vec![text],
            _ => self.list().iter().filter_map(Self::text).collect(),
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    is_damaged: bool,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip(&mut self) {
        let bytes = self.text.as_bytes();
        while let Some(byte) = self.peek() {
            let rest = &bytes[self.at..];
            if byte.is_ascii_whitespace() {
                self.at += 1;
            } else if rest.starts_with(b"//") {
                let end = rest.iter().position(|byte| *byte == b'\n');
                self.at += end.unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                let end = rest[2..].windows(2).position(|pair| pair == b"*/");
                self.is_damaged |= end.is_none();
                self.at += end.map_or(rest.len(), |end| end + 4);
            } else {
                return;
            }
        }
    }

    fn take(&mut self, byte: u8) -> bool {
        self.skip();
        let is_there = self.peek() == Some(byte);
        self.at += usize::from(is_there);
        is_there
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip();
        match self.peek()? {
            b'"' => self.string().map(Json::Text),
            b'{' => {
                self.at += 1;
                let entries = self.all(b'}', |reader| {
                    reader.skip();
                    let is_key = reader.peek() == Some(b'"');
                    let key = is_key.then(|| reader.string())??;
                    let value = reader.take(b':').then(|| reader.value(depth + 1))??;
                    Some((key, value))
                });
                Some(Json::Object(entries))
            }
            b'[' => {
                self.at += 1;
                let values = self.all(b']', |reader| reader.value(depth + 1));
                Some(Json::List(values))
            }
            _ => {
                let rest = &self.text[self.at..];
                let end = rest.find(|sign: char| {
                    !(sign.is_ascii_alphanumeric() || matches!(sign, '+' | '-' | '.'))
                });
                let word = &rest[..end.unwrap_or(rest.len())];
                self.at += word.len();
                match word {
                    "null" => Some(Json::Null),
                    "true" => Some(Json::Bool(true)),
                    "false" => Some(Json::Bool(false)),
                    _ => word
                        .starts_with(|sign: char| sign == '-' || sign.is_ascii_digit())
                        .then_some(Json::Number),
                }
            }
        }
    }

    /// Everything up to the end of an object or list, or up to the first damage.
    fn all<T>(&mut self, end: u8, mut read: impl FnMut(&mut Self) -> Option<T>) -> Vec<T> {
        let mut all = Vec::new();
        while !self.take(end) {
            let one = read(self);
            let is_last = one.is_none() || !self.take(b',');
            self.is_damaged |= one.is_none();
            all.extend(one);
            if is_last {
                self.is_damaged |= !self.take(end);
                break;
            }
        }
        all
    }

    fn string(&mut self) -> Option<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let rest = self.text.get(self.at..)?;
            let end = rest.find(['"', '\\', '\n'])?;
            out.push_str(&rest[..end]);
            self.at += end + 1;
            match rest.as_bytes()[end] {
                b'"' => return Some(out),
                b'\n' => return None,
                _ => {}
            }
            let escaped = self.text.get(self.at..)?.chars().next()?;
            self.at += escaped.len_utf8();
            out.push(match escaped {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let digits = self.text.get(self.at..self.at + 4)?;
                    self.at += 4;
                    // Halves of pairs do not occur in paths and names.
                    char::from_u32(u32::from_str_radix(digits, 16).ok()?).unwrap_or('\u{fffd}')
                }
                other => other,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Json;

    #[test]
    fn comments_commas_and_damage_are_read_like_tsc_does() {
        let text =
            "// first\n{ /* a */ \"a\": [1, \"x\\\"y\\u0041\", ], \"b\": { \"c\": true, }, \"d\": ";
        let (json, is_damaged) = Json::parse(text);
        assert!(is_damaged);
        assert_eq!(json.get("a").map(Json::texts), Some(vec!["x\"yA"]));
        let inner = json.get("b").and_then(|b| b.get("c"));
        assert_eq!(inner, Some(&Json::Bool(true)));
        assert_eq!(json.get("d"), None);
        let whole = "{ \"a\": [1, -2.5e3, null, ], /* b */ \"c\": {}, }";
        assert!(!Json::parse(&format!("{whole} // end")).1);
        for end in 0..whole.len() {
            assert!(Json::parse(&whole[..end]).1, "{}", &whole[..end]);
        }
        for text in [
            "{\"a\": tru}",
            "{\"a\" 1}",
            "{a: 1}",
            "[1 2]",
            "{} {}",
            "[1}",
            "{} /*",
        ] {
            assert!(Json::parse(text).1, "{text}");
        }
    }

    #[test]
    fn deep_values_are_left_out() {
        let text = "[".repeat(100_000);
        assert!(Json::parse(&text).1);
    }
}

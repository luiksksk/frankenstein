//! The JSON that the builds read: the texts of the menus (`locales/`) and what is known of single cards (`perfis/placas.json`).
use std::collections::BTreeMap;

pub struct Locale {
    pub tag: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub messages: BTreeMap<String, String>,
}

pub struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> Self {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        Self { src: src.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.src.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.get(self.pos).copied()
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        self.skip_ws();
        match self.src.get(self.pos) {
            Some(&b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(&b) => Err(format!("expected {:?} at byte {}, got {:?}", expected as char, self.pos, b as char)),
            None => Err(format!("expected {:?} at EOF", expected as char)),
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val = 0u16;
        for _ in 0..4 {
            let b = *self.src.get(self.pos).ok_or("unexpected EOF in \\u escape")?;
            self.pos += 1;
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(format!("invalid hex digit {:?} in \\u escape", b as char)),
            };
            val = (val << 4) | u16::from(digit);
        }
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.src.get(self.pos).ok_or("unexpected EOF after \\")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.src.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("unpaired high surrogate in \\u escape".into());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("invalid low surrogate in \\u escape".into());
                            }
                            let cp = 0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            let ch = char::from_u32(cp).ok_or("invalid Unicode scalar value")?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(u32::from(code)).ok_or("invalid Unicode scalar value")?;
                            out.push(ch);
                        }
                    }
                    other => return Err(format!("unsupported escape \\{}", other as char)),
                }
                continue;
            }
            if b < 0x20 {
                return Err(format!("unescaped control byte 0x{b:02X} in string"));
            }
            let rest = std::str::from_utf8(&self.src[self.pos..]).map_err(|e| format!("invalid UTF-8: {e}"))?;
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err("unterminated string".into())
    }

    fn parse_string_array(&mut self) -> Result<Vec<String>, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            items.push(self.parse_string()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                other => return Err(format!("expected ',' or ']' in array, got {other:?}")),
            }
        }
    }

    fn parse_messages(&mut self) -> Result<BTreeMap<String, String>, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(map);
        }
        loop {
            let key = self.parse_string()?;
            self.expect(b':')?;
            let val = self.parse_string()?;
            if map.insert(key.clone(), val).is_some() {
                return Err(format!("duplicate message key {key:?}"));
            }
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(map);
                }
                other => return Err(format!("expected ',' or '}}' in messages, got {other:?}")),
            }
        }
    }

    pub fn parse_locale(&mut self) -> Result<Locale, String> {
        self.expect(b'{')?;
        let mut tag = None;
        let mut name = None;
        let mut aliases = Vec::new();
        let mut messages = None;

        if self.peek() != Some(b'}') {
            loop {
                let field = self.parse_string()?;
                self.expect(b':')?;
                match field.as_str() {
                    "tag" => tag = Some(self.parse_string()?),
                    "name" => name = Some(self.parse_string()?),
                    "aliases" => aliases = self.parse_string_array()?,
                    "messages" => messages = Some(self.parse_messages()?),
                    other => return Err(format!("unknown top-level field {other:?}")),
                }
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        break;
                    }
                    other => return Err(format!("expected ',' or '}}' at top level, got {other:?}")),
                }
            }
        } else {
            self.pos += 1;
        }
        if self.peek().is_some() {
            return Err(format!("trailing content at byte {}", self.pos));
        }

        Ok(Locale {
            tag: tag.ok_or("missing \"tag\"")?,
            name: name.ok_or("missing \"name\"")?,
            aliases,
            messages: messages.ok_or("missing \"messages\"")?,
        })
    }

    pub fn parse_cards(&mut self) -> Result<Vec<Card>, String> {
        self.expect(b'{')?;
        if self.parse_string()? != "cards" {
            return Err("expected \"cards\"".into());
        }
        self.expect(b':')?;
        self.expect(b'[')?;
        let mut cards: Vec<Card> = Vec::new();
        loop {
            let card = self.parse_card()?;
            if cards.iter().any(|c| (&c.name, &c.vram_gb) == (&card.name, &card.vram_gb)) {
                return Err(format!("{:?} is there twice", card.name));
            }
            cards.push(card);
            match self.peek() {
                Some(b',') => self.pos += 1,
                _ => break,
            }
        }
        self.expect(b']')?;
        self.expect(b'}')?;
        self.peek().map_or(Ok(cards), |_| Err(format!("trailing content at byte {}", self.pos)))
    }

    fn parse_card(&mut self) -> Result<Card, String> {
        /// The rows of the menu a card may have a value for.
        const ROWS: [&str; 8] = ["console", "resolution", "upscaler_mode", "frame_generation", "texture_detail", "draw_distance", "crowd_density", "traffic_density"];
        self.expect(b'{')?;
        let (mut words, mut settings) = (BTreeMap::new(), BTreeMap::new());
        loop {
            let field = self.parse_string()?;
            self.expect(b':')?;
            match field.as_str() {
                "settings" => settings = self.parse_messages()?,
                "name" | "vram_gb" | "source" | "note" => _ = words.insert(field, self.parse_string()?),
                other => return Err(format!("unknown field {other:?} of a card")),
            }
            match self.peek() {
                Some(b',') => self.pos += 1,
                _ => break,
            }
        }
        self.expect(b'}')?;
        let mut word = |field: &str| words.remove(field).ok_or(format!("a card has no {field:?}"));
        let (name, vram_gb, source, note) = (word("name")?, word("vram_gb")?, word("source")?, word("note")?);
        if let Some(key) = settings.keys().find(|key| !ROWS.contains(&key.as_str())) {
            return Err(format!("{name:?}: a card cannot have a value for {key:?}"));
        }
        let measured = match source.as_str() {
            "measured" => true,
            "estimated" => false,
            other => return Err(format!("{name:?}: the source is \"measured\" or \"estimated\", not {other:?}")),
        };
        Ok(Card { name, vram_gb, measured, note, settings })
    }
}

/// What is known of a card.
pub struct Card {
    pub name: String,
    pub vram_gb: String,
    pub measured: bool,
    pub note: String,
    pub settings: BTreeMap<String, String>,
}

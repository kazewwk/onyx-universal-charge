// SPDX-License-Identifier: GPL-2.0-only
use std::ops::Range;

pub struct Entry<'a> {
    pub key: &'a str,
    pub value: &'a str,
    pub span: Range<usize>,
}

pub struct Section<'a> {
    pub name: &'a str,
    pub entries: Vec<Entry<'a>>,
    pub malformed: bool,
}

impl<'a> Section<'a> {
    pub fn entry(&self, key: &str) -> Option<&Entry<'a>> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    pub fn value(&self, key: &str) -> Option<&'a str> {
        self.entry(key).map(|entry| entry.value)
    }
}

pub struct Conf<'a> {
    pub sections: Vec<Section<'a>>,
    source: &'a str,
}

impl<'a> Conf<'a> {
    pub fn parse(source: &'a str) -> Self {
        let mut sections = Vec::new();
        let mut current: Option<Section<'_>> = None;
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            let trimmed = line.trim();
            let header = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
            if trimmed.is_empty() || header.is_some() {
                sections.extend(current.take());
                if let Some(name) = header {
                    current = Some(Section { name, entries: Vec::new(), malformed: name.is_empty() });
                }
            } else if let Some(section) = &mut current {
                if !trimmed.starts_with('#') && !trimmed.starts_with(';') && !trimmed.starts_with("//") {
                    if let Some(key_end) = trimmed.find(char::is_whitespace) {
                        let key = &trimmed[..key_end];
                        let value = trimmed[key_end..].trim_start();
                        let start = offset + line.len() - line.trim_start().len() + trimmed.len() - value.len();
                        section.entries.push(Entry { key, value, span: start..start + value.len() });
                    } else {
                        section.malformed = true;
                    }
                }
            }
            offset += line.len();
        }
        sections.extend(current);
        Self { sections, source }
    }

    pub fn replace(&self, mut changes: Vec<(Range<usize>, String)>) -> String {
        changes.sort_by_key(|(range, _)| range.start);
        let mut result = String::with_capacity(self.source.len());
        let mut offset = 0;
        for (range, value) in changes {
            result.push_str(&self.source[offset..range.start]);
            result.push_str(&value);
            offset = range.end;
        }
        result.push_str(&self.source[offset..]);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmodified_text_round_trips_byte_for_byte() {
        for text in [
            "[FIRST]\r\n  key\t value   \r\n# inline comment\r\n\r\n[SECOND]\r\nalgo_type  test",
            "\t[FIRST] \ntrig  1000\t2000 \n[SECOND]\nvalue  X\n\n",
            "outside a section\n\n",
            "",
        ] {
            let conf = Conf::parse(text);
            assert_eq!(conf.replace(Vec::new()).as_bytes(), text.as_bytes());
        }
    }

    #[test]
    fn replaces_only_the_value_span() {
        let text = "[TEST]\r\n  trig\t  1000\t2000 \t\r\n";
        let conf = Conf::parse(text);
        let trig = conf.sections[0].entry("trig").unwrap();
        assert_eq!(trig.value, "1000\t2000");
        assert_eq!(conf.replace(vec![(trig.span.clone(), "3000 4000".into())]), "[TEST]\r\n  trig\t  3000 4000 \t\r\n");
    }
}

//! Cuts a poll into its `@@name` sections.

use super::json;

pub struct Section<'a> {
    pub name: &'a str,
    pub arg: &'a str,
    pub body: &'a str,
    /// Another section follows, so the body is not cut short.
    pub closed: bool,
}

impl<'a> Section<'a> {
    /// The lines that say something.
    pub fn lines(&self) -> impl Iterator<Item = &'a str> {
        self.body.lines().filter(|l| !l.trim().is_empty())
    }
}

pub struct Sections<'a>(Vec<Section<'a>>);

impl<'a> Sections<'a> {
    pub fn split(text: &'a str) -> Self {
        // An unfinished last line could hold half a number, so it is dropped.
        let text = match text.rfind('\n') {
            _ if text.ends_with("\n@@end") => text,
            Some(i) => &text[..=i],
            None => "",
        };
        let mut sections = Vec::new();
        let mut json_seen = Vec::new();
        let mut next = next_header(text, 0);
        while let Some(start) = next {
            let body = text[start..].find('\n').map_or(text.len(), |i| start + i + 1);
            let header = text[start + 2..body].trim();
            let (name, arg) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
            let mut from = body;
            // Device names in the JSON lists may hold line breaks and so fake
            // a header. Only the first list of a name counts, which also keeps
            // this from scanning the rest of the text over and over.
            if matches!(name, "satdevices" | "devices") && !json_seen.contains(&name) {
                json_seen.push(name);
                from += json::sound_prefix(&text[body..]).unwrap_or(0);
            }
            next = next_header(text, from);
            let end = next.unwrap_or(text.len());
            sections.push(Section { name, arg: arg.trim(), body: &text[body..end], closed: next.is_some() });
        }
        Self(sections)
    }

    pub fn all<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Section<'a>> {
        self.0.iter().filter(move |s| s.name == name)
    }

    pub fn first(&self, name: &str) -> Option<&Section<'a>> {
        self.0.iter().find(|s| s.name == name)
    }

    /// The end marker counts only as the last thing in the poll. Anywhere else
    /// it came out of a device name.
    pub fn reached_end(&self) -> bool {
        self.0.last().is_some_and(|s| s.name == "end" && s.body.trim().is_empty())
    }
}

/// Start of the first header line at or after `from`.
fn next_header(text: &str, from: usize) -> Option<usize> {
    let b = text.as_bytes();
    text[from..]
        .match_indices("@@")
        .map(|(i, _)| from + i)
        .find(|&i| (i == 0 || b[i - 1] == b'\n') && b.get(i + 2).is_some_and(u8::is_ascii_lowercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<&str> {
        Sections::split(text).0.iter().map(|s| s.name).collect()
    }

    #[test]
    fn headers_only_count_at_the_start_of_a_line() {
        assert_eq!(names("junk\n@@a 1\nx @@b\n @@c\n@@\n@@D\n@@d\n"), ["a", "d"]);
    }

    #[test]
    fn an_unfinished_line_is_dropped_unless_it_is_the_end_marker() {
        let s = Sections::split("@@ap x\nBytes = 12\nBytes = 34");
        assert_eq!(s.0[0].body, "Bytes = 12\n");
        assert!(!s.0[0].closed);
        assert!(Sections::split("@@a\n@@end").reached_end());
        assert!(!Sections::split("@@a\n@@en").reached_end());
        assert!(!Sections::split("@@end\n@@a\n").reached_end());
    }

    #[test]
    fn a_sound_list_may_contain_a_header() {
        assert_eq!(names("@@devices 1\n[{\"n\": \"a\n@@end\n]\"}]\n@@leases\n"), ["devices", "leases"]);
        // A broken one ends at the next header, whatever it is.
        assert_eq!(names("@@devices 1\n[{\"n\": \"a\n@@leases\n@@end\n"), ["devices", "leases", "end"]);
        assert_eq!(names("@@devices 1\n@@satdevices\n[]\n@@end\n"), ["devices", "satdevices", "end"]);
    }
}

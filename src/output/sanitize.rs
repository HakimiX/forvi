//! Neutralise untrusted text (paths, process names, Git output) before it
//! reaches a terminal.

const BIDI: &[char] = &[
    '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}',
];

/// Escape control and bidi-override characters and truncate to `max` chars.
pub fn line(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len().min(max));
    let mut count = 0;
    for c in s.chars() {
        if c.is_control() || BIDI.contains(&c) {
            let piece = format!("\\u{{{:x}}}", c as u32);
            if count + piece.len() > max {
                out.push('…');
                return out;
            }
            count += piece.len();
            out.push_str(&piece);
        } else {
            if count + 1 > max {
                out.push('…');
                return out;
            }
            count += 1;
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_truncates() {
        assert_eq!(line("a\x1b[31mb", 100), "a\\u{1b}[31mb");
        assert_eq!(line("x\u{202E}y", 100), "x\\u{202e}y");
        assert_eq!(line("a\nb\u{7f}\u{85}", 100), "a\\u{a}b\\u{7f}\\u{85}");
        assert_eq!(line("abcdef", 3), "abc…");
        assert_eq!(line("", 3), "");
        assert_eq!(line("日本語", 10), "日本語");
    }
}

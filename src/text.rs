use ratatui::text::Span;

fn width(text: &str) -> usize {
    Span::raw(text).width()
}

fn take_width(text: &str, limit: usize) -> usize {
    text.char_indices()
        .map(|(start, letter)| start + letter.len_utf8())
        .take_while(|&end| width(&text[..end]) <= limit)
        .last()
        .unwrap_or_default()
}

pub fn fit(text: &str, limit: usize) -> String {
    if width(text) <= limit {
        return text.to_owned();
    }
    let end = take_width(text, limit.saturating_sub(1));
    format!("{}…", text[..end].trim_end())
}

pub fn fit_middle(text: &str, limit: usize, kept_end: usize) -> String {
    let Some(split) = text.len().checked_sub(kept_end) else {
        return fit(text, limit);
    };
    if width(text) <= limit || limit <= kept_end || !text.is_char_boundary(split) {
        return fit(text, limit);
    }
    let (start, end) = text.split_at(split);
    format!("{}{end}", fit(start, limit - width(end)))
}

pub fn wrap(text: &str, first: usize, rest: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut limit = first.max(1);
    for word in text.split_whitespace() {
        let gap = usize::from(!line.is_empty());
        if width(&line) + gap + width(word) <= limit {
            if gap == 1 {
                line.push(' ');
            }
            line.push_str(word);
            continue;
        }
        let mut word = word;
        let room = limit.saturating_sub(width(&line) + gap);
        if gap == 1 && width(word) > rest {
            let (start, end) = word.split_at(take_width(word, room));
            if !start.is_empty() {
                line.push(' ');
                line.push_str(start);
                word = end;
            }
        }
        if gap == 1 {
            lines.push(std::mem::take(&mut line));
            limit = rest.max(1);
        }
        while width(word) > limit {
            let one_letter = word.chars().next().map_or(0, char::len_utf8);
            let (start, end) = word.split_at(take_width(word, limit).max(one_letter));
            lines.push(start.to_owned());
            limit = rest.max(1);
            word = end;
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_text_to_fit() {
        assert_eq!(fit("United States", 13), "United States");
        assert_eq!(fit("United States", 9), "United S…");
        assert_eq!(fit("United States", 8), "United…");
        assert_eq!(fit("日本語", 5), "日本…");
    }

    #[test]
    fn keeps_the_port_when_shortening_an_address() {
        let address = "[2001:db8:aaaa:bbbb::1]:443";
        assert_eq!(fit_middle(address, 40, 4), address);
        assert_eq!(fit_middle(address, 14, 4), "[2001:db8…:443");
        assert_eq!(fit_middle(address, 3, 4), "[2…");
    }

    #[test]
    fn wraps_words_and_breaks_long_ones() {
        assert_eq!(wrap("one two three", 7, 5), ["one two", "three"]);
        assert_eq!(wrap("/a/long/path x", 4, 6), ["/a/l", "ong/pa", "th x"]);
        assert_eq!(wrap("at /long/path", 6, 5), ["at /lo", "ng/pa", "th"]);
        assert_eq!(wrap("日本", 1, 1), ["日", "本"]);
        assert_eq!(wrap("", 5, 5).len(), 0);
    }
}

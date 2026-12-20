//! A small, allocation-conscious IRC line parser (RFC 1459 + Twitch tags).

use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct IrcLine {
    pub tags: HashMap<String, String>,
    pub prefix: String,
    pub command: String,
    pub params: Vec<String>,
    pub trailing: String,
}

impl IrcLine {
    pub fn tag(&self, key: &str) -> &str {
        self.tags.get(key).map(String::as_str).unwrap_or("")
    }
}

pub fn parse(input: &str) -> IrcLine {
    let mut line = input;
    if line.len() > 64 * 1024 {
        // Never slice through a UTF-8 code point: that would panic.
        let mut end = 64 * 1024;
        while end > 0 && !line.is_char_boundary(end) {
            end -= 1;
        }
        line = &line[..end];
    }
    let mut result = IrcLine {
        tags: HashMap::new(),
        prefix: String::new(),
        command: String::new(),
        params: Vec::new(),
        trailing: String::new(),
    };
    let mut rest = line;

    if let Some(stripped) = rest.strip_prefix('@') {
        let Some((tag_part, after)) = stripped.split_once(' ') else {
            return result;
        };
        for tag in tag_part.split(';') {
            if let Some((key, value)) = tag.split_once('=') {
                result.tags.insert(key.to_owned(), unescape_tag(value));
            } else if !tag.is_empty() {
                result.tags.insert(tag.to_owned(), String::new());
            }
        }
        rest = after;
    }

    if let Some(stripped) = rest.strip_prefix(':') {
        let Some((prefix, after)) = stripped.split_once(' ') else {
            return result;
        };
        result.prefix = prefix.to_owned();
        rest = after;
    }

    let (command, tail) = match rest.split_once(' ') {
        Some((cmd, tail)) => (cmd, tail),
        None => (rest, ""),
    };
    result.command = command.to_ascii_uppercase();

    if let Some((before, trailing)) = tail.split_once(" :") {
        result.params = before.split_whitespace().map(str::to_owned).collect();
        result.trailing = trailing.to_owned();
    } else if let Some(trailing) = tail.strip_prefix(':') {
        result.trailing = trailing.to_owned();
    } else {
        result.params = tail.split_whitespace().map(str::to_owned).collect();
    }
    result
}

fn unescape_tag(value: &str) -> String {
    // Twitch escapes `\:`, `\s`, `\\` and `\r` in tag values.
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_privmsg_with_tags() {
        let line = "@display-name=Test_User;mod=1 :test_user!test_user@test_user.tmi.twitch.tv PRIVMSG #chan :Hello world";
        let parsed = parse(line);
        assert_eq!(parsed.command, "PRIVMSG");
        assert_eq!(parsed.tag("display-name"), "Test_User");
        assert_eq!(parsed.tag("mod"), "1");
        assert_eq!(parsed.trailing, "Hello world");
        assert_eq!(parsed.params, vec!["#chan"]);
    }

    #[test]
    fn parses_ping() {
        let parsed = parse("PING :tmi.twitch.tv");
        assert_eq!(parsed.command, "PING");
        assert_eq!(parsed.trailing, "tmi.twitch.tv");
    }

    #[test]
    fn unescapes_system_message() {
        let parsed = parse("@msg-id=sub;system-msg=user\\ssubscribes :tmi.twitch.tv USERNOTICE #chan");
        assert_eq!(parsed.tag("system-msg"), "user subscribes");
    }
}

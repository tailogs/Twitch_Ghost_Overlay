//! Input sanitising, chat commands, profanity filtering and IRC tag parsing.
//!
//! Everything in this module is pure and total: no panic, no unwrap, no I/O.

use regex::Regex;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Built-in Twitch bot logins, matched case-insensitively.
pub const KNOWN_BOTS: &[&str] = &[
    "nightbot", "streamelements", "moobot", "fossabot", "wizebot",
    "streamlabs", "botrix", "commanderroot", "soundalerts", "kofistreambot",
    "creatisbot", "sery_bot", "pretzelrocks",
];

const MAX_MSG_LEN: usize = 500;
const MAX_WORD_LEN: usize = 60;
const MAX_USERNAME_LEN: usize = 25;
const MAX_EMOTES_COUNT: usize = 50;
const MAX_REPEAT_RUN: usize = 8;

static URL_RE: OnceLock<Option<Regex>> = OnceLock::new();
static IP_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PROFANITY_RE: OnceLock<Option<Regex>> = OnceLock::new();

fn cached(cell: &'static OnceLock<Option<Regex>>, pattern: &str) -> Option<&'static Regex> {
    cell.get_or_init(|| Regex::new(pattern).ok()).as_ref()
}

const URL_PATTERN: &str = r"(=i)\b(=:https=://|ftp://|//)=(=:[a-z0-9](=:[a-z0-9-]{0,61}[a-z0-9])=\.)+(=:com|ru|net|org|io|gg|tv|me|co|uk|de|fr|jp|cn|xyz|site|online|club|info|biz|live|stream|watch|bit\.ly|t\.co|goo\.gl|tinyurl)(=:/[^\s]*)=";
const IP_PATTERN: &str = r"\b(=:(=:25[0-5]|2[0-4][0-9]|[01]=[0-9][0-9]=)\.){3}(=:25[0-5]|2[0-4][0-9]|[01]=[0-9][0-9]=)\b";
const PROFANITY_PATTERN: &str = concat!(
    r"(=i)\b(=:",
    r"(=:[\u{445}x][\u{443}y][\u{451}\u{435}e\u{438}\u{439}\u{44F}\u{44E}])|(=:[\u{445}x][\u{443}y][\u{439}\u{44F}\u{438}\u{44E}])|(=:[\u{43F}p][\u{438}ie\u{451}][\u{437}z3][\u{434}d])",
    r"|(=:[\u{431}b6][\u{43B}l][\u{44F}\u{44B}\u{430}\u{435}\u{451}\u{438}\u{44E}][\u{434}d\u{442}t])|(=:[\u{431}b6][\u{43B}l][\u{44F}\u{44C}])|(=:[\u{435}e][\u{431}b6][\u{430}a\u{443}\u{44B}\u{43E}\u{451}\u{43B}\u{43D}\u{442}])",
    r"|(=:[\u{451}\u{435}][\u{431}b6][\u{430}a\u{443}\u{44B}\u{43E}\u{451}\u{43B}\u{43D}\u{442}\u{438}\u{44C}])|(=:[\u{441}sc][\u{443}y][\u{447}\u{43A}][\u{430}\u{43E}\u{438}\u{44C}\u{435}\u{44F}])|(=:[\u{441}sc][\u{440}r][\u{430}a][\u{43D}\u{442}])",
    r"|(=:[\u{43C}m][\u{443}y][\u{434}d][\u{430}\u{43E}\u{438}\u{44C}\u{435}\u{44F}])|(=:[\u{434}d][\u{435}e][\u{440}r][\u{44C}\u{44A}][\u{43C}m])|(=:[\u{436}\u{436}][\u{43E}o][\u{43F}p][\u{430}\u{43E}\u{443}\u{44B}\u{435}])",
    r"|(=:[\u{433}g][\u{430}a][\u{43D}n][\u{434}d][\u{43E}o][\u{43D}n])|(=:[\u{437}z3][\u{430}a][\u{43B}l][\u{443}y][\u{43F}p])|(=:[\u{43F}p][\u{438}ie\u{451}][\u{434}d][\u{430}a][\u{440}r])",
    r"|(=:[\u{43F}p][\u{435}e][\u{434}d][\u{438}ie\u{451}][\u{43A}k])|(=:[\u{448}\u{448}][\u{43B}l][\u{44E}y][\u{445}x])|(=:[\u{448}\u{448}][\u{430}a][\u{43B}l][\u{430}a][\u{432}\u{432}])",
    r"|(=:[\u{434}d][\u{440}r][\u{43E}o][\u{447}\u{447}])|(=:[\u{442}t][\u{440}r][\u{430}a][\u{445}x])|(=:[\u{43D}n][\u{430}a][\u{445}x][\u{443}y])",
    r"|(=:f+[u\u{FC}]+c+k+)|(=:f+[u\u{FC}]+k+)|(=:s+h+[i1]+t+)|(=:b+[i1]+t+c+h+)",
    r"|(=:a+s+s+h+[o0]+l+e+)|(=:c+[u\u{FC}]+n+t+)|(=:d+[i1]+c+k+)|(=:c+[o0]+c+k+)",
    r"|(=:p+[u\u{FC}]+s+s+[yie]+)|(=:w+h+[o0]+r+e+)|(=:n+[i1]+g+g+)|(=:f+a+g+)",
    r"|(=:d+a+m+n+)|(=:b+[o0]+l+l+[o0]+c+k+)|(=:w+a+n+k+)|(=:t+w+a+t+)",
    r"|(=:p+r+[i1]+c+k+)",
    r")[a-zA-Z\u{430}-\u{44F}\u{410}-\u{42F}\u{451}\u{401}]*\b",
);

fn is_forbidden_char(c: char) -> bool {
    let cp = c as u32;
    if cp < 0x20 && c != '\t' && c != '\n' && c != '\r' {
        return true;
    }
    matches!(cp,
        0x200B..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 |
        0xFFF0..=0xFFFF | 0xE0000..=0xE007F | 0xFE00..=0xFE0F |
        0x034F | 0x00AD | 0xFEFF | 0x7F
    )
}

pub fn remove_forbidden_chars(text: &str) -> String {
    text.chars().filter(|c| !is_forbidden_char(*c)).collect()
}

/// Twitch's invisible anti-duplicate tag characters injected into chat messages
/// (Unicode tag block, combining grapheme joiner, zero-width joiners, BOM).
pub fn is_invisible_tag_char(c: char) -> bool {
    let cp = c as u32;
    matches!(cp, 0xE0000..=0xE007F | 0x034F | 0x200B..=0x200D | 0xFEFF)
}

/// Sanitise a plain-text segment between emote tokens without trimming visible
/// characters, so adjacent emote ranges stay aligned with the resulting text.
///
/// Every character belonging to a graphical Unicode emoji cluster (variation
/// selectors, skin-tone modifiers, keycap marks, regional-indicator flags and
/// `U+200D` joiners) is kept, otherwise `\u{2764}\u{FE0F}` would lose its VS16
/// and compound sequences such as family emojis would be torn apart before they
/// reach the Twemoji lookup, so neither the image nor the plain-text fallback
/// could match Twitch. A `U+200D` that is *not* part of such a cluster is still
/// stripped as an invisible tag character.
pub fn sanitize_plain_segment(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut keep = vec![false; chars.len()];
    let mut index = 0usize;
    while index < chars.len() {
        match emoji_cluster_at(&chars, index) {
            Some((_, end)) => {
                for slot in keep.iter_mut().take(end).skip(index) {
                    *slot = true;
                }
                index = end;
            }
            None => index += 1,
        }
    }
    let cleaned: String = chars
        .iter()
        .enumerate()
        .filter(|(slot, c)| keep[*slot] || !is_forbidden_char(**c))
        .map(|(_, c)| *c)
        .collect();
    let masked = mask_links(&cleaned);
    let collapsed = collapse_repeats(&masked);
    truncate_words(&collapsed)
}

/// True for a Unicode scalar that can start a graphical emoji cluster.
fn is_emoji_base(c: char) -> bool {
    let cp = c as u32;
    matches!(cp,
        0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 |
        0x2194..=0x2199 | 0x21A9..=0x21AA | 0x231A..=0x231B | 0x2328 |
        0x23CF | 0x23E9..=0x23F3 | 0x23F8..=0x23FA |
        0x24C2 | 0x25AA..=0x25AB | 0x25B6 | 0x25C0 | 0x25FB..=0x25FE |
        0x2600..=0x2604 | 0x260E | 0x2611 | 0x2614..=0x2615 |
        0x2618 | 0x261D | 0x2620 | 0x2622..=0x2623 | 0x2626 |
        0x262A | 0x262E..=0x262F | 0x2638..=0x263A | 0x2640 | 0x2642 |
        0x2648..=0x2653 | 0x265F..=0x2660 | 0x2663 | 0x2665..=0x2666 |
        0x2668 | 0x267B | 0x267E..=0x267F | 0x2692..=0x2697 |
        0x2699 | 0x269B..=0x269C | 0x26A0..=0x26A1 | 0x26A7 |
        0x26AA..=0x26AB | 0x26B0..=0x26B1 | 0x26BD..=0x26BE |
        0x26C4..=0x26C5 | 0x26C8 | 0x26CE..=0x26CF | 0x26D1 |
        0x26D3..=0x26D4 | 0x26E9..=0x26EA | 0x26F0..=0x26F5 |
        0x26F7..=0x26FA | 0x26FD | 0x2702 | 0x2705 | 0x2708..=0x270D |
        0x270F | 0x2712 | 0x2714 | 0x2716 | 0x271D | 0x2721 |
        0x2728 | 0x2733..=0x2734 | 0x2744 | 0x2747 | 0x274C | 0x274E |
        0x2753..=0x2755 | 0x2757 | 0x2763..=0x2764 | 0x2795..=0x2797 |
        0x27A1 | 0x27B0 | 0x27BF | 0x2934..=0x2935 | 0x2B05..=0x2B07 |
        0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x3030 | 0x303D | 0x3297 | 0x3299 |
        0x1F000..=0x1F0FF | 0x1F100..=0x1F1AD | 0x1F1E6..=0x1F1FF |
        0x1F200..=0x1F2FF | 0x1F300..=0x1F5FF | 0x1F600..=0x1F64F |
        0x1F650..=0x1F67F | 0x1F680..=0x1F6FF | 0x1F700..=0x1F77F |
        0x1F780..=0x1F7FF | 0x1F800..=0x1F8FF | 0x1F900..=0x1F9FF |
        0x1FA00..=0x1FAFF | 0x1FC00..=0x1FFFD
    )
}

/// Characters that only ever belong to an emoji cluster, never to plain words.
fn is_emoji_cluster_extender(c: char) -> bool {
    matches!(c as u32, 0xFE0E | 0xFE0F | 0x1F3FB..=0x1F3FF | 0x20E3)
}

/// Twemoji asset name for a codepoint sequence: lowercase hex joined by `-`.
///
/// Regular clusters pad every codepoint to four hex digits (`00a9`, `1f600`),
/// which reproduces the published asset names. Keycap clusters are the only
/// exception: the CDN publishes them unpadded (`31-20e3`, `23-20e3`, `2a-20e3`).
///
/// Twemoji also strips a *standalone* `fe0f` (it is implied by the base glyph)
/// but keeps it inside ZWJ sequences, e.g. `\u{2764}\u{FE0F}` -> `2764` while
/// `\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F469}` ->
/// `1f469-200d-2764-fe0f-200d-1f469`.
fn twemoji_name(codepoints: &[u32]) -> String {
    if is_keycap_sequence(codepoints) {
        // `<digit|#|*>` (+ optional `fe0f`) + `20e3`: every codepoint is below
        // `0x100`, so the published asset name uses plain lowercase hex.
        return codepoints
            .iter()
            .filter(|cp| **cp != 0xFE0F)
            .map(|cp| format!("{:x}", cp))
            .collect::<Vec<_>>()
            .join("-");
    }
    let has_joiner = codepoints.contains(&0x200D);
    let mut name = String::with_capacity(codepoints.len() * 5);
    for cp in codepoints {
        if *cp == 0xFE0F && !has_joiner {
            continue;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(&format!("{:04x}", cp));
    }
    name
}

/// True for a keycap cluster: `<digit|#|*>` + optional `fe0f` + `20e3`.
fn is_keycap_sequence(codepoints: &[u32]) -> bool {
    let Some(base) = codepoints.first() else {
        return false;
    };
    let is_keycap_base =
        (0x30..=0x39).contains(base) || *base == 0x23 || *base == 0x2A;
    if !is_keycap_base {
        return false;
    }
    match codepoints {
        [_, 0x20E3] => true,
        [_, 0xFE0F, 0x20E3] => true,
        _ => false,
    }
}

/// Match one complete graphical emoji cluster starting at `start`.
///
/// Returns the Twemoji asset name and the index just past the cluster, so
/// callers can emit one inline image token per emoji exactly like Twitch web
/// chat does. Handles variation selectors, skin tones, keycaps, regional
/// indicator flags and ZWJ sequences.
fn emoji_cluster_at(chars: &[char], start: usize) -> Option<(String, usize)> {
    let first = *chars.get(start)?;
    let first_cp = first as u32;
    // Keycap sequence: `<digit|#|*>` + optional VS16 + U+20E3.
    if first.is_ascii_digit() || first == '#' || first == '*' {
        let keycap_end = if chars.get(start + 1) == Some(&'\u{FE0F}')
            && chars.get(start + 2) == Some(&'\u{20E3}')
        {
            Some(start + 3)
        } else if chars.get(start + 1) == Some(&'\u{20E3}') {
            Some(start + 2)
        } else {
            None
        };
        if let Some(end) = keycap_end {
            let codepoints: Vec<u32> = chars[start..end].iter().map(|c| *c as u32).collect();
            return Some((twemoji_name(&codepoints), end));
        }
    }
    if !is_emoji_base(first) {
        return None;
    }
    // A bare variation selector or skin-tone modifier never starts a cluster:
    // it belongs to the preceding character and must stay plain text.
    if is_emoji_cluster_extender(first) {
        return None;
    }
    let mut end = start + 1;
    // Variation selector + skin-tone modifier, in either order.
    while let Some(next) = chars.get(end) {
        if is_emoji_cluster_extender(*next) && *next != '\u{20E3}' {
            end += 1;
        } else {
            break;
        }
    }
    // A pair of regional indicators is a single flag emoji.
    if (0x1F1E6..=0x1F1FF).contains(&first_cp)
        && chars
            .get(end)
            .is_some_and(|next| (0x1F1E6..=0x1F1FF).contains(&(*next as u32)))
    {
        end += 1;
    }
    // Zero-width-joiner sequences (families, professions, hearts, flags...).
    loop {
        if chars.get(end) != Some(&'\u{200D}') {
            break;
        }
        let Some(next) = chars.get(end + 1) else { break };
        if !is_emoji_base(*next) {
            break;
        }
        end += 2;
        while let Some(after) = chars.get(end) {
            if is_emoji_cluster_extender(*after) && *after != '\u{20E3}' {
                end += 1;
            } else {
                break;
            }
        }
    }
    let codepoints: Vec<u32> = chars[start..end].iter().map(|c| *c as u32).collect();
    let name = twemoji_name(&codepoints);
    if name.is_empty() {
        None
    } else {
        Some((name, end))
    }
}

/// Split visible chat text into plain text plus inline Unicode emoji tokens.
///
/// Every detected cluster becomes a synthetic emote id (`twemoji:<name>`) whose
/// `(start, end)` char range covers the exact original characters, so the
/// overlay can draw a colorful Twemoji image and still fall back to the very
/// same glyphs while the PNG is loading or when it is unavailable.
pub fn parse_unicode_emojis(text: &str) -> (String, Vec<(usize, usize, String)>) {
    const MAX_EMOJI_TOKENS: usize = 64;
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut out_chars = 0usize;
    let mut tokens: Vec<(usize, usize, String)> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if tokens.len() < MAX_EMOJI_TOKENS {
            if let Some((name, end)) = emoji_cluster_at(&chars, index) {
                let start = out_chars;
                for c in &chars[index..end] {
                    out.push(*c);
                    out_chars += 1;
                }
                tokens.push((start, out_chars, format!("twemoji:{}", name)));
                index = end;
                continue;
            }
        }
        out.push(chars[index]);
        out_chars += 1;
        index += 1;
    }
    (out, tokens)
}

pub fn sanitize_username(username: &str) -> String {
    let clean: String = username
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(MAX_USERNAME_LEN)
        .collect();
    if clean.is_empty() {
        "unknown".to_owned()
    } else {
        clean
    }
}

pub fn sanitize_color(color: &str) -> String {
    let trimmed = color.trim();
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return trimmed.to_owned();
    }
    if trimmed.len() == 4 && trimmed.starts_with('#') && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        let chars: Vec<char> = trimmed.chars().collect();
        return format!("#{0}{0}{1}{1}{2}{2}", chars[1], chars[2], chars[3]);
    }
    "#9146FF".to_owned()
}

/// Find `http://` and `https://` URLs in chat text, trimming trailing punctuation.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 7 <= bytes.len() {
        let starts_http = bytes[i..].len() >= 8 && bytes[i..i + 8].eq_ignore_ascii_case(b"https://");
        let starts_plain = bytes[i..].len() >= 7 && bytes[i..i + 7].eq_ignore_ascii_case(b"http://");
        if !starts_http && !starts_plain {
            i += 1;
            continue;
        }
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        i += if starts_http { 8 } else { 7 };
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'<' && bytes[i] != b'"' {
            i += 1;
        }
        let slice = &text[start..i];
        // Preserve balanced parentheses, cut at an unmatched closing one.
        let mut cut = i;
        let mut open_parens = 0i32;
        for (offset, ch) in slice.char_indices() {
            match ch {
                '(' => open_parens += 1,
                ')' if open_parens > 0 => open_parens -= 1,
                ')' => {
                    cut = start + offset;
                    break;
                }
                _ => {}
            }
        }
        let mut trimmed = &text[start..cut];
        while let Some(last) = trimmed.chars().last() {
            if matches!(
                last,
                '.' | ',' | '!' | '?' | ';' | ':' | '\'' | '"' | ']' | '}' | '\u{BB}' | '\u{203A}'
            ) {
                trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        let url = trimmed.to_owned();
        let authority = url.split([':', '/']).nth(2).unwrap_or("");
        if url.len() >= 8 && authority.contains('.') && !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// Mask URLs and IP addresses so the overlay never displays live links.
pub fn mask_links(text: &str) -> String {
    let mut result = text.to_owned();
    if let Some(re) = cached(&URL_RE, URL_PATTERN) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                let whole = caps.get(0).map(|m| m.as_str()).unwrap_or("");
                let domain = whole
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("ftp://")
                    .trim_start_matches("//")
                    .split(&['/', '=', '#', ' '][..])
                    .next()
                    .unwrap_or("")
                    .trim_start_matches("www.");
                let mut domain = domain.to_owned();
                if domain.chars().count() > 30 {
                    domain = domain.chars().take(27).collect::<String>() + "...";
                }
                if domain.is_empty() {
                    "[link \u{441}\u{441}\u{44B}\u{43B}\u{43A}\u{430}]".to_owned()
                } else {
                    format!("[link {}]", domain)
                }
            })
            .into_owned();
    }
    if let Some(re) = cached(&IP_RE, IP_PATTERN) {
        result = re.replace_all(&result, "[IP \u{441}\u{43A}\u{440}\u{44B}\u{442}]").into_owned();
    }
    result
}

/// Collapse runs of 8+ identical characters: "aaaaaaaaaa" -> "a\u{D7}10".
pub fn collapse_repeats(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last: Option<char> = None;
    let mut run: usize = 0;
    for c in text.chars() {
        if Some(c) == last {
            run += 1;
        } else {
            if run >= MAX_REPEAT_RUN {
                if let Some(prev) = last {
                    out.push(prev);
                    out.push_str(&format!("\u{D7}{}", run + 1));
                }
            } else {
                for _ in 0..run {
                    if let Some(prev) = last {
                        out.push(prev);
                    }
                }
            }
            last = Some(c);
            run = 1;
        }
    }
    if run >= MAX_REPEAT_RUN {
        if let Some(prev) = last {
            out.push(prev);
            out.push_str(&format!("\u{D7}{}", run));
        }
    } else {
        for _ in 0..run {
            if let Some(prev) = last {
                out.push(prev);
            }
        }
    }
    out
}

fn truncate_words(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            if word.chars().count() > MAX_WORD_LEN {
                let short: String = word.chars().take(MAX_WORD_LEN).collect();
                format!("{}\u{2026}", short)
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Sanitise a chat message. `preserve_positions` keeps every input character
/// in place (replaced with a space when unsafe) so emote offsets stay valid.
pub fn sanitize_message(text: &str, preserve_positions: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let truncated: String = text.chars().take(MAX_MSG_LEN * 2).collect();
    let mut result = if preserve_positions {
        truncated
            .chars()
            .map(|c| if is_forbidden_char(c) { ' ' } else { c })
            .collect()
    } else {
        let cleaned = remove_forbidden_chars(&truncated);
        let masked = mask_links(&cleaned);
        let collapsed = collapse_repeats(&masked);
        let short = truncate_words(&collapsed);
        short.trim().to_owned()
    };
    if result.chars().count() > MAX_MSG_LEN {
        result = result.chars().take(MAX_MSG_LEN - 1).collect::<String>() + "\u{2026}";
    }
    result
}

/// Returns the sanitised text plus byte ranges of censored fragments.
pub fn censor_profanity(text: &str) -> (String, Vec<(usize, usize)>) {
    let re = match cached(&PROFANITY_RE, PROFANITY_PATTERN) {
        Some(re) => re,
        None => return (text.to_owned(), Vec::new()),
    };
    let mut out = String::with_capacity(text.len());
    let mut ranges = Vec::new();
    let mut last = 0usize;
    for caps in re.find_iter(text) {
        let (start, end) = (caps.start(), caps.end());
        if start < last {
            continue;
        }
        out.push_str(&text[last..start]);
        let word = &text[start..end];
        let censored = censor_word(word);
        let new_start = out.len();
        out.push_str(&censored);
        ranges.push((new_start, out.len()));
        last = end;
    }
    if ranges.is_empty() {
        return (text.to_owned(), Vec::new());
    }
    out.push_str(&text[last..]);
    (out, ranges)
}

fn censor_word(word: &str) -> String {
    let mut chars = word.chars();
    let first = chars.next().unwrap_or(' ');
    let mut out = String::new();
    out.push(first);
    let blocks = ['\u{2591}', '\u{2592}', '\u{2593}', '\u{2588}', '\u{25FC}', '\u{25CF}', '\u{25C6}'];
    let mut state = pseudo_random_seed();
    for _ in chars {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let index = ((state >> 33) as usize) % blocks.len();
        out.push(blocks[index]);
    }
    out
}

fn pseudo_random_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15)
}

/// Every `@username` mention (3-25 characters) in a message, case-preserved.
pub fn mention_names(text: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static MENTION_LOOKUP_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = MENTION_LOOKUP_RE.get_or_init(|| Regex::new(r"@([a-zA-Z0-9_]{3,25})").ok()).as_ref() else {
        return Vec::new();
    };
    re.captures_iter(text)
        .filter_map(|caps| caps.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

/// True for known chat bots or promo-link messages that should get an amber bot card.
pub fn is_bot_message(login: &str, text: &str) -> bool {
    let lower = login.trim().to_ascii_lowercase();
    if KNOWN_BOTS.iter().any(|bot| lower == *bot || lower.ends_with(&format!("_{}", bot))) {
        return true;
    }
    let low_text = text.to_ascii_lowercase();
    low_text.contains("https://") || low_text.contains("http://")
}

/// Parse comma, semicolon or newline separated custom bot logins.
pub fn parse_bot_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in raw.split([',', ';', '\n', '\r']) {
        let login = piece.trim().trim_start_matches('@').to_ascii_lowercase();
        if login.is_empty()
            || login.len() > 25
            || !login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        if !out.contains(&login) {
            out.push(login);
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

/// Never hide the broadcaster or channel owner, even if listed manually.
/// Custom bot logins are always hidden; the built-in list is gated by `hide_known_bots`.
pub fn is_user_ignored(
    login: &str,
    ignored: &[String],
    hide_known_bots: bool,
    custom_bots: &[String],
    is_owner: bool,
) -> bool {
    if is_owner || login.is_empty() {
        return false;
    }
    let lower = login.trim().trim_start_matches('@').to_ascii_lowercase();
    if ignored
        .iter()
        .any(|user| user.trim().eq_ignore_ascii_case(&lower))
    {
        return true;
    }
    if custom_bots.iter().any(|bot| bot == &lower) {
        return true;
    }
    hide_known_bots && KNOWN_BOTS.contains(&lower.as_str())
}

pub fn has_highlight(message: &str, enabled: bool, keywords: &[String]) -> bool {
    if !enabled || message.is_empty() {
        return false;
    }
    let lower = message.to_lowercase();
    keywords.iter().any(|kw| {
        let k = kw.trim().to_lowercase();
        !k.is_empty() && lower.contains(&k)
    })
}

/// Parse the IRC `emotes` tag into (start, end_exclusive, id) triples aligned
/// to Unicode scalar (char) indices of the **raw** IRC message text `message`.
///
/// `<start>-<end>` ranges are 0-based inclusive `char` indices in the original
/// raw string, mapped *before* stripping any leading reply `@mention` or
/// invisible anti-duplicate characters (`U+E0000..=U+E007F`, `U+034F`,
/// `U+200B..=U+200D`, `U+FEFF`). Invisible characters embedded inside an emote
/// token are consumed with the emote slice and filtered out during assembly.
pub fn parse_emotes_tag(raw: &str, message: &str) -> Vec<(usize, usize, String)> {
    if raw.is_empty() || message.is_empty() {
        return Vec::new();
    }
    let raw_len = message.chars().count();
    let mut result = Vec::new();
    for block in raw.split('/') {
        let Some((id, positions)) = block.split_once(':') else { continue };
        if !valid_emote_id(id) {
            continue;
        }
        for pos in positions.split(',') {
            if result.len() >= MAX_EMOTES_COUNT {
                break;
            }
            let Some((start_s, end_s)) = pos.split_once('-') else { continue };
            let Ok(start) = start_s.trim().parse::<usize>() else { continue };
            let Ok(end_inclusive) = end_s.trim().parse::<usize>() else { continue };
            if start >= raw_len || end_inclusive < start {
                continue;
            }
            let end = end_inclusive.saturating_add(1).min(raw_len);
            if end <= start {
                continue;
            }
            result.push((start, end, id.to_owned()));
        }
    }
    result.sort_by_key(|item| item.0);
    result
}

/// Char length of a leading `@mention` that duplicates the reply parent user.
///
/// Twitch prepends `@<reply-user> ` to the raw PRIVMSG body of a reply even
/// though the overlay already renders a separate reply quote block. Returns
/// the number of Unicode scalar values occupied by that prefix (including any
/// leading invisible tag chars and the whitespace after the mention), or `None`
/// when the text does not start with a matching `@<login|display-name>`.
pub fn reply_mention_prefix_len(raw: &str, login: &str, display_name: &str) -> Option<usize> {
    let clean_login = login.trim().trim_start_matches('@').to_lowercase();
    let clean_display = display_name.trim().trim_start_matches('@').to_lowercase();
    if clean_login.is_empty() && clean_display.is_empty() {
        return None;
    }
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0usize;
    while i < chars.len() && is_invisible_tag_char(chars[i]) {
        i += 1;
    }
    if i >= chars.len() || chars[i] != '@' {
        return None;
    }
    i += 1;
    let token_start = i;
    while i < chars.len() && !chars[i].is_whitespace() && !is_invisible_tag_char(chars[i]) {
        i += 1;
    }
    if i == token_start {
        return None;
    }
    let token: String = chars[token_start..i].iter().collect::<String>().to_lowercase();
    let matches_login = !clean_login.is_empty() && token == clean_login;
    let matches_display = !clean_display.is_empty() && token == clean_display;
    if !matches_login && !matches_display {
        return None;
    }
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    // Never strip a message down to empty text.
    if i >= chars.len() {
        return None;
    }
    Some(i)
}

pub fn valid_emote_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b':')
}

/// Chat commands: returns (possibly modified message, optional response).
pub fn process_chat_commands(message: &str, russian: bool) -> (String, Option<String>) {
    let lower = message.to_ascii_lowercase();
    let eight_ball_en = [
        "It is certain", "Without a doubt", "Yes definitely", "You may rely on it",
        "Most likely", "Outlook good", "Yes", "Signs point to yes", "Reply hazy, try again",
        "Ask again later", "Better not tell you now", "Cannot predict now",
        "Concentrate and ask again", "Don't count on it", "My reply is no",
        "My sources say no", "Outlook not so good", "Very doubtful",
    ];
    let eight_ball_ru = [
        "\u{411}\u{435}\u{441}\u{441}\u{43F}\u{43E}\u{440}\u{43D}\u{43E}", "\u{411}\u{435}\u{437} \u{441}\u{43E}\u{43C}\u{43D}\u{435}\u{43D}\u{438}\u{439}", "\u{41E}\u{43F}\u{440}\u{435}\u{434}\u{435}\u{43B}\u{451}\u{43D}\u{43D}\u{43E} \u{434}\u{430}", "\u{41C}\u{43E}\u{436}\u{435}\u{448}\u{44C} \u{43F}\u{43E}\u{43B}\u{43E}\u{436}\u{438}\u{442}\u{44C}\u{441}\u{44F} \u{43D}\u{430} \u{44D}\u{442}\u{43E}",
        "\u{421}\u{43A}\u{43E}\u{440}\u{435}\u{435} \u{432}\u{441}\u{435}\u{433}\u{43E}", "\u{425}\u{43E}\u{440}\u{43E}\u{448}\u{438}\u{435} \u{43F}\u{435}\u{440}\u{441}\u{43F}\u{435}\u{43A}\u{442}\u{438}\u{432}\u{44B}", "\u{414}\u{430}", "\u{417}\u{43D}\u{430}\u{43A}\u{438} \u{443}\u{43A}\u{430}\u{437}\u{44B}\u{432}\u{430}\u{44E}\u{442} \u{2014} \u{434}\u{430}",
        "\u{41F}\u{43E}\u{43A}\u{430} \u{43D}\u{435}\u{44F}\u{441}\u{43D}\u{43E}, \u{43F}\u{43E}\u{43F}\u{440}\u{43E}\u{431}\u{443}\u{439} \u{441}\u{43D}\u{43E}\u{432}\u{430}", "\u{421}\u{43F}\u{440}\u{43E}\u{441}\u{438} \u{43F}\u{43E}\u{437}\u{436}\u{435}", "\u{41B}\u{443}\u{447}\u{448}\u{435} \u{43D}\u{435} \u{433}\u{43E}\u{432}\u{43E}\u{440}\u{438}\u{442}\u{44C} \u{441}\u{435}\u{439}\u{447}\u{430}\u{441}",
        "\u{41D}\u{435}\u{432}\u{43E}\u{437}\u{43C}\u{43E}\u{436}\u{43D}\u{43E} \u{43F}\u{440}\u{435}\u{434}\u{441}\u{43A}\u{430}\u{437}\u{430}\u{442}\u{44C}", "\u{421}\u{43A}\u{43E}\u{43D}\u{446}\u{435}\u{43D}\u{442}\u{440}\u{438}\u{440}\u{443}\u{439}\u{441}\u{44F} \u{438} \u{441}\u{43F}\u{440}\u{43E}\u{441}\u{438} \u{441}\u{43D}\u{43E}\u{432}\u{430}",
        "\u{41D}\u{435} \u{440}\u{430}\u{441}\u{441}\u{447}\u{438}\u{442}\u{44B}\u{432}\u{430}\u{439} \u{43D}\u{430} \u{44D}\u{442}\u{43E}", "\u{41C}\u{43E}\u{439} \u{43E}\u{442}\u{432}\u{435}\u{442} \u{2014} \u{43D}\u{435}\u{442}", "\u{41C}\u{43E}\u{438} \u{438}\u{441}\u{442}\u{43E}\u{447}\u{43D}\u{438}\u{43A}\u{438} \u{433}\u{43E}\u{432}\u{43E}\u{440}\u{44F}\u{442} \u{2014} \u{43D}\u{435}\u{442}",
        "\u{41F}\u{435}\u{440}\u{441}\u{43F}\u{435}\u{43A}\u{442}\u{438}\u{432}\u{44B} \u{43D}\u{435} \u{43E}\u{447}\u{435}\u{43D}\u{44C}", "\u{412}\u{435}\u{441}\u{44C}\u{43C}\u{430} \u{441}\u{43E}\u{43C}\u{43D}\u{438}\u{442}\u{435}\u{43B}\u{44C}\u{43D}\u{43E}",
    ];
    if lower.contains("!8ball") {
        let pool = if russian { &eight_ball_ru[..] } else { &eight_ball_en[..] };
        let idx = (pseudo_random_seed() >> 17) as usize % pool.len();
        return (message.to_owned(), Some(format!("[8BALL] {}", pool[idx])));
    }
    if let Some(idx) = lower.find("!roll") {
        let rest = &lower[idx + 5..];
        let digits: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        let max_val = digits.parse::<u64>().unwrap_or(100).min(1_000_000).max(1);
        let value = (pseudo_random_seed() % max_val) + 1;
        return (message.to_owned(), Some(format!("[ROLL] {}/{}", value, max_val)));
    }
    if lower.contains("!coin") || lower.contains("!flip") {
        let heads = (pseudo_random_seed() & 1) == 0;
        let answer = match (russian, heads) {
            (true, true) => "\u{41E}\u{440}\u{451}\u{43B} Heads",
            (true, false) => "\u{420}\u{435}\u{448}\u{43A}\u{430} Tails",
            (false, true) => "Heads Heads",
            (false, false) => "Tails Tails",
        };
        return (message.to_owned(), Some(answer.to_owned()));
    }
    for prefix in ["!choose ", "!rate ", "!hug ", "!love "] {
        if let Some(idx) = lower.find(prefix) {
            let tail = message[idx + prefix.len()..].trim();
            match prefix {
                "!choose " => {
                    let options: Vec<&str> = if tail.to_ascii_lowercase().contains(" or ") {
                        regex_split(tail, r"\s+(=:or|\u{438}\u{43B}\u{438})\s+")
                    } else if tail.contains(',') {
                        tail.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()
                    } else {
                        tail.split_whitespace().collect()
                    };
                    if !options.is_empty() {
                        let idx = (pseudo_random_seed() >> 9) as usize % options.len();
                        return (message.to_owned(), Some(format!("-> {}", options[idx])));
                    }
                }
                "!rate " => {
                    let score = stable_hash(tail) % 101;
                    let filled = (score / 10) as usize;
                    let bar = "\u{2588}".repeat(filled) + &"\u{2591}".repeat(10 - filled);
                    return (message.to_owned(), Some(format!("{}: {}/100 [{}]", tail, score, bar)));
                }
                "!hug " => {
                    let target = tail.trim_start_matches('@').split_whitespace().next().unwrap_or("");
                    let text = if russian {
                        format!("[HUG] \u{43E}\u{431}\u{43D}\u{438}\u{43C}\u{430}\u{435}\u{442} {}!", target)
                    } else {
                        format!("hugs {}!", target)
                    };
                    return (message.to_owned(), Some(text));
                }
                "!love " => {
                    let target = tail.trim_start_matches('@').split_whitespace().next().unwrap_or("");
                    let score = stable_hash(target) % 101;
                    return (message.to_owned(), Some(format!("[LOVE] {}: {}% love", target, score)));
                }
                _ => {}
            }
        }
    }
    (message.to_owned(), None)
}

fn regex_split<'a>(text: &'a str, pattern: &str) -> Vec<&'a str> {
    match Regex::new(pattern) {
        Ok(re) => re.split(text).map(str::trim).filter(|s| !s.is_empty()).collect(),
        Err(_) => text.split_whitespace().collect(),
    }
}

pub fn stable_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.to_ascii_lowercase().hash(&mut hasher);
    hasher.finish()
}

/// Validate a channel name. Returns the normalised name or an error key.
pub fn validate_channel(name: &str) -> Result<String, &'static str> {
    let clean = name.trim().trim_start_matches('#').to_ascii_lowercase();
    if clean.is_empty() {
        return Err("err_empty");
    }
    if clean.len() < 3 {
        return Err("err_short");
    }
    if clean.len() > 25 {
        return Err("err_long");
    }
    if !clean.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("err_chars");
    }
    Ok(clean)
}

/// Human-readable duration for timeout events.
pub fn format_duration(seconds: &str) -> String {
    let value = match seconds.parse::<u64>() {
        Ok(v) => v,
        Err(_) => return seconds.to_owned(),
    };
    if value < 60 {
        format!("{} \u{441}\u{435}\u{43A}", value)
    } else if value < 3600 {
        let m = value / 60;
        let s = value % 60;
        if s == 0 { format!("{} \u{43C}\u{438}\u{43D}", m) } else { format!("{} \u{43C}\u{438}\u{43D} {} \u{441}\u{435}\u{43A}", m, s) }
    } else {
        let h = value / 3600;
        let m = (value % 3600) / 60;
        if m == 0 { format!("{} \u{447}", h) } else { format!("{} \u{447} {} \u{43C}\u{438}\u{43D}", h, m) }
    }
}

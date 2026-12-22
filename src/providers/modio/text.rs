//! mod.io returns names HTML-escaped (`Cooldown &amp; Buff Timers`); decode them for display.

/// Decode the HTML entities mod.io emits: the five named XML entities plus numeric
/// (`&#39;`, `&#x27;`) ones. Anything unrecognised is left untouched.
pub(super) fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        // Entities are short; only look a few bytes ahead for the `;`.
        let decoded = rest
            .char_indices()
            .take(12)
            .find(|&(_, c)| c == ';')
            .and_then(|(end, _)| decode_one(&rest[1..end]).map(|c| (c, end + 1)));
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_one(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let digits = entity.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode_html_entities as d;

    #[test]
    fn decodes_common_entities() {
        assert_eq!(
            d("Cooldown &amp; Buff Timers HUD"),
            "Cooldown & Buff Timers HUD"
        );
        assert_eq!(
            d("&lt;b&gt; &quot;x&quot; &#39;y&#39; &#x27;z&#x27;"),
            "<b> \"x\" 'y' 'z'"
        );
    }

    #[test]
    fn leaves_other_text_alone() {
        assert_eq!(d("Plain"), "Plain");
        assert_eq!(d("A & B"), "A & B");
        assert_eq!(d("&bogus; &amp"), "&bogus; &amp");
        assert_eq!(d("护盾 &amp; HUD"), "护盾 & HUD");
    }

    #[test]
    fn does_not_double_decode() {
        assert_eq!(d("&amp;amp;"), "&amp;");
    }
}

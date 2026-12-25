//! How typed text finds names. Case and accents make no difference, so `resume`
//! finds `Résumé`, however the accents are stored.

/// Text to compare names by.
pub fn loose(text: &str) -> String {
    #[cfg(target_os = "macos")]
    if !text.is_ascii() {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::NSString;
        return autoreleasepool(|_| {
            let text = NSString::from_str(text).decomposedStringWithCanonicalMapping();
            let text = text.to_string();
            let letters = text
                .chars()
                .filter(|c| !('\u{300}'..='\u{36f}').contains(c));
            letters.collect::<String>().to_lowercase()
        });
    }
    text.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::loose;

    #[test]
    fn case_and_accents_make_no_difference() {
        for (typed, name) in [
            ("RESUME", "Résumé"),
            ("cafe", "Cafe\u{301}"),
            ("отчет", "Отчёт"),
            ("が", "か\u{3099}"),
            ("東京", "東京"),
        ] {
            assert_eq!(loose(typed), loose(name), "{name}");
        }
        // A voicing mark makes another letter in Japanese.
        assert_ne!(loose("か"), loose("が"));
    }
}

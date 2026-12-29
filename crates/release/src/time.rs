//! Metadata expiry times: UTC, whole seconds, always `YYYY-MM-DDTHH:MM:SSZ`.
//!
//! In that one fixed-width form, text order is time order, so an expiry needs no date parser.

/// Whether `s` has exactly the form `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn is_utc(s: &str) -> bool {
    s.len() == 20
        && s.bytes().zip(b"dddd-dd-ddTdd:dd:ddZ").all(|(c, &p)| {
            if p == b'd' {
                c.is_ascii_digit()
            } else {
                c == p
            }
        })
}

/// Format a Unix time as `YYYY-MM-DDTHH:MM:SSZ`.
///
/// ```
/// assert_eq!(hearth_release::utc(1_798_416_000), "2026-12-28T00:00:00Z");
/// ```
#[must_use]
pub fn utc(unix_seconds: u64) -> String {
    let (days, rest) = (unix_seconds / 86_400, unix_seconds % 86_400);
    // Days to a Gregorian date, counting years from 1 March so that the leap day falls last.
    let z = days + 719_468;
    let (era, day_of_era) = (z / 146_097, z % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_instants() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(951_868_800), "2000-03-01T00:00:00Z");
        assert_eq!(utc(1_704_067_199), "2023-12-31T23:59:59Z");
        assert_eq!(utc(4_107_542_400), "2100-03-01T00:00:00Z"); // 2100 is not a leap year
    }

    #[test]
    fn only_the_fixed_form_is_a_time() {
        assert!(is_utc(&utc(1_000_000_000)));
        for bad in [
            "",
            "2026-12-28",
            "2026-12-28T00:00:00",
            "2026-12-28T00:00:00+0",
            "2026-12-28t00:00:00Z",
            "99999-1-01T00:00:00Z",
        ] {
            assert!(!is_utc(bad), "{bad}");
        }
    }
}

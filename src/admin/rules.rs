// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks of the values that the admin commands read from the server: a
//! time, a client ID, and an operator name.

use anyhow::{Result, bail};

use crate::remote;

/// Longest client ID, as the issuer allows it.
const MAX_CLIENT_ID_LEN: usize = 100;

/// Longest operator name and longest flag.
const MAX_NAME_LEN: usize = 32;

/// Fails for a time that is not `YYYY-MM-DDTHH:MM:SS+HH:MM`, or `-HH:MM`.
pub fn check_time(value: &str, what: &str) -> Result<()> {
    if instant(value).is_none() {
        bail!(
            "the server sent {what} as {:?}, which is not a time such as \
             2026-09-29T21:00:00+02:00",
            remote::printable(value)
        );
    }
    Ok(())
}

/// Seconds since the Unix epoch at the instant that `value` names, or `None`
/// when `value` does not have the shape the server sends.
///
/// Only the order of two times uses this. The offset comes from the value
/// itself, so no time-zone rule takes part.
pub(super) fn instant(value: &str) -> Option<i64> {
    let b = value.as_bytes();
    let shape = b.len() == 25
        && [4, 7].iter().all(|&i| b[i] == b'-')
        && b[10] == b'T'
        && [13, 16, 22].iter().all(|&i| b[i] == b':')
        && matches!(b[19], b'+' | b'-')
        && [
            0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 23, 24,
        ]
        .iter()
        .all(|&i| b[i].is_ascii_digit());
    if !shape {
        return None;
    }
    let number = |from: usize, to: usize| -> i64 {
        b[from..to]
            .iter()
            .fold(0, |sum, digit| sum * 10 + i64::from(digit - b'0'))
    };
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let (hour, minute, second) = (number(11, 13), number(14, 16), number(17, 19));
    let (offset_hour, offset_minute) = (number(20, 22), number(23, 25));
    let ranges = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 60
        && offset_hour <= 23
        && offset_minute <= 59;
    if !ranges {
        return None;
    }
    let sign = if b[19] == b'+' { 1 } else { -1 };
    let offset = sign * (offset_hour * 3600 + offset_minute * 60);
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Days from 1970-01-01 to the date, in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The issuer's rule for a client ID: 3 to 100 characters of lowercase ASCII
/// letters, digits, `.`, `_`, and `-`. The ID becomes a path segment.
pub fn check_client_id(value: &str) -> Result<()> {
    let ok = (3..=MAX_CLIENT_ID_LEN).contains(&value.len())
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
    if !ok {
        bail!(
            "the client ID {:?} is not 3 to {MAX_CLIENT_ID_LEN} characters of lowercase letters, \
             digits, '.', '_', and '-'",
            remote::printable(value)
        );
    }
    Ok(())
}

/// The operator rule: 1 to 32 lowercase ASCII letters, digits, and `-`,
/// starting with a letter or a digit.
pub fn check_operator(value: &str) -> Result<()> {
    if !is_slug(value) {
        bail!(
            "the operator {:?} is not 1 to {MAX_NAME_LEN} lowercase letters, digits, and '-'",
            remote::printable(value)
        );
    }
    Ok(())
}

pub(super) fn is_slug(value: &str) -> bool {
    let mut chars = value.chars();
    value.len() <= MAX_NAME_LEN
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_as_the_instant_its_offset_names() {
        assert_eq!(instant("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(instant("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(instant("2000-03-01T00:00:00+00:00"), Some(951_868_800));
        // The repeated hour of the autumn change in Rome.
        let summer = instant("2026-10-25T02:30:00+02:00").unwrap();
        let winter = instant("2026-10-25T02:10:00+01:00").unwrap();
        assert!(summer < winter, "02:30 summer time comes first");
        for bad in [
            "2026-09-29 21:00:00+02:00",
            "2026-09-29T21:00:00Z",
            "2026-13-29T21:00:00+02:00",
            "2026-09-29T24:00:00+02:00",
            "2026-09-29T21:00:00+02",
            "",
        ] {
            assert_eq!(instant(bad), None, "{bad}");
        }
    }
}

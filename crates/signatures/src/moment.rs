//! The moment of a signature, as each cloud writes it.

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A moment, in seconds, as AWS writes it: `20150830T123600Z`.
pub fn stamp(seconds: i64) -> String {
    let (days, left) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // The days since the first of March of the year 0, so that the leap day is the last one.
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = match month < 10 {
        true => (month + 3, 0),
        false => (month - 9, 1),
    };
    let year = year + era * 400 + next;
    let (hour, minute, second) = (left / 3600, left / 60 % 60, left % 60);
    format!("{year:04}{month:02}{date:02}T{hour:02}{minute:02}{second:02}Z")
}

/// A moment, in seconds, as the web writes it: `Sun, 06 Nov 1994 08:49:37 GMT`.
pub fn date(seconds: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let day = DAYS[seconds.div_euclid(86_400).rem_euclid(7) as usize];
    let whole = stamp(seconds);
    let part = |from: usize, size: usize| &whole[from..from + size];
    let month = part(4, 2).parse::<usize>().unwrap_or(1) - 1;
    format!(
        "{day}, {} {} {} {}:{}:{} GMT",
        part(6, 2),
        MONTHS[month],
        part(0, 4),
        part(9, 2),
        part(11, 2),
        part(13, 2)
    )
}

/// The moment that is written as the web does.
pub fn read(written: &str) -> Option<i64> {
    let parts: Vec<_> = written.split([' ', ':']).collect();
    let [_, day, month, year, hour, minute, second, "GMT"] = parts[..] else {
        return None;
    };
    let number = |text: &str| text.parse::<u16>().ok().map(i64::from);
    let month = MONTHS.iter().position(|known| *known == month)? as i64;
    // As above, the year begins in March.
    let (year, month) = match month < 2 {
        true => (number(year)? - 1, month + 10),
        false => (number(year)?, month - 2),
    };
    let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = 365 * year + leaps + (153 * month + 2) / 5 + number(day)? - 1 - 719_468;
    Some(((days * 24 + number(hour)?) * 60 + number(minute)?) * 60 + number(second)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_written_without_marks() {
        assert_eq!(stamp(0), "19700101T000000Z");
        assert_eq!(stamp(951_782_400), "20000229T000000Z");
        assert_eq!(stamp(1_440_938_160), "20150830T123600Z");
        assert_eq!(stamp(4_102_444_799), "20991231T235959Z");
    }

    #[test]
    fn moments_are_written_as_the_web_does() {
        assert_eq!(date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(date(1_798_203_757), "Fri, 25 Dec 2026 13:02:37 GMT");
    }

    #[test]
    fn what_the_web_writes_is_understood() {
        for seconds in [0, 784_111_777, 951_782_400, 1_798_203_757, 4_102_444_799] {
            assert_eq!(read(&date(seconds)), Some(seconds));
        }
        for written in [
            "",
            "Sun, 06 Nov 1994",
            "Sun, 06 Nov 1994 08:49:37 +01",
            "Sun, x Nov 1994 1:2:3 GMT",
        ] {
            assert_eq!(read(written), None, "{written}");
        }
    }
}

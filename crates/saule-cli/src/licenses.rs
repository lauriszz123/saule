//! The licenses `saule init` writes into a new project (#81), by SPDX id:
//! two permissive ones, one with a patent grant, and a file-level
//! copyleft. A library published with no license cannot legally be used,
//! so `saule init --lib` asks for one, MIT unless told otherwise.

use std::io::{self, BufRead, IsTerminal, Write};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum License {
    Mit,
    Apache2,
    Bsd3,
    Mpl2,
}

/// What `--license` and the question accept, in the order they are offered.
pub(crate) const CHOICES: &str = "MIT, Apache-2.0, BSD-3-Clause, MPL-2.0, none";

impl License {
    const ALL: [License; 4] = [License::Mit, License::Apache2, License::Bsd3, License::Mpl2];

    /// The SPDX id, as written in `saule.config`'s `license:`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            License::Mit => "MIT",
            License::Apache2 => "Apache-2.0",
            License::Bsd3 => "BSD-3-Clause",
            License::Mpl2 => "MPL-2.0",
        }
    }

    /// `text` as an SPDX id, in any case; `none` is `Ok(None)`.
    pub(crate) fn parse(text: &str) -> Result<Option<License>, String> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        License::ALL
            .into_iter()
            .find(|l| l.id().eq_ignore_ascii_case(text))
            .map(Some)
            .ok_or_else(|| format!("unknown license `{text}`; choose one of {CHOICES}"))
    }

    /// The `LICENSE` file. MIT and BSD name the year and who holds the
    /// copyright; Apache and MPL are the same text for everyone.
    pub(crate) fn text(self, year: i64, holder: &str) -> String {
        let fill = |template: &str| {
            template
                .replace("[year]", &year.to_string())
                .replace("[fullname]", holder)
        };
        match self {
            License::Mit => fill(include_str!("licenses/MIT.txt")),
            License::Bsd3 => fill(include_str!("licenses/BSD-3-Clause.txt")),
            License::Apache2 => include_str!("licenses/Apache-2.0.txt").to_string(),
            License::Mpl2 => include_str!("licenses/MPL-2.0.txt").to_string(),
        }
    }
}

/// The license for a new project: `given` (`--license`) when there is one,
/// else, for a library, asked for on a terminal, MIT where nobody can be
/// asked (input from a pipe or closed), and none for an app.
pub(crate) fn choose(given: Option<&str>, lib: bool) -> Result<Option<License>, String> {
    if let Some(given) = given {
        return License::parse(given);
    }
    if !lib {
        return Ok(None);
    }
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return Ok(Some(License::Mit));
    }
    ask(&mut stdin.lock(), &mut io::stdout())
}

/// Ask on `output` until `input` names a license; an empty answer, or the
/// end of the input, is MIT.
fn ask(input: &mut impl BufRead, output: &mut impl Write) -> Result<Option<License>, String> {
    loop {
        let _ = write!(output, "License ({CHOICES}) [MIT]: ");
        let _ = output.flush();
        let mut line = String::new();
        let read = input.read_line(&mut line).map_err(|e| e.to_string())?;
        if read == 0 || line.trim().is_empty() {
            return Ok(Some(License::Mit));
        }
        match License::parse(&line) {
            Ok(choice) => return Ok(choice),
            Err(why) => {
                let _ = writeln!(output, "{why}");
            }
        }
    }
}

/// Who holds the copyright: git's `user.name`, else the project's authors.
pub(crate) fn holder(project: &str) -> String {
    Command::new("git")
        .args(["config", "user.name"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("The {project} authors"))
}

/// This year, in UTC.
pub(crate) fn this_year() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    year_of(seconds)
}

/// The UTC year `seconds` after 1970 began (days to a civil date, as in
/// Howard Hinnant's `civil_from_days`).
fn year_of(seconds: u64) -> i64 {
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let year = yoe + era * 400;
    if mp >= 10 { year + 1 } else { year }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_read_in_any_case_and_none_is_none() {
        assert_eq!(License::parse("mit"), Ok(Some(License::Mit)));
        assert_eq!(License::parse("apache-2.0"), Ok(Some(License::Apache2)));
        assert_eq!(License::parse(" BSD-3-Clause\n"), Ok(Some(License::Bsd3)));
        assert_eq!(License::parse("MPL-2.0"), Ok(Some(License::Mpl2)));
        assert_eq!(License::parse("None"), Ok(None));
        let err = License::parse("GPL-3.0").unwrap_err();
        assert!(err.contains("GPL-3.0") && err.contains(CHOICES), "{err}");
    }

    #[test]
    fn mit_and_bsd_name_the_year_and_the_holder() {
        for license in [License::Mit, License::Bsd3] {
            let text = license.text(2026, "Ada Lovelace");
            assert!(text.contains("Copyright (c) 2026"), "{text}");
            assert!(text.contains("Ada Lovelace"), "{text}");
            assert!(!text.contains('['), "a placeholder is left: {text}");
        }
        assert!(License::Apache2.text(2026, "x").contains("Apache License"));
        assert!(
            License::Mpl2
                .text(2026, "x")
                .contains("Mozilla Public License Version 2.0")
        );
    }

    #[test]
    fn the_question_takes_an_answer_retries_a_wrong_one_and_defaults_to_mit() {
        let mut out = Vec::new();
        let got = ask(&mut "gpl\nmpl-2.0\n".as_bytes(), &mut out).unwrap();
        assert_eq!(got, Some(License::Mpl2));
        let said = String::from_utf8(out).unwrap();
        assert_eq!(said.matches("License (").count(), 2, "{said}");
        assert!(said.contains("unknown license `gpl`"), "{said}");

        assert_eq!(
            ask(&mut "\n".as_bytes(), &mut Vec::new()),
            Ok(Some(License::Mit))
        );
        assert_eq!(
            ask(&mut "".as_bytes(), &mut Vec::new()),
            Ok(Some(License::Mit))
        );
        assert_eq!(ask(&mut "none\n".as_bytes(), &mut Vec::new()), Ok(None));
    }

    #[test]
    fn the_year_turns_at_midnight_utc_on_new_year() {
        assert_eq!(year_of(0), 1970);
        assert_eq!(year_of(1_704_067_199), 2023);
        assert_eq!(year_of(1_704_067_200), 2024);
        assert_eq!(year_of(1_798_761_600), 2027);
        assert_eq!(year_of(1_798_761_599), 2026);
    }
}

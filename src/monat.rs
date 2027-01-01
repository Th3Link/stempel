//! Zeiträume: „januar“, „jan“, „1“, „2027-01“, „januar 2026“.

use anyhow::{bail, Result};
use jiff::civil::{date, Date};
use jiff::ToSpan;

const NAMEN: [&str; 12] = [
    "januar", "februar", "maerz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november", "dezember",
];

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Bereich {
    pub von: Option<Date>,
    pub bis: Option<Date>,
    pub ist_monat: bool,
}

impl Bereich {
    pub fn passt(&self, d: Date) -> bool {
        self.von.is_none_or(|v| d >= v) && self.bis.is_none_or(|b| d <= b)
    }

    pub fn monat(erster: Date) -> Self {
        Self { von: Some(erster.first_of_month()), bis: Some(erster.last_of_month()), ist_monat: true }
    }

    pub fn vormonat(heute: Date) -> Result<Self> {
        Ok(Self::monat(heute.first_of_month().checked_sub(1.day())?))
    }

    /// Ohne Jahr ist der letzte solche Monat gemeint: „Dezember“ im Januar 2027 heißt Dezember 2026.
    pub fn lesen(text: &str, heute: Date) -> Result<Self> {
        let klein = text.trim().to_lowercase().replace('ä', "ae");
        let teile: Vec<&str> = klein.split_whitespace().collect();
        let fehler = || anyhow::anyhow!("„{text}“ ist kein Monat (Beispiele: januar, 1, 2027-01, januar 2026)");
        let (monat, jahr) = match teile[..] {
            [m] => match m.split_once('-') {
                Some((j, m)) => (m, Some(j)),
                None => (m, None),
            },
            [m, j] => (m, Some(j)),
            _ => return Err(fehler()),
        };
        let monat: i8 = match monat.parse() {
            Ok(n) if (1..=12).contains(&n) => n,
            Ok(_) => return Err(fehler()),
            Err(_) if monat == "mrz" => 3,
            Err(_) => match NAMEN.iter().position(|n| monat.len() >= 3 && n.starts_with(monat)) {
                Some(i) => i as i8 + 1,
                None => return Err(fehler()),
            },
        };
        let jahr: i16 = match jahr {
            Some(j) => j.parse().ok().filter(|j| (2000..=2999).contains(j)).ok_or_else(fehler)?,
            None if monat > heute.month() => heute.year() - 1,
            None => heute.year(),
        };
        let erster = date(jahr, monat, 1);
        if erster > heute {
            bail!("{} hat noch nicht angefangen", erster.strftime("%m/%Y"));
        }
        Ok(Self::monat(erster))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monate() {
        let heute = date(2027, 2, 10);
        for (s, j, m, letzter) in [
            ("Januar", 2027, 1, 31),
            ("feb", 2027, 2, 28),
            ("März", 2026, 3, 31),
            ("mrz", 2026, 3, 31),
            ("12", 2026, 12, 31),
            ("2024-02", 2024, 2, 29),
            ("juni 2025", 2025, 6, 30),
        ] {
            let b = Bereich::lesen(s, heute).unwrap();
            assert_eq!((b.von, b.bis), (Some(date(j, m, 1)), Some(date(j, m, letzter))), "{s}");
        }
        for s in ["", "13", "0", "ja", "foo", "2027-03", "januar februar", "1 2 3"] {
            assert!(Bereich::lesen(s, heute).is_err(), "{s}");
        }
        assert_eq!(Bereich::vormonat(date(2027, 1, 5)).unwrap().von, Some(date(2026, 12, 1)));
    }
}

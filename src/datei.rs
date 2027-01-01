//! Das Dateiformat: `schluessel: wert`-Kopf, dann ab `[zeiten]` eine Zeile je Eintrag.
//! Geändert werden immer nur einzelne Zeilen, damit Kommentare und Handarbeit erhalten bleiben.

use anyhow::{bail, Context, Result};
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::ToSpan;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Eintrag {
    pub start: DateTime,
    pub ende: Option<DateTime>,
    pub aufgabe: String,
    /// Nummer der Rechnung, auf der der Eintrag steht.
    pub rechnung: Option<String>,
}

impl Eintrag {
    pub fn minuten(&self, jetzt: DateTime) -> Result<i64> {
        minuten(self.start, self.ende.unwrap_or(jetzt))
    }

    fn zeile(&self) -> String {
        let ende = self.ende.map_or("     ".into(), |e| e.strftime("%H:%M").to_string());
        let mut z = format!("{} - {ende}  {}", self.start.strftime("%Y-%m-%d %H:%M"), self.aufgabe);
        if let Some(r) = &self.rechnung {
            z += &format!("  [{r}]");
        }
        z
    }

    pub fn lesen(zeile: &str) -> Result<Self> {
        let (datum, rest) = zeile.trim().split_once(' ').context("Datum oder Uhrzeit fehlt")?;
        let datum: Date = datum.parse().context("Datum muss JJJJ-MM-TT sein")?;
        let (start, rest) = rest.split_once('-').context("„-“ zwischen Start und Ende fehlt")?;
        let start = datum.to_datetime(uhrzeit(start)?);
        let rest = rest.trim();
        let (erstes, danach) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let (ende, text) = match uhrzeit(erstes) {
            Ok(t) => {
                // Ende vor Start heißt: über Mitternacht gearbeitet.
                let mut ende = datum.to_datetime(t);
                if ende < start {
                    ende = ende.checked_add(1.day())?;
                }
                (Some(ende), danach.trim())
            }
            // „25:00“ darf nicht still als laufender Eintrag durchgehen.
            Err(e) if erstes.starts_with(|c: char| c.is_ascii_digit()) && erstes.contains(':') => return Err(e),
            Err(_) => (None, rest),
        };
        let (aufgabe, rechnung) = match text.strip_suffix(']').and_then(|t| t.rsplit_once('[')) {
            Some((a, r)) => (a.trim(), Some(r.to_string())),
            None => (text, None),
        };
        if aufgabe.is_empty() {
            bail!("Aufgabe fehlt");
        }
        Ok(Self { start, ende, aufgabe: aufgabe.into(), rechnung })
    }
}

/// Echte Minuten in der lokalen Zeitzone, also auch über die Zeitumstellung hinweg richtig.
fn minuten(von: DateTime, bis: DateTime) -> Result<i64> {
    let tz = TimeZone::system();
    let sek = |t: DateTime| -> Result<i64> { Ok(t.to_zoned_datetime(tz.clone())?.timestamp().as_second()) };
    Ok((sek(bis)? - sek(von)?) / 60)
}

pub fn uhrzeit(s: &str) -> Result<Time> {
    let (h, m) = s.trim().split_once(':').with_context(|| format!("„{s}“ ist keine Uhrzeit (HH:MM)"))?;
    Time::new(h.parse()?, m.parse()?, 0, 0).with_context(|| format!("„{s}“ ist keine Uhrzeit (HH:MM)"))
}

/// Wert zu `schluessel: wert` im angegebenen Abschnitt („“ = Dateianfang).
pub fn wert(zeilen: &[String], abschnitt: &str, schluessel: &str) -> Option<String> {
    let mut aktuell = String::new();
    for z in zeilen {
        let z = z.trim();
        if z.starts_with('[') && z.ends_with(']') {
            aktuell = z[1..z.len() - 1].to_string();
        } else if aktuell == abschnitt && !z.starts_with('#') {
            if let Some((k, v)) = z.split_once(':') {
                if k.trim() == schluessel && !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

pub struct Projekt {
    pub pfad: PathBuf,
    pub zeilen: Vec<String>,
    /// Zeilennummer und Eintrag, in Dateireihenfolge.
    pub eintraege: Vec<(usize, Eintrag)>,
}

impl Projekt {
    pub fn laden(pfad: &Path) -> Result<Self> {
        let text = fs::read_to_string(pfad).with_context(|| format!("{} nicht lesbar", pfad.display()))?;
        let zeilen: Vec<String> = text.lines().map(String::from).collect();
        let anfang = zeilen
            .iter()
            .position(|z| z.trim() == "[zeiten]")
            .with_context(|| format!("{}: Abschnitt [zeiten] fehlt", pfad.display()))?;
        let mut eintraege = Vec::new();
        for (i, z) in zeilen.iter().enumerate().skip(anfang + 1) {
            if z.trim().is_empty() || z.trim().starts_with('#') {
                continue;
            }
            let e = Eintrag::lesen(z).with_context(|| format!("{}:{}: „{z}“", pfad.display(), i + 1))?;
            eintraege.push((i, e));
        }
        if eintraege.iter().filter(|(_, e)| e.ende.is_none()).count() > 1 {
            bail!("{}: mehr als ein Eintrag ohne Ende", pfad.display());
        }
        Ok(Self { pfad: pfad.into(), zeilen, eintraege })
    }

    pub fn name(&self) -> String {
        self.pfad.file_stem().unwrap_or_default().to_string_lossy().into()
    }

    pub fn laufend(&self) -> Option<&Eintrag> {
        self.eintraege.iter().map(|(_, e)| e).find(|e| e.ende.is_none())
    }

    pub fn starten(&mut self, aufgabe: &str, um: DateTime) -> Result<()> {
        // Eckige Klammern am Zeilenende sind für die Rechnungsnummer reserviert.
        let aufgabe = aufgabe.split_whitespace().collect::<Vec<_>>().join(" ").replace('[', "(").replace(']', ")");
        if aufgabe.is_empty() {
            bail!("Aufgabe fehlt");
        }
        if aufgabe.starts_with(|c: char| c.is_ascii_digit()) && aufgabe.split(' ').next().unwrap_or("").contains(':') {
            bail!("Die Aufgabe darf nicht mit einer Uhrzeit anfangen. Startzeit angeben: --um HH:MM");
        }
        if self.laufend().is_some() {
            self.stoppen(um)?;
        }
        if let Some(ende) = self.eintraege.iter().filter_map(|(_, e)| e.ende).max().filter(|e| *e > um) {
            bail!("Überschneidung: Der letzte Eintrag endet erst um {}", ende.strftime("%d.%m. %H:%M"));
        }
        let e = Eintrag { start: um, ende: None, aufgabe, rechnung: None };
        self.zeilen.push(e.zeile());
        self.eintraege.push((self.zeilen.len() - 1, e));
        Ok(())
    }

    pub fn stoppen(&mut self, um: DateTime) -> Result<Eintrag> {
        let Some((i, e)) = self.eintraege.iter_mut().find(|(_, e)| e.ende.is_none()) else {
            bail!("Es läuft gerade nichts");
        };
        if um < e.start {
            bail!("„{}“ hat erst um {} angefangen", e.aufgabe, e.start.strftime("%d.%m. %H:%M"));
        }
        // Das Format speichert nur die Uhrzeit des Endes.
        if e.start.checked_add(1.day())? <= um {
            bail!(
                "„{}“ läuft seit {}, also über 24 Stunden. Trag das Ende mit „stempel edit“ ein.",
                e.aufgabe,
                e.start.strftime("%d.%m. %H:%M")
            );
        }
        e.ende = Some(um);
        self.zeilen[*i] = e.zeile();
        Ok(e.clone())
    }

    pub fn abrechnen(&mut self, indizes: &[usize], nummer: &str) {
        for (i, e) in self.eintraege.iter_mut().filter(|(i, _)| indizes.contains(i)) {
            e.rechnung = Some(nummer.into());
            self.zeilen[*i] = e.zeile();
        }
    }

    pub fn speichern(&self) -> Result<()> {
        schreiben(&self.pfad, (self.zeilen.join("\n") + "\n").as_bytes())
    }
}

/// Erst daneben schreiben, dann umbenennen: Ein Absturz lässt nie eine halbe Datei zurück.
pub fn schreiben(pfad: &Path, daten: &[u8]) -> Result<()> {
    let tmp = pfad.with_extension("tmp");
    fs::write(&tmp, daten).with_context(|| format!("{} nicht schreibbar", tmp.display()))?;
    fs::rename(&tmp, pfad).with_context(|| format!("{} nicht schreibbar", pfad.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projekt(zeiten: &str) -> Projekt {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pfad = std::env::temp_dir().join(format!("stempel-{}-{n}.zeit", std::process::id()));
        fs::write(&pfad, format!("stundensatz: 90\n# Notiz\n[zeiten]\n{zeiten}")).unwrap();
        let p = Projekt::laden(&pfad);
        fs::remove_file(&pfad).unwrap();
        p.unwrap()
    }
    fn t(s: &str) -> DateTime {
        s.parse().unwrap()
    }

    #[test]
    fn zeilen_bleiben_beim_lesen_und_schreiben_gleich() {
        for z in [
            "2027-01-04 09:00 - 10:30  Startseite",
            "2027-01-04 09:00 -        API bauen",
            "2027-01-04 09:00 - 10:30  API - Teil 2: Login  [RE-1]",
        ] {
            assert_eq!(Eintrag::lesen(z).unwrap().zeile(), z);
        }
    }

    #[test]
    fn mitternacht_und_null_minuten() {
        let e = Eintrag::lesen("2027-01-04 23:00 - 01:30  Deploy").unwrap();
        assert_eq!(e.minuten(e.start).unwrap(), 150);
        let e = Eintrag::lesen("2027-01-04 09:00 - 09:00  kurz").unwrap();
        assert_eq!(e.minuten(e.start).unwrap(), 0);
    }

    #[test]
    fn kaputte_zeilen_sind_fehler() {
        for z in ["2027-01-04 09:00 - 25:00  x", "2027-13-04 09:00 - 10:00  x", "2027-01-04 09:00 - 10:00", "quatsch"] {
            assert!(Eintrag::lesen(z).is_err(), "{z}");
        }
    }

    #[test]
    fn pause_rueckwirkend_und_wechsel() {
        let mut p = projekt("2027-01-04 09:00 -        A\n");
        assert!(p.stoppen(t("2027-01-04T08:59")).is_err());
        p.starten("B [x]", t("2027-01-04T10:00")).unwrap();
        assert_eq!(p.eintraege[0].1.ende, Some(t("2027-01-04T10:00")));
        assert_eq!(p.laufend().unwrap().aufgabe, "B (x)");
        p.stoppen(t("2027-01-04T11:00")).unwrap();
        assert!(p.stoppen(t("2027-01-04T11:00")).is_err());
        assert!(p.starten("C", t("2027-01-04T10:30")).is_err());
        assert_eq!(p.zeilen[1], "# Notiz");
    }

    #[test]
    fn vergessener_timer_wird_nicht_still_gekuerzt() {
        let mut p = projekt("2027-01-04 09:00 -        A\n");
        assert!(p.stoppen(t("2027-01-05T09:30")).is_err());
    }
}

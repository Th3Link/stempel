mod datei;
mod konfig;
mod mcp;
mod monat;
mod pdf;
mod rechnung;
mod tui;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use datei::Projekt;
use jiff::civil::{Date, DateTime};
use jiff::{ToSpan, ZonedDateTime};
use konfig::Konfig;
use monat::Bereich;
use rechnung::{komma, Profil, Rechnung};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

/// Zeiterfassung im Terminal: eine Textdatei pro Projekt, Rechnung als ZUGFeRD und XML.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Anderes Projekt als das aktive verwenden
    #[arg(short, long, global = true)]
    projekt: Option<String>,
    #[command(subcommand)]
    befehl: Option<Befehl>,
}

#[derive(Subcommand)]
enum Befehl {
    /// Projekt anlegen und aktivieren
    Neu { name: String },
    /// Projekte auflisten oder das aktive wechseln
    Projekt { name: Option<String> },
    /// Aufgabe starten; eine laufende wird dabei beendet
    Start {
        #[arg(required = true)]
        aufgabe: Vec<String>,
        #[command(flatten)]
        wann: Wann,
    },
    /// Laufende Aufgabe anhalten
    #[command(visible_alias = "stop")]
    Pause {
        #[command(flatten)]
        wann: Wann,
    },
    /// Letzte Aufgabe fortsetzen
    Weiter {
        #[command(flatten)]
        wann: Wann,
    },
    /// Was läuft gerade? (auch ohne Befehl)
    Status,
    /// Einträge und Summen anzeigen
    Liste {
        #[command(flatten)]
        zeitraum: Zeitraum,
    },
    /// Projektdatei im Editor öffnen (Kunde, Stundensatz, Zeiten)
    Edit,
    /// stempel.toml im Editor öffnen (Absender, Rechnungskopf, Nummern)
    Config,
    /// Einen Monat abrechnen: ZUGFeRD-PDF und XRechnung-XML. Ohne Angabe der Vormonat.
    Rechnung {
        #[command(flatten)]
        zeitraum: Zeitraum,
        /// Eigene Rechnungsnummer statt der automatischen
        #[arg(long)]
        nummer: Option<String>,
    },
    /// Kleine Oberfläche im Terminal
    Tui,
    /// MCP-Server über stdio, damit eine KI stempel bedienen kann
    Mcp,
}

#[derive(Args)]
struct Wann {
    /// Vor so langer Zeit, z. B. 15m, 1h oder 1h30m
    #[arg(long, value_name = "DAUER", conflicts_with = "um")]
    vor: Option<String>,
    /// Heute um diese Uhrzeit, z. B. 14:30
    #[arg(long, value_name = "HH:MM")]
    um: Option<String>,
}

#[derive(Args)]
struct Zeitraum {
    /// Monat, z. B. januar, 1, 2027-01 oder „januar 2026“
    #[arg(conflicts_with_all = ["von", "bis"])]
    monat: Vec<String>,
    /// Statt Monat: erster Tag, JJJJ-MM-TT
    #[arg(long)]
    von: Option<Date>,
    /// Statt Monat: letzter Tag, JJJJ-MM-TT
    #[arg(long)]
    bis: Option<Date>,
}

impl Zeitraum {
    /// `None`, wenn nichts angegeben ist.
    fn bereich(&self, heute: Date) -> Result<Option<Bereich>> {
        if !self.monat.is_empty() {
            return Bereich::lesen(&self.monat.join(" "), heute).map(Some);
        }
        let (von, bis) = (self.von, self.bis);
        Ok((von.is_some() || bis.is_some()).then_some(Bereich { von, bis, ist_monat: false }))
    }
}

impl Wann {
    fn zeitpunkt(&self, jetzt: DateTime) -> Result<DateTime> {
        if let Some(v) = &self.vor {
            return Ok(jetzt.checked_sub(dauer(v)?.minutes())?);
        }
        let Some(u) = &self.um else { return Ok(jetzt) };
        let t = jetzt.date().to_datetime(datei::uhrzeit(u)?);
        if t > jetzt {
            bail!("{u} Uhr liegt in der Zukunft");
        }
        Ok(t)
    }
}

/// „15“, „15m“, „1h“, „1h30“ oder „1h30m“ in Minuten.
fn dauer(s: &str) -> Result<i64> {
    let fehler = || format!("„{s}“ ist keine Dauer (Beispiele: 15m, 1h, 1h30m)");
    let (h, m) = s.split_once('h').unwrap_or(("0", s));
    let m = m.strip_suffix('m').unwrap_or(m);
    let m = if m.is_empty() && s.ends_with('h') { "0" } else { m };
    let (h, m): (u16, u16) = (h.parse().with_context(fehler)?, m.parse().with_context(fehler)?);
    Ok(h as i64 * 60 + m as i64)
}

fn hm(minuten: i64) -> String {
    format!("{}:{:02} h", minuten / 60, minuten % 60)
}

fn volle_minute(t: DateTime) -> DateTime {
    t.with().second(0).subsec_nanosecond(0).build().expect("Sekunde 0 gibt es immer")
}

/// Lokale Zeit, auf die Minute abgeschnitten wie in den Dateien.
fn jetzt() -> DateTime {
    volle_minute(ZonedDateTime::now().datetime())
}

struct Ordner(PathBuf);

impl Ordner {
    fn finden() -> Result<Self> {
        let pfad = match std::env::var_os("STEMPEL_DIR") {
            Some(d) => PathBuf::from(d),
            None => std::env::home_dir().context("Kein Home-Verzeichnis gefunden")?.join("stempel"),
        };
        Ok(Self(pfad))
    }
    fn konfig(&self) -> PathBuf {
        self.0.join("stempel.toml")
    }
    fn datei(&self, name: &str) -> Result<PathBuf> {
        name_pruefen(name)?;
        Ok(self.0.join(format!("{name}.zeit")))
    }
    fn aktiv(&self) -> Option<String> {
        Some(fs::read_to_string(self.0.join("aktiv")).ok()?.trim().to_string())
    }
    fn aktivieren(&self, name: &str) -> Result<()> {
        datei::schreiben(&self.0.join("aktiv"), format!("{name}\n").as_bytes())
    }
    fn laden(&self, name: &Option<String>) -> Result<Projekt> {
        let Some(name) = name.clone().or_else(|| self.aktiv()) else {
            bail!("Noch kein Projekt. Leg eins an: stempel neu <name>");
        };
        let pfad = self.datei(&name)?;
        if !pfad.exists() {
            bail!("Projekt „{name}“ gibt es nicht. Vorhanden: {}", self.namen()?.join(", "));
        }
        Projekt::laden(&pfad)
    }
    fn namen(&self) -> Result<Vec<String>> {
        let mut n: Vec<String> = match fs::read_dir(&self.0) {
            Ok(d) => d
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "zeit"))
                .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
                .collect(),
            Err(_) => vec![],
        };
        n.sort();
        Ok(n)
    }
    /// Es läuft höchstens ein Timer, über alle Projekte hinweg.
    fn nichts_laeuft_ausser(&self, name: &str) -> Result<()> {
        for n in self.namen()?.iter().filter(|n| *n != name) {
            if let Some(e) = Projekt::laden(&self.datei(n)?)?.laufend() {
                bail!("In „{n}“ läuft noch „{}“. Erst anhalten: stempel -p {n} pause", e.aufgabe);
            }
        }
        Ok(())
    }
}

/// Projektnamen und Rechnungsnummern werden zu Dateinamen.
fn name_pruefen(name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with(['-', '.']) || !name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        bail!("„{name}“: nur Buchstaben, Ziffern, Punkt, - und _ sind erlaubt");
    }
    Ok(())
}

fn vorlage(name: &str) -> String {
    format!(
        "\
# Titel auf der Rechnung
projekt: {name}
# Euro netto
stundensatz:
# 19 oder 7
mwst: 19

[kunde]
name:
strasse:
plz:
ort:
land: DE
email:
ust-id:
# Bestellnummer oder Leitweg-ID des Kunden; leer = Projektname
referenz:

[zeiten]
"
    )
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.befehl.unwrap_or(Befehl::Status) {
        Befehl::Mcp => mcp::starten(),
        Befehl::Tui => tui::starten(cli.projekt),
        b => {
            println!("{}", ausfuehren(b, cli.projekt)?.trim_end());
            Ok(())
        }
    }
}

/// Führt einen Befehl aus und gibt die Ausgabe zurück, für CLI und MCP gleichermaßen.
fn ausfuehren(befehl: Befehl, projekt_name: Option<String>) -> Result<String> {
    let ordner = Ordner::finden()?;
    let zoned = ZonedDateTime::now();
    let jetzt = volle_minute(zoned.datetime());
    let laden = || ordner.laden(&projekt_name);

    match befehl {
        Befehl::Neu { name } => neu(&ordner, &name),
        Befehl::Projekt { name } => projekt(&ordner, name),
        Befehl::Start { aufgabe, wann } => starten(&ordner, laden()?, &aufgabe.join(" "), wann.zeitpunkt(jetzt)?),
        Befehl::Weiter { wann } => {
            let p = laden()?;
            if let Some(e) = p.laufend() {
                bail!("„{}“ läuft schon", e.aufgabe);
            }
            let (_, e) = p.eintraege.last().context("Noch keine Aufgabe zum Fortsetzen")?;
            let aufgabe = e.aufgabe.clone();
            starten(&ordner, p, &aufgabe, wann.zeitpunkt(jetzt)?)
        }
        Befehl::Pause { wann } => {
            let mut p = laden()?;
            let um = wann.zeitpunkt(jetzt)?;
            let e = p.stoppen(um)?;
            p.speichern()?;
            Ok(format!("Pause seit {}: {} ({})", um.strftime("%H:%M"), e.aufgabe, hm(e.minuten(um)?)))
        }
        Befehl::Status => status(&laden()?, jetzt),
        Befehl::Liste { zeitraum } => liste(&laden()?, zeitraum.bereich(jetzt.date())?.unwrap_or_default(), jetzt),
        Befehl::Edit => {
            let pfad = ordner.laden_pfad(&projekt_name)?;
            edit(&pfad)?;
            Projekt::laden(&pfad)?;
            Ok("Gespeichert".into())
        }
        Befehl::Config => {
            ordner.konfig_anlegen()?;
            edit(&ordner.konfig())?;
            Konfig::laden(&ordner.konfig())?;
            Ok("Gespeichert".into())
        }
        Befehl::Rechnung { zeitraum, nummer } => {
            let bereich = match zeitraum.bereich(zoned.date())? {
                Some(b) => b,
                None => Bereich::vormonat(zoned.date())?,
            };
            abrechnen(&ordner, laden()?, nummer, bereich, &zoned)
        }
        Befehl::Mcp | Befehl::Tui => bail!("Das geht nur direkt im Terminal"),
    }
}

impl Ordner {
    /// Nur der Pfad: `edit` muss auch kaputte Dateien öffnen können.
    fn laden_pfad(&self, name: &Option<String>) -> Result<PathBuf> {
        let name = name.clone().or_else(|| self.aktiv()).context("Noch kein Projekt. Leg eins an: stempel neu <name>")?;
        let pfad = self.datei(&name)?;
        if !pfad.exists() {
            bail!("Projekt „{name}“ gibt es nicht");
        }
        Ok(pfad)
    }

    fn konfig_anlegen(&self) -> Result<bool> {
        if self.konfig().exists() {
            return Ok(false);
        }
        fs::create_dir_all(&self.0)?;
        datei::schreiben(&self.konfig(), konfig::VORLAGE.as_bytes())?;
        Ok(true)
    }

    /// Nächste freie Nummer nach dem Muster aus stempel.toml, gezählt über alle Projekte.
    fn naechste_nummer(&self, muster: &str, heute: Date) -> Result<String> {
        let muster = muster.replace("{jahr}", &heute.year().to_string());
        let Some((vorn, hinten)) = muster.split_once("{nr}") else {
            bail!("stempel.toml [rechnung]: In nummer fehlt {{nr}}");
        };
        let mut vergeben: Vec<String> = vec![];
        if let Ok(d) = fs::read_dir(self.0.join("rechnungen")) {
            vergeben.extend(d.filter_map(|e| Some(e.ok()?.path().file_stem()?.to_string_lossy().into_owned())));
        }
        for n in self.namen()? {
            vergeben.extend(Projekt::laden(&self.datei(&n)?)?.eintraege.into_iter().filter_map(|(_, e)| e.rechnung));
        }
        let hoechste = vergeben
            .iter()
            .filter_map(|v| v.strip_prefix(vorn)?.strip_suffix(hinten)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        Ok(format!("{vorn}{:03}{hinten}", hoechste + 1))
    }
}

fn neu(ordner: &Ordner, name: &str) -> Result<String> {
    let pfad = ordner.datei(name)?;
    if pfad.exists() {
        bail!("{} gibt es schon", pfad.display());
    }
    ordner.nichts_laeuft_ausser(name)?;
    let erstmals = ordner.konfig_anlegen()?;
    datei::schreiben(&pfad, vorlage(name).as_bytes())?;
    ordner.aktivieren(name)?;
    let mut aus = format!("Projekt „{name}“ angelegt und aktiv: {}", pfad.display());
    if erstmals {
        aus += &format!("\nAbsender und Rechnungskopf: {} (stempel config)", ordner.konfig().display());
    }
    Ok(aus)
}

fn projekt(ordner: &Ordner, name: Option<String>) -> Result<String> {
    let Some(name) = name else {
        let aktiv = ordner.aktiv();
        let zeile = |n: &String| if Some(n) == aktiv.as_ref() { format!("* {n} (aktiv)") } else { format!("  {n}") };
        return Ok(ordner.namen()?.iter().map(zeile).collect::<Vec<_>>().join("\n"));
    };
    ordner.laden(&Some(name.clone()))?;
    ordner.nichts_laeuft_ausser(&name)?;
    ordner.aktivieren(&name)?;
    Ok(format!("Aktiv: {name}"))
}

fn starten(ordner: &Ordner, mut p: Projekt, aufgabe: &str, um: DateTime) -> Result<String> {
    ordner.nichts_laeuft_ausser(&p.name())?;
    let vorher = p.laufend().map(|e| e.aufgabe.clone());
    p.starten(aufgabe, um)?;
    p.speichern()?;
    let beendet = vorher.map(|v| format!("Beendet: {v}\n")).unwrap_or_default();
    Ok(format!("{beendet}Läuft seit {}: {}", um.strftime("%H:%M"), p.laufend().unwrap().aufgabe))
}

fn status(p: &Projekt, jetzt: DateTime) -> Result<String> {
    let lage = match (p.laufend(), p.eintraege.last()) {
        (Some(e), _) => format!("{} läuft seit {} ({})", e.aufgabe, e.start.strftime("%H:%M"), hm(e.minuten(jetzt)?)),
        (None, Some((_, e))) => {
            format!("Pause seit {}, zuletzt {}", e.ende.unwrap_or(jetzt).strftime("%d.%m. %H:%M"), e.aufgabe)
        }
        (None, None) => "noch nichts erfasst".into(),
    };
    let mut heute = 0;
    for (_, e) in p.eintraege.iter().filter(|(_, e)| e.start.date() == jetzt.date()) {
        heute += e.minuten(jetzt)?;
    }
    Ok(format!("{}: {lage}\nHeute: {}", p.name(), hm(heute)))
}

/// Minuten je Aufgabe, in Reihenfolge des ersten Auftretens.
fn summen<'a>(eintraege: impl Iterator<Item = &'a datei::Eintrag>, jetzt: DateTime) -> Result<Vec<(String, i64)>> {
    let mut s: Vec<(String, i64)> = vec![];
    for e in eintraege {
        let m = e.minuten(jetzt)?;
        match s.iter_mut().find(|(a, _)| *a == e.aufgabe) {
            Some((_, summe)) => *summe += m,
            None => s.push((e.aufgabe.clone(), m)),
        }
    }
    Ok(s)
}

fn liste(p: &Projekt, bereich: Bereich, jetzt: DateTime) -> Result<String> {
    let mut aus = String::new();
    let passend: Vec<_> = p.eintraege.iter().map(|(_, e)| e).filter(|e| bereich.passt(e.start.date())).collect();
    let mut tag = None;
    for e in &passend {
        if tag != Some(e.start.date()) {
            tag = Some(e.start.date());
            writeln!(aus, "{}", e.start.strftime("%d.%m.%Y"))?;
        }
        writeln!(aus, "  {}–{}  {:>8}  {}{}",
            e.start.strftime("%H:%M"),
            e.ende.map_or("…    ".into(), |x| x.strftime("%H:%M").to_string()),
            hm(e.minuten(jetzt)?),
            e.aufgabe,
            e.rechnung.as_ref().map(|r| format!("  [{r}]")).unwrap_or_default()
        )?;
    }
    writeln!(aus, "\nSumme je Aufgabe")?;
    let s = summen(passend.iter().copied(), jetzt)?;
    for (a, m) in &s {
        writeln!(aus, "  {:>8}  {a}", hm(*m))?;
    }
    writeln!(aus, "  {:>8}  gesamt", hm(s.iter().map(|(_, m)| m).sum()))?;
    let mut offen = 0;
    for e in passend.iter().filter(|e| e.rechnung.is_none()) {
        offen += e.minuten(jetzt)?;
    }
    writeln!(aus, "  {:>8}  davon noch nicht abgerechnet", hm(offen))?;
    Ok(aus)
}

fn edit(pfad: &Path) -> Result<()> {
    let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).unwrap_or("vi".into());
    let mut teile = editor.split_whitespace();
    let programm = teile.next().context("EDITOR ist leer")?;
    let s = std::process::Command::new(programm).args(teile).arg(pfad).status().with_context(|| format!("{editor} startet nicht"))?;
    if !s.success() {
        bail!("{editor} wurde mit einem Fehler beendet");
    }
    Ok(())
}

fn abrechnen(
    ordner: &Ordner,
    mut p: Projekt,
    nummer: Option<String>,
    bereich: Bereich,
    zoned: &ZonedDateTime,
) -> Result<String> {
    let heute = zoned.date();
    let konfig = Konfig::laden(&ordner.konfig())?;
    let nummer = match nummer {
        Some(n) => n,
        None => ordner.naechste_nummer(&konfig.rechnung.nummer, heute)?,
    };
    name_pruefen(&nummer)?;
    let ziel = ordner.0.join("rechnungen");
    let (pdf, xml) = (ziel.join(format!("{nummer}.pdf")), ziel.join(format!("{nummer}.xml")));
    if let Some(da) = [&pdf, &xml].into_iter().find(|d| d.exists()) {
        bail!("{} gibt es schon. Zum Neuerstellen die PDF- und XML-Datei vorher löschen.", da.display());
    }

    let tag = |d: Option<Date>| d.map_or("…".into(), |d| d.strftime("%d.%m.%Y").to_string());
    let name = format!("{} – {}", tag(bereich.von), tag(bereich.bis));
    let im_zeitraum: Vec<_> = p.eintraege.iter().filter(|(_, e)| bereich.passt(e.start.date())).collect();
    // Mit --nummer lässt sich eine gelöschte Rechnung aus denselben Zeiten neu erstellen.
    let gehoert = |e: &datei::Eintrag| e.rechnung.as_deref() == Some(nummer.as_str());
    if p.eintraege.iter().any(|(_, e)| gehoert(e) && !bereich.passt(e.start.date())) {
        bail!("{nummer} enthält auch Zeiten außerhalb von {name}. Bitte den ganzen Zeitraum angeben.");
    }
    let gewaehlt: Vec<_> = im_zeitraum.iter().filter(|(_, e)| e.rechnung.is_none() || gehoert(e)).collect();
    if let Some((_, e)) = gewaehlt.iter().find(|(_, e)| e.ende.is_none()) {
        bail!("„{}“ läuft noch. Erst anhalten: stempel pause", e.aufgabe);
    }
    let erster = gewaehlt.iter().map(|(_, e)| e.start.date()).min();
    let letzter = gewaehlt.iter().filter_map(|(_, e)| e.ende).map(|e| e.date()).max();
    let (Some(erster), Some(letzter)) = (erster, letzter) else {
        let mut schon: Vec<&str> = im_zeitraum.iter().filter_map(|(_, e)| e.rechnung.as_deref()).collect();
        schon.dedup();
        if schon.is_empty() {
            bail!("{}: keine Zeiten im Zeitraum {name}", p.name());
        }
        bail!("{}: {name} ist schon abgerechnet ({})", p.name(), schon.join(", "));
    };
    // Bei einer Monatsrechnung ist der ganze Monat der Leistungszeitraum, höchstens bis heute.
    let leistung = match (bereich.ist_monat, bereich.von, bereich.bis) {
        (true, Some(v), Some(b)) => (v, b.min(heute)),
        _ => (erster, letzter),
    };

    let minuten = summen(gewaehlt.iter().map(|(_, e)| e), zoned.datetime())?;
    let r = Rechnung::neu(&nummer, heute, leistung, &konfig, &p, &minuten)?;
    let logo = match konfig::gesetzt(&konfig.kopf.logo) {
        Some(l) => {
            let pfad = ordner.0.join(l);
            Some(pdf::logo_laden(fs::read(&pfad).with_context(|| format!("Logo {} nicht lesbar", pfad.display()))?)?)
        }
        None => None,
    };
    let indizes: Vec<usize> = gewaehlt.iter().map(|(i, _)| *i).collect();

    let pdf_daten = pdf::erzeugen(&r, logo, zoned)?;
    fs::create_dir_all(&ziel)?;
    datei::schreiben(&pdf, &pdf_daten)?;
    datei::schreiben(&xml, r.xml(Profil::XRechnung).as_bytes())?;
    p.abrechnen(&indizes, &nummer);
    p.speichern()?;

    let mut aus = format!(
        "Rechnung {nummer} für {}, {name}: {} € netto, {} € gesamt\n  ZUGFeRD    {}\n  XRechnung  {}",
        p.name(),
        komma(r.netto()),
        komma(r.brutto()),
        pdf.display(),
        xml.display()
    );
    if bereich.ist_monat && bereich.bis.is_some_and(|b| b >= heute) {
        aus += "\nAchtung: Der Monat ist noch nicht vorbei. Spätere Zeiten kämen auf eine eigene Rechnung.";
    }
    Ok(aus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dauern() {
        for (s, m) in [("15", 15), ("15m", 15), ("1h", 60), ("1h30", 90), ("1h30m", 90)] {
            assert_eq!(dauer(s).unwrap(), m, "{s}");
        }
        for s in ["", "m", "h", "abc", "-5", "1,5h"] {
            assert!(dauer(s).is_err(), "{s}");
        }
    }

    #[test]
    fn namen() {
        assert!(name_pruefen("RE-2027-001").is_ok());
        for n in ["../x", "a/b", "", "-x", ".x"] {
            assert!(name_pruefen(n).is_err(), "{n}");
        }
    }
}

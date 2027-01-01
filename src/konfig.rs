//! `stempel.toml`: Absender, Rechnungskopf und Vorgaben, die für alle Projekte gelten.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::Path;

pub const VORLAGE: &str = r#"# Gilt für alle Projekte. Kunde und Stundensatz stehen in der jeweiligen .zeit-Datei.

[absender]
name = ""
strasse = ""
plz = ""
ort = ""
land = "DE"
telefon = ""
email = ""
kontakt = ""            # Ansprechpartner, falls anders als name
ust_id = ""             # ust_id oder steuernummer ist Pflicht
steuernummer = ""
iban = ""
bic = ""

[kopf]
# Bis zu 4 freie Zeilen unter dem Namen, z. B. ["Softwareentwicklung", "www.example.de"]
zeilen = []
# PNG oder JPG, oben rechts. Pfad relativ zu dieser Datei.
logo = ""

[rechnung]
nummer = "RE-{jahr}-{nr}"   # {nr} zählt automatisch hoch
zahlungsziel = 14           # Tage
kleinunternehmer = false    # true = keine Umsatzsteuer (§ 19 UStG)
"#;

// Tippfehler bei Schlüsseln sollen auffallen, statt still auf der Rechnung zu fehlen.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Konfig {
    pub absender: Absender,
    pub kopf: Kopf,
    pub rechnung: Vorgaben,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Absender {
    pub name: String,
    pub strasse: String,
    pub plz: String,
    pub ort: String,
    pub land: String,
    pub telefon: String,
    pub email: String,
    pub kontakt: String,
    pub ust_id: String,
    pub steuernummer: String,
    pub iban: String,
    pub bic: String,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Kopf {
    pub zeilen: Vec<String>,
    pub logo: String,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Vorgaben {
    pub nummer: String,
    pub zahlungsziel: u16,
    pub kleinunternehmer: bool,
}

impl Default for Vorgaben {
    fn default() -> Self {
        Self { nummer: "RE-{jahr}-{nr}".into(), zahlungsziel: 14, kleinunternehmer: false }
    }
}

impl Konfig {
    pub fn laden(pfad: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(pfad).with_context(|| format!("{} fehlt", pfad.display()))?;
        toml::from_str(&text).with_context(|| format!("Fehler in {}", pfad.display()))
    }
}

/// Leere Felder gelten als nicht ausgefüllt.
pub fn gesetzt(s: &str) -> Option<String> {
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vorlage_ist_gueltig_und_tippfehler_fallen_auf() {
        let k: Konfig = toml::from_str(VORLAGE).unwrap();
        assert_eq!((k.rechnung.zahlungsziel, k.rechnung.nummer.as_str()), (14, "RE-{jahr}-{nr}"));
        assert!(toml::from_str::<Konfig>("[absender]\nstrase = \"x\"").is_err());
    }
}

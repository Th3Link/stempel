//! Rechnung berechnen und als CII-XML (EN 16931) ausgeben. Beträge sind ganze Cent.

use crate::datei::{wert, Projekt};
use crate::konfig::{gesetzt, Konfig};
use anyhow::{bail, Result};
use jiff::civil::Date;
use jiff::ToSpan;

pub const KLEINUNTERNEHMER: &str = "Kein Ausweis von Umsatzsteuer, da Kleinunternehmer gemäß § 19 UStG";

#[derive(Clone, Copy, PartialEq)]
pub enum Profil {
    Zugferd,
    XRechnung,
}

#[derive(Default)]
pub struct Partei {
    pub name: String,
    pub strasse: String,
    pub plz: String,
    pub ort: String,
    pub land: String,
    pub email: String,
    pub ust_id: Option<String>,
}

pub struct Position {
    pub text: String,
    /// Hundertstelstunden
    pub menge: i64,
    pub summe: i64,
}

pub struct Rechnung {
    pub nummer: String,
    pub datum: Date,
    pub faellig: Date,
    pub von: Date,
    pub bis: Date,
    pub projekt: String,
    pub ich: Partei,
    pub kontakt: String,
    pub telefon: String,
    pub steuernummer: Option<String>,
    pub iban: String,
    pub bic: Option<String>,
    /// Freie Zeilen unter dem Namen, nur im PDF
    pub kopf: Vec<String>,
    pub kunde: Partei,
    pub referenz: String,
    pub stundensatz: i64,
    /// Prozent; `None` = Kleinunternehmer
    pub mwst: Option<i64>,
    pub positionen: Vec<Position>,
}

impl Rechnung {
    pub fn netto(&self) -> i64 {
        self.positionen.iter().map(|p| p.summe).sum()
    }
    pub fn steuer(&self) -> i64 {
        runden(self.netto() * self.mwst.unwrap_or(0), 100)
    }
    pub fn brutto(&self) -> i64 {
        self.netto() + self.steuer()
    }

    /// Sammelt die Angaben ein und meldet alle fehlenden Felder auf einmal.
    /// `minuten`: je Aufgabe die Summe, in Reihenfolge des ersten Auftretens.
    pub fn neu(
        nummer: &str,
        datum: Date,
        zeitraum: (Date, Date),
        konfig: &Konfig,
        projekt: &Projekt,
        minuten: &[(String, i64)],
    ) -> Result<Self> {
        let p = &projekt.zeilen;
        let a = &konfig.absender;
        let datei = format!("{}.zeit", projekt.name());
        let mut fehlt = Vec::new();
        let mut muss = |wert: Option<String>, ort: &str, feld: &str| {
            wert.unwrap_or_else(|| {
                fehlt.push(format!("  {ort}: {feld}"));
                String::new()
            })
        };
        let land = |l: Option<String>| l.unwrap_or("DE".into()).to_uppercase();
        let mut ich = |w: &str, feld: &str| muss(gesetzt(w), "stempel.toml [absender]", feld);
        let absender = Partei {
            name: ich(&a.name, "name"),
            strasse: ich(&a.strasse, "strasse"),
            plz: ich(&a.plz, "plz"),
            ort: ich(&a.ort, "ort"),
            email: ich(&a.email, "email"),
            land: land(gesetzt(&a.land)),
            ust_id: gesetzt(&ohne_leer(&a.ust_id)),
        };
        let telefon = ich(&a.telefon, "telefon");
        let iban = ohne_leer(&ich(&a.iban, "iban"));
        let mut kd = |feld: &str| muss(wert(p, "kunde", feld), &format!("{datei} [kunde]"), feld);
        let kunde = Partei {
            name: kd("name"),
            strasse: kd("strasse"),
            plz: kd("plz"),
            ort: kd("ort"),
            email: kd("email"),
            land: land(wert(p, "kunde", "land")),
            ust_id: wert(p, "kunde", "ust-id").map(|u| ohne_leer(&u)),
        };
        let satz = muss(wert(p, "", "stundensatz"), &datei, "stundensatz");
        let steuernummer = gesetzt(&a.steuernummer);
        if absender.ust_id.is_none() && steuernummer.is_none() {
            fehlt.push("  stempel.toml [absender]: ust_id oder steuernummer".into());
        }
        if !fehlt.is_empty() {
            bail!("Für die Rechnung fehlen noch Angaben:\n{}", fehlt.join("\n"));
        }
        if !iban_ok(&iban) {
            bail!("stempel.toml: Die IBAN {iban} ist ungültig (Prüfsumme)");
        }
        if konfig.kopf.zeilen.len() > 4 {
            bail!("stempel.toml [kopf]: höchstens 4 Zeilen passen in den Rechnungskopf");
        }
        let klein = konfig.rechnung.kleinunternehmer;
        let mwst = if klein {
            None
        } else {
            match wert(p, "", "mwst").as_deref().unwrap_or("19").trim_end_matches('%').trim() {
                "19" => Some(19),
                "7" => Some(7),
                x => bail!("{datei}: mwst {x} wird nicht unterstützt (nur 19 oder 7)"),
            }
        };
        if !klein && kunde.land != "DE" {
            bail!("Kunden außerhalb Deutschlands (Reverse Charge) werden noch nicht unterstützt");
        }
        let stundensatz = cent(&satz)?;
        let positionen: Vec<Position> = minuten
            .iter()
            .filter(|(_, m)| *m > 0)
            .map(|(text, m)| {
                let menge = runden(m * 100, 60);
                Position { text: text.clone(), menge, summe: runden(menge * stundensatz, 100) }
            })
            .collect();
        if positionen.is_empty() {
            bail!("Keine abrechenbare Zeit gefunden");
        }
        Ok(Self {
            nummer: nummer.into(),
            datum,
            faellig: datum.checked_add(i64::from(konfig.rechnung.zahlungsziel).days())?,
            von: zeitraum.0,
            bis: zeitraum.1,
            projekt: wert(p, "", "projekt").unwrap_or(projekt.name()),
            kontakt: gesetzt(&a.kontakt).unwrap_or(absender.name.clone()),
            telefon,
            steuernummer,
            iban,
            bic: gesetzt(&a.bic),
            kopf: konfig.kopf.zeilen.clone(),
            referenz: wert(p, "kunde", "referenz").unwrap_or(projekt.name()),
            ich: absender,
            kunde,
            stundensatz,
            mwst,
            positionen,
        })
    }

    pub fn xml(&self, profil: Profil) -> String {
        let (kat, satz) = match self.mwst {
            Some(s) => ("S", s),
            None => ("E", 0),
        };
        let kontext = match profil {
            Profil::Zugferd => "<ram:GuidelineSpecifiedDocumentContextParameter><ram:ID>urn:cen.eu:en16931:2017</ram:ID></ram:GuidelineSpecifiedDocumentContextParameter>",
            Profil::XRechnung => "<ram:BusinessProcessSpecifiedDocumentContextParameter><ram:ID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</ram:ID></ram:BusinessProcessSpecifiedDocumentContextParameter>\
<ram:GuidelineSpecifiedDocumentContextParameter><ram:ID>urn:cen.eu:en16931:2017#compliant#urn:xeinkauf.de:kosit:xrechnung_3.0</ram:ID></ram:GuidelineSpecifiedDocumentContextParameter>",
        };
        let tag = |d: Date| format!("<udt:DateTimeString format=\"102\">{}</udt:DateTimeString>", d.strftime("%Y%m%d"));
        let opt = |v: &Option<String>, f: &dyn Fn(String) -> String| v.as_deref().map(|s| f(esc(s))).unwrap_or_default();

        let positionen: String = self
            .positionen
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "<ram:IncludedSupplyChainTradeLineItem>\
<ram:AssociatedDocumentLineDocument><ram:LineID>{}</ram:LineID></ram:AssociatedDocumentLineDocument>\
<ram:SpecifiedTradeProduct><ram:Name>{}</ram:Name></ram:SpecifiedTradeProduct>\
<ram:SpecifiedLineTradeAgreement><ram:NetPriceProductTradePrice><ram:ChargeAmount>{}</ram:ChargeAmount></ram:NetPriceProductTradePrice></ram:SpecifiedLineTradeAgreement>\
<ram:SpecifiedLineTradeDelivery><ram:BilledQuantity unitCode=\"HUR\">{}</ram:BilledQuantity></ram:SpecifiedLineTradeDelivery>\
<ram:SpecifiedLineTradeSettlement><ram:ApplicableTradeTax><ram:TypeCode>VAT</ram:TypeCode><ram:CategoryCode>{kat}</ram:CategoryCode><ram:RateApplicablePercent>{satz}</ram:RateApplicablePercent></ram:ApplicableTradeTax>\
<ram:SpecifiedTradeSettlementLineMonetarySummation><ram:LineTotalAmount>{}</ram:LineTotalAmount></ram:SpecifiedTradeSettlementLineMonetarySummation></ram:SpecifiedLineTradeSettlement>\
</ram:IncludedSupplyChainTradeLineItem>",
                    i + 1,
                    esc(&p.text),
                    punkt(self.stundensatz),
                    punkt(p.menge),
                    punkt(p.summe)
                )
            })
            .collect();

        let adresse = |p: &Partei| {
            format!(
                "<ram:PostalTradeAddress><ram:PostcodeCode>{}</ram:PostcodeCode><ram:LineOne>{}</ram:LineOne><ram:CityName>{}</ram:CityName><ram:CountryID>{}</ram:CountryID></ram:PostalTradeAddress>\
<ram:URIUniversalCommunication><ram:URIID schemeID=\"EM\">{}</ram:URIID></ram:URIUniversalCommunication>",
                esc(&p.plz), esc(&p.strasse), esc(&p.ort), esc(&p.land), esc(&p.email)
            )
        };
        let steuer_id = |schema: &str, id: String| {
            format!("<ram:SpecifiedTaxRegistration><ram:ID schemeID=\"{schema}\">{id}</ram:ID></ram:SpecifiedTaxRegistration>")
        };
        let va = |p: &Partei| opt(&p.ust_id, &|u| steuer_id("VA", u));
        // Ohne USt-IdNr. verlangt BR-CO-26 eine andere Kennung des Verkäufers.
        let verkaeufer_id = match (&self.ich.ust_id, &self.steuernummer) {
            (None, Some(s)) => format!("<ram:ID>{}</ram:ID>", esc(s)),
            _ => String::new(),
        };
        let befreiung = if self.mwst.is_none() {
            format!("<ram:ExemptionReason>{KLEINUNTERNEHMER}</ram:ExemptionReason>")
        } else {
            String::new()
        };

        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<rsm:CrossIndustryInvoice xmlns:rsm=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\" \
xmlns:ram=\"urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100\" \
xmlns:udt=\"urn:un:unece:uncefact:data:standard:UnqualifiedDataType:100\">\
<rsm:ExchangedDocumentContext>{kontext}</rsm:ExchangedDocumentContext>\
<rsm:ExchangedDocument><ram:ID>{nr}</ram:ID><ram:TypeCode>380</ram:TypeCode><ram:IssueDateTime>{datum}</ram:IssueDateTime>\
<ram:IncludedNote><ram:Content>{projekt}</ram:Content></ram:IncludedNote></rsm:ExchangedDocument>\
<rsm:SupplyChainTradeTransaction>{positionen}\
<ram:ApplicableHeaderTradeAgreement><ram:BuyerReference>{referenz}</ram:BuyerReference>\
<ram:SellerTradeParty>{verkaeufer_id}<ram:Name>{ich_name}</ram:Name>\
<ram:DefinedTradeContact><ram:PersonName>{kontakt}</ram:PersonName>\
<ram:TelephoneUniversalCommunication><ram:CompleteNumber>{telefon}</ram:CompleteNumber></ram:TelephoneUniversalCommunication>\
<ram:EmailURIUniversalCommunication><ram:URIID>{ich_email}</ram:URIID></ram:EmailURIUniversalCommunication></ram:DefinedTradeContact>\
{ich_adresse}{ich_va}{ich_fc}</ram:SellerTradeParty>\
<ram:BuyerTradeParty><ram:Name>{kunde_name}</ram:Name>{kunde_adresse}{kunde_va}</ram:BuyerTradeParty>\
</ram:ApplicableHeaderTradeAgreement>\
<ram:ApplicableHeaderTradeDelivery/>\
<ram:ApplicableHeaderTradeSettlement><ram:PaymentReference>{nr}</ram:PaymentReference><ram:InvoiceCurrencyCode>EUR</ram:InvoiceCurrencyCode>\
<ram:SpecifiedTradeSettlementPaymentMeans><ram:TypeCode>58</ram:TypeCode>\
<ram:PayeePartyCreditorFinancialAccount><ram:IBANID>{iban}</ram:IBANID><ram:AccountName>{ich_name}</ram:AccountName></ram:PayeePartyCreditorFinancialAccount>{bic}\
</ram:SpecifiedTradeSettlementPaymentMeans>\
<ram:ApplicableTradeTax><ram:CalculatedAmount>{steuer}</ram:CalculatedAmount><ram:TypeCode>VAT</ram:TypeCode>{befreiung}\
<ram:BasisAmount>{netto}</ram:BasisAmount><ram:CategoryCode>{kat}</ram:CategoryCode><ram:RateApplicablePercent>{satz}</ram:RateApplicablePercent></ram:ApplicableTradeTax>\
<ram:BillingSpecifiedPeriod><ram:StartDateTime>{von}</ram:StartDateTime><ram:EndDateTime>{bis}</ram:EndDateTime></ram:BillingSpecifiedPeriod>\
<ram:SpecifiedTradePaymentTerms><ram:DueDateDateTime>{faellig}</ram:DueDateDateTime></ram:SpecifiedTradePaymentTerms>\
<ram:SpecifiedTradeSettlementHeaderMonetarySummation><ram:LineTotalAmount>{netto}</ram:LineTotalAmount><ram:TaxBasisTotalAmount>{netto}</ram:TaxBasisTotalAmount>\
<ram:TaxTotalAmount currencyID=\"EUR\">{steuer}</ram:TaxTotalAmount><ram:GrandTotalAmount>{brutto}</ram:GrandTotalAmount><ram:DuePayableAmount>{brutto}</ram:DuePayableAmount>\
</ram:SpecifiedTradeSettlementHeaderMonetarySummation>\
</ram:ApplicableHeaderTradeSettlement></rsm:SupplyChainTradeTransaction></rsm:CrossIndustryInvoice>\n",
            nr = esc(&self.nummer),
            datum = tag(self.datum),
            projekt = esc(&self.projekt),
            referenz = esc(&self.referenz),
            ich_name = esc(&self.ich.name),
            kontakt = esc(&self.kontakt),
            telefon = esc(&self.telefon),
            ich_email = esc(&self.ich.email),
            ich_adresse = adresse(&self.ich),
            ich_va = va(&self.ich),
            ich_fc = opt(&self.steuernummer, &|s| steuer_id("FC", s)),
            kunde_name = esc(&self.kunde.name),
            kunde_adresse = adresse(&self.kunde),
            kunde_va = va(&self.kunde),
            iban = esc(&self.iban),
            bic = opt(&self.bic, &|b| format!("<ram:PayeeSpecifiedCreditorFinancialInstitution><ram:BICID>{b}</ram:BICID></ram:PayeeSpecifiedCreditorFinancialInstitution>")),
            steuer = punkt(self.steuer()),
            netto = punkt(self.netto()),
            brutto = punkt(self.brutto()),
            von = tag(self.von),
            bis = tag(self.bis),
            faellig = tag(self.faellig),
        )
    }
}

/// Kaufmännisch gerundete Division (nur nicht negative Werte).
pub fn runden(zaehler: i64, nenner: i64) -> i64 {
    (zaehler + nenner / 2) / nenner
}

pub fn punkt(c: i64) -> String {
    format!("{}.{:02}", c / 100, c % 100)
}

/// 123456 → „1.234,56“
pub fn komma(c: i64) -> String {
    let ganz = (c / 100).to_string();
    let mut s = String::new();
    for (i, z) in ganz.chars().enumerate() {
        if i > 0 && (ganz.len() - i) % 3 == 0 {
            s.push('.');
        }
        s.push(z);
    }
    format!("{s},{:02}", c % 100)
}

/// „95“, „95,5“ oder „95.50“ in Cent. Tausenderpunkte sind mehrdeutig und deshalb ein Fehler.
pub fn cent(s: &str) -> Result<i64> {
    let sauber = s.trim_end_matches('€').trim().replace(',', ".");
    let (e, c) = sauber.split_once('.').unwrap_or((&sauber, "0"));
    let ziffern = |x: &str| !x.is_empty() && x.len() < 10 && x.bytes().all(|b| b.is_ascii_digit());
    if !ziffern(e) || !ziffern(c) || c.len() > 2 {
        bail!("„{s}“ ist kein Betrag (Beispiel: 95,00)");
    }
    Ok(e.parse::<i64>()? * 100 + format!("{c:0<2}").parse::<i64>()?)
}

fn ohne_leer(s: &str) -> String {
    s.split_whitespace().collect()
}

fn iban_ok(iban: &str) -> bool {
    if !iban.is_ascii() || !(15..=34).contains(&iban.len()) {
        return false;
    }
    let (kopf, rest) = iban.split_at(4);
    let mut r = 0u32;
    for c in rest.chars().chain(kopf.chars()) {
        match c.to_digit(36) {
            Some(d) if d > 9 => r = (r * 100 + d) % 97,
            Some(d) => r = (r * 10 + d) % 97,
            None => return false,
        }
    }
    r == 1
}

fn esc(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn betraege() {
        assert_eq!(cent("95").unwrap(), 9500);
        assert_eq!(cent("95,5 €").unwrap(), 9550);
        assert_eq!(cent("0.05").unwrap(), 5);
        for s in ["", "1.000", "1.000,00", "-5", "abc"] {
            assert!(cent(s).is_err(), "{s}");
        }
        assert_eq!(komma(123456789), "1.234.567,89");
        assert_eq!(komma(5), "0,05");
        assert_eq!(runden(5, 10), 1);
        assert_eq!(runden(4, 10), 0);
    }

    #[test]
    fn iban() {
        assert!(iban_ok("DE02120300000000202051"));
        assert!(!iban_ok("DE02120300000000202052"));
        assert!(!iban_ok("DE"));
    }

    #[test]
    fn xml_wird_maskiert() {
        assert_eq!(esc("A & B <c> \u{1}"), "A &amp; B &lt;c&gt; ");
    }

    #[test]
    fn summen_einer_rechnung() {
        let zeilen = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
        let adresse = "name: A\nstrasse: B 1\nplz: 10117\nort: Berlin\nemail: a@example.com\n";
        let p = Projekt {
            pfad: "x.zeit".into(),
            zeilen: zeilen(&format!("stundensatz: 95,50\n[kunde]\n{adresse}[zeiten]")),
            eintraege: vec![],
        };
        let tag = jiff::civil::date(2027, 1, 4);
        let minuten = [("X".into(), 140), ("Y".into(), 60), ("Z".into(), 30), ("leer".into(), 0)];
        let mut k = Konfig::default();
        k.absender = toml::from_str(
            "name=\"A\"\nstrasse=\"B 1\"\nplz=\"10117\"\nort=\"Berlin\"\nemail=\"a@example.com\"\n\
telefon=\"1\"\niban=\"DE02 1203 0000 0000 2020 51\"\nsteuernummer=\"1/2\"",
        )
        .unwrap();
        let neu = |k: &Konfig| Rechnung::neu("1", tag, (tag, tag), k, &p, &minuten);
        let r = neu(&k).unwrap();
        assert_eq!((r.positionen.len(), r.netto(), r.steuer(), r.brutto()), (3, 36577, 6950, 43527));
        k.rechnung.kleinunternehmer = true;
        let r = neu(&k).unwrap();
        assert_eq!((r.steuer(), r.brutto()), (0, 36577));
        assert!(neu(&Konfig::default()).is_err());
    }
}

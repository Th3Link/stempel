//! Sichtbare Rechnung als PDF/A-3 mit eingebettetem XML (ZUGFeRD, Profil EN 16931).

use crate::rechnung::{komma, Partei, Profil, Rechnung, KLEINUNTERNEHMER};
use anyhow::{anyhow, bail, Context, Result};
use jiff::ZonedDateTime;
use krilla::color::rgb;
use krilla::configure::{Archival, ConfigurationBuilder};
use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::geom::{PathBuilder, Point, Size, Transform};
use krilla::image::Image;
use krilla::metadata::{DateTime, Metadata};
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::text::{Font, TextDirection};
use krilla::{Document, SerializeSettings};

const NORMAL: &[u8] = include_bytes!("../assets/LiberationSans-Regular.ttf");
const FETT: &[u8] = include_bytes!("../assets/LiberationSans-Bold.ttf");

// A4 in Punkt
const BREITE: f32 = 595.28;
const HOEHE: f32 = 841.89;
const LINKS: f32 = 62.0;
const RECHTS: f32 = BREITE - 57.0;
const UNTEN: f32 = HOEHE - 110.0;
const SP_MENGE: f32 = 385.0;
const SP_SATZ: f32 = 460.0;

enum Element {
    Text { x: f32, y: f32, pt: f32, fett: bool, grau: bool, text: String },
    Linie { y: f32 },
}

struct Satz<'a> {
    normal: ttf_parser::Face<'a>,
    fett: ttf_parser::Face<'a>,
    seiten: Vec<Vec<Element>>,
}

impl Satz<'_> {
    fn breite(&self, s: &str, pt: f32, fett: bool) -> f32 {
        let f = if fett { &self.fett } else { &self.normal };
        let e: u32 = s
            .chars()
            .map(|c| f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g)).unwrap_or(0) as u32)
            .sum();
        e as f32 * pt / f.units_per_em() as f32
    }
    fn push(&mut self, e: Element) {
        self.seiten.last_mut().unwrap().push(e);
    }
    fn text(&mut self, x: f32, y: f32, pt: f32, fett: bool, s: &str) {
        self.push(Element::Text { x, y, pt, fett, grau: false, text: s.into() });
    }
    fn klein(&mut self, x: f32, y: f32, s: &str) {
        self.push(Element::Text { x, y, pt: 8.0, fett: false, grau: true, text: s.into() });
    }
    fn rechts(&mut self, x: f32, y: f32, pt: f32, fett: bool, s: &str) {
        self.text(x - self.breite(s, pt, fett), y, pt, fett, s);
    }
    /// Bricht an Wortgrenzen um, überlange Wörter auch mittendrin.
    fn umbruch(&self, s: &str, pt: f32, max: f32) -> Vec<String> {
        let mut zeilen = vec![String::new()];
        for wort in s.split_whitespace() {
            let z = zeilen.last().unwrap();
            let probe = if z.is_empty() { wort.to_string() } else { format!("{z} {wort}") };
            if self.breite(&probe, pt, false) <= max {
                *zeilen.last_mut().unwrap() = probe;
                continue;
            }
            if !z.is_empty() {
                zeilen.push(String::new());
            }
            for c in wort.chars() {
                let probe = format!("{}{c}", zeilen.last().unwrap());
                if self.breite(&probe, pt, false) > max {
                    zeilen.push(c.to_string());
                } else {
                    *zeilen.last_mut().unwrap() = probe;
                }
            }
        }
        zeilen
    }
    fn tabellenkopf(&mut self, y: f32) -> f32 {
        self.text(LINKS, y, 9.0, true, "Leistung");
        self.rechts(SP_MENGE, y, 9.0, true, "Stunden");
        self.rechts(SP_SATZ, y, 9.0, true, "Satz €");
        self.rechts(RECHTS, y, 9.0, true, "Betrag €");
        self.push(Element::Linie { y: y + 6.0 });
        y + 22.0
    }
}

fn setzen(r: &Rechnung) -> Result<Vec<Vec<Element>>> {
    let mut s = Satz {
        normal: ttf_parser::Face::parse(NORMAL, 0)?,
        fett: ttf_parser::Face::parse(FETT, 0)?,
        seiten: vec![vec![]],
    };
    let d = |d: jiff::civil::Date| d.strftime("%d.%m.%Y").to_string();
    let ort = |p: &Partei| format!("{} {}", p.plz, p.ort);

    s.text(LINKS, 62.0, 13.0, true, &r.ich.name);
    for (i, z) in r.kopf.iter().enumerate() {
        s.klein(LINKS, 77.0 + i as f32 * 11.0, z);
    }
    s.klein(LINKS, 132.0, &format!("{} · {} · {}", r.ich.name, r.ich.strasse, ort(&r.ich)));
    let mut y = 150.0;
    let mut anschrift = s.umbruch(&r.kunde.name, 10.5, 230.0);
    anschrift.extend([r.kunde.strasse.clone(), ort(&r.kunde)]);
    if r.kunde.land != "DE" {
        anschrift.push(r.kunde.land.clone());
    }
    if let Some(u) = &r.kunde.ust_id {
        anschrift.push(format!("USt-IdNr. {u}"));
    }
    for z in &anschrift {
        s.text(LINKS, y, 10.5, false, z);
        y += 14.0;
    }

    let mut my = 150.0;
    for (k, v) in [
        ("Rechnungsnummer", r.nummer.clone()),
        ("Rechnungsdatum", d(r.datum)),
        ("Leistungszeitraum", format!("{} – {}", d(r.von), d(r.bis))),
        ("Fällig am", d(r.faellig)),
    ] {
        s.klein(340.0, my, k);
        s.rechts(RECHTS, my, 9.5, false, &v);
        my += 15.0;
    }

    y = y.max(my).max(230.0) + 20.0;
    s.text(LINKS, y, 17.0, true, &format!("Rechnung {}", r.nummer));
    y += 20.0;
    for z in s.umbruch(&r.projekt, 10.5, RECHTS - LINKS) {
        s.text(LINKS, y, 10.5, false, &z);
        y += 14.0;
    }
    y = s.tabellenkopf(y + 18.0);

    for p in &r.positionen {
        let zeilen = s.umbruch(&p.text, 10.0, SP_MENGE - LINKS - 60.0);
        // Positionen nicht über zwei Seiten verteilen, außer sie sind selbst sehr lang.
        let hoehe = zeilen.len().min(20) as f32 * 13.0;
        for (i, z) in zeilen.iter().enumerate() {
            if y > UNTEN || (i == 0 && y + hoehe - 13.0 > UNTEN) {
                s.seiten.push(vec![]);
                y = s.tabellenkopf(62.0);
            }
            s.text(LINKS, y, 10.0, false, z);
            if i == 0 {
                s.rechts(SP_MENGE, y, 10.0, false, &komma(p.menge));
                s.rechts(SP_SATZ, y, 10.0, false, &komma(r.stundensatz));
                s.rechts(RECHTS, y, 10.0, false, &komma(p.summe));
            }
            y += 13.0;
        }
        y += 5.0;
    }

    // Summen und Zahlungshinweis bleiben zusammen auf einer Seite.
    if y + 125.0 > UNTEN {
        s.seiten.push(vec![]);
        y = 62.0;
    }
    s.push(Element::Linie { y: y - 6.0 });
    y += 12.0;
    if let Some(satz) = r.mwst {
        for (k, v) in [("Netto".to_string(), r.netto()), (format!("zzgl. {satz} % USt."), r.steuer())] {
            s.rechts(SP_SATZ, y, 10.0, false, &k);
            s.rechts(RECHTS, y, 10.0, false, &komma(v));
            y += 16.0;
        }
    }
    s.rechts(SP_SATZ, y, 11.5, true, "Gesamt €");
    s.rechts(RECHTS, y, 11.5, true, &komma(r.brutto()));
    y += 32.0;
    if r.mwst.is_none() {
        s.text(LINKS, y, 10.0, false, &format!("{KLEINUNTERNEHMER}."));
        y += 18.0;
    }
    s.text(LINKS, y, 10.0, false, &format!("Bitte überweisen Sie {} € bis zum {}", komma(r.brutto()), d(r.faellig)));
    s.text(LINKS, y + 14.0, 10.0, false, &format!("mit dem Verwendungszweck {} auf das unten genannte Konto.", r.nummer));

    // Fußzeile auf jeder Seite
    let anzahl = s.seiten.len();
    let steuer = [
        r.ich.ust_id.as_ref().map(|u| format!("USt-IdNr. {u}")),
        r.steuernummer.as_ref().map(|n| format!("Steuernummer {n}")),
    ];
    let spalten: [Vec<String>; 3] = [
        vec![r.ich.name.clone(), r.ich.strasse.clone(), ort(&r.ich)],
        vec![r.telefon.clone(), r.ich.email.clone()],
        [Some(format!("IBAN {}", vierer(&r.iban))), r.bic.as_ref().map(|b| format!("BIC {b}"))]
            .into_iter()
            .chain(steuer)
            .flatten()
            .collect(),
    ];
    let fertig = std::mem::take(&mut s.seiten);
    for (i, seite) in fertig.into_iter().enumerate() {
        s.seiten.push(seite);
        s.push(Element::Linie { y: HOEHE - 82.0 });
        for (x, zeilen) in [LINKS, 235.0, 375.0].into_iter().zip(&spalten) {
            for (j, z) in zeilen.iter().enumerate() {
                s.klein(x, HOEHE - 68.0 + j as f32 * 11.0, z);
            }
        }
        if anzahl > 1 {
            s.klein(LINKS, HOEHE - 24.0, &format!("Seite {} von {anzahl}", i + 1));
        }
    }

    // Ein Kästchen statt eines Zeichens wäre auf einer Rechnung peinlich und in PDF/A unzulässig.
    for e in s.seiten.iter().flatten() {
        if let Element::Text { text, .. } = e {
            if let Some(c) = text.chars().find(|c| s.normal.glyph_index(*c).is_none()) {
                bail!("Das Zeichen „{c}“ in „{text}“ kann die Rechnungsschrift nicht darstellen");
            }
        }
    }
    Ok(s.seiten)
}

fn vierer(s: &str) -> String {
    s.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(" ")
}

/// PNG oder JPG, erkannt am Dateiinhalt. Ohne Interpolation, weil PDF/A sie verbietet.
pub fn logo_laden(daten: Vec<u8>) -> Result<Image> {
    let png = daten.starts_with(b"\x89PNG");
    let bild = if png { Image::from_png(daten.into(), false) } else { Image::from_jpeg(daten.into(), false) };
    bild.map_err(|e| anyhow!("Logo ist kein lesbares PNG oder JPG: {e}"))
}

pub fn erzeugen(r: &Rechnung, logo: Option<Image>, jetzt: &ZonedDateTime) -> Result<Vec<u8>> {
    let normal = Font::new(NORMAL.to_vec().into(), 0).context("Schrift defekt")?;
    let fett = Font::new(FETT.to_vec().into(), 0).context("Schrift defekt")?;
    let konfig = ConfigurationBuilder::new()
        .with_archival_validator(Archival::A3_B)
        .finish()
        .map_err(|e| anyhow!("PDF/A-Konfiguration: {e:?}"))?;
    let mut doc = Document::new_with(SerializeSettings { configuration: konfig, ..Default::default() });

    for (nr, seite) in setzen(r)?.into_iter().enumerate() {
        let mut page = doc.start_page_with(PageSettings::from_wh(BREITE, HOEHE).unwrap());
        let mut f = page.surface();
        if let (0, Some(bild)) = (nr, &logo) {
            let (b, h) = bild.size();
            let faktor = (150.0 / b as f32).min(70.0 / h as f32);
            let (b, h) = (b as f32 * faktor, h as f32 * faktor);
            f.push_transform(&Transform::from_translate(RECHTS - b, 45.0));
            f.draw_image(bild.clone(), Size::from_wh(b, h).context("Logo ist leer")?);
            f.pop();
        }
        for e in seite {
            match e {
                Element::Text { x, y, pt, fett: ist_fett, grau, text } => {
                    let g = if grau { 90 } else { 20 };
                    f.set_stroke(None);
                    f.set_fill(Some(Fill { paint: rgb::Color::new(g, g, g).into(), ..Default::default() }));
                    let schrift = if ist_fett { &fett } else { &normal };
                    f.draw_text(Point::from_xy(x, y), schrift.clone(), pt, &text, false, TextDirection::LeftToRight);
                }
                Element::Linie { y } => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(LINKS, y);
                    pb.line_to(RECHTS, y);
                    f.set_fill(None);
                    f.set_stroke(Some(Stroke { paint: rgb::Color::new(170, 170, 170).into(), width: 0.6, ..Default::default() }));
                    f.draw_path(&pb.finish().unwrap());
                }
            }
        }
        f.finish();
        page.finish();
    }

    let utc = jetzt.with_time_zone(jiff::tz::TimeZone::UTC);
    let zeit = DateTime::new(utc.year() as u16)
        .month(utc.month() as u8)
        .day(utc.day() as u8)
        .hour(utc.hour() as u8)
        .minute(utc.minute() as u8)
        .second(utc.second() as u8)
        .utc_offset_hour(0)
        .utc_offset_minute(0);
    doc.set_metadata(
        Metadata::new()
            .title(format!("Rechnung {}", r.nummer))
            .authors(vec![r.ich.name.clone()])
            .language("de".into())
            .creator("stempel".into())
            .creation_date(zeit),
    );
    doc.embed_file(EmbeddedFile {
        path: "factur-x.xml".into(),
        mime_type: MimeType::new("text/xml"),
        description: Some("Rechnungsdaten im Format ZUGFeRD/Factur-X".into()),
        association_kind: AssociationKind::Alternative,
        data: r.xml(Profil::Zugferd).into_bytes().into(),
        modification_date: Some(zeit),
        compress: None,
        location: None,
    })
    .context("XML ließ sich nicht einbetten")?;
    let pdf = doc.finish().map_err(|e| anyhow!("PDF: {e:?}"))?;
    zugferd_metadaten(&pdf)
}

/// krilla kennt die ZUGFeRD-Angaben nicht, deshalb kommen sie nachträglich in die XMP-Metadaten.
fn zugferd_metadaten(pdf: &[u8]) -> Result<Vec<u8>> {
    let mut doc = lopdf::Document::load_mem(pdf)?;
    let id = doc.catalog()?.get(b"Metadata")?.as_reference()?;
    let strom = doc.get_object_mut(id)?.as_stream_mut()?;
    let xmp = String::from_utf8(strom.get_plain_content()?)?;

    let felder: String = [
        ("DocumentFileName", "Name der eingebetteten XML-Datei"),
        ("DocumentType", "Art des Dokuments"),
        ("Version", "Version des Standards"),
        ("ConformanceLevel", "Profil des Standards"),
    ]
    .iter()
    .map(|(n, b)| {
        format!(
            "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{n}</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType>\
<pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>{b}</pdfaProperty:description></rdf:li>"
        )
    })
    .collect();
    let schema = format!(
        "<rdf:li xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\" rdf:parseType=\"Resource\">\
<pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>\
<pdfaSchema:namespaceURI>urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#</pdfaSchema:namespaceURI>\
<pdfaSchema:prefix>fx</pdfaSchema:prefix><pdfaSchema:property><rdf:Seq>{felder}</rdf:Seq></pdfaSchema:property></rdf:li>"
    );
    let werte = "<rdf:Description rdf:about=\"\" xmlns:fx=\"urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#\">\
<fx:DocumentType>INVOICE</fx:DocumentType><fx:DocumentFileName>factur-x.xml</fx:DocumentFileName>\
<fx:Version>1.0</fx:Version><fx:ConformanceLevel>EN 16931</fx:ConformanceLevel></rdf:Description>";

    // PDF/A erlaubt nur eine Schema-Liste; krilla legt sie bereits an.
    let liste = "</rdf:Bag></pdfaExtension:schemas>";
    if xmp.matches(liste).count() != 1 || xmp.matches("</rdf:RDF>").count() != 1 {
        bail!("Unerwarteter Aufbau der XMP-Metadaten");
    }
    let xmp = xmp.replace(liste, &format!("{schema}{liste}")).replace("</rdf:RDF>", &format!("{werte}</rdf:RDF>"));
    strom.set_plain_content(xmp.into_bytes());
    let mut aus = Vec::new();
    doc.save_to(&mut aus)?;
    Ok(aus)
}

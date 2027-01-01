//! Kleine Oberfläche im Terminal. Jede Aktion läuft über `ausfuehren`, genau wie bei CLI und MCP.
//! Die Dateien werden jede Sekunde neu gelesen, damit Änderungen von außen sofort sichtbar sind.

use crate::datei::{Eintrag, Projekt};
use crate::monat::Bereich;
use crate::{ausfuehren, hm, jetzt, Befehl, Ordner, Wann};
use anyhow::{bail, Result};
use jiff::civil::DateTime;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;
use std::io::IsTerminal;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Frage {
    Aufgabe,
    PauseVor,
    Projekt,
}

enum Modus {
    Normal,
    Eingabe(Frage, String),
    Projekte(usize),
}

enum Aktion {
    Nichts,
    Ende,
    Los(Befehl),
}

struct App {
    /// Mit `-p` gewähltes Projekt; sonst gilt das aktive.
    name: Option<String>,
    projekt: Option<Projekt>,
    namen: Vec<String>,
    /// Zuletzt benutzte zuerst, mit den Minuten im laufenden Monat.
    aufgaben: Vec<(String, i64)>,
    wahl: usize,
    modus: Modus,
    meldung: Option<Result<String, String>>,
    gemeldet: Instant,
    ladefehler: Option<String>,
}

pub fn starten(name: Option<String>) -> Result<()> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("Die Oberfläche braucht ein Terminal");
    }
    let mut app = App::neu(name);
    let mut terminal = ratatui::try_init()?;
    let ergebnis = (|| loop {
        app.laden();
        app.meldung_verfallen();
        terminal.draw(|f| app.zeichnen(f, jetzt()))?;
        if !event::poll(Duration::from_secs(1))? {
            continue;
        }
        let Event::Key(taste) = event::read()? else { continue };
        match app.taste(taste) {
            Aktion::Nichts => {}
            Aktion::Ende => return Ok(()),
            Aktion::Los(befehl) => {
                let editor = matches!(befehl, Befehl::Edit);
                if editor {
                    ratatui::try_restore()?;
                }
                app.ausfuehren(befehl);
                if editor {
                    terminal = ratatui::try_init()?;
                    terminal.clear()?;
                }
            }
        }
    })();
    ratatui::restore();
    ergebnis
}

impl App {
    fn neu(name: Option<String>) -> Self {
        Self {
            name,
            projekt: None,
            namen: vec![],
            aufgaben: vec![],
            wahl: 0,
            modus: Modus::Normal,
            meldung: None,
            gemeldet: Instant::now(),
            ladefehler: None,
        }
    }

    fn laden(&mut self) {
        let neu = (|| {
            let ordner = Ordner::finden()?;
            self.namen = ordner.namen()?;
            if self.namen.is_empty() { Ok(None) } else { ordner.laden(&self.name).map(Some) }
        })();
        match neu {
            Ok(p) => {
                self.ladefehler = None;
                self.setzen(p, jetzt());
            }
            Err(e) => self.ladefehler = Some(format!("{e:#}")),
        }
    }

    /// Die Auswahl bleibt auf derselben Aufgabe, auch wenn sie in der Liste wandert.
    fn setzen(&mut self, projekt: Option<Projekt>, jetzt: DateTime) {
        let vorher = self.aufgaben.get(self.wahl).map(|(a, _)| a.clone());
        self.aufgaben = projekt.as_ref().map(|p| aufgaben(p, jetzt)).unwrap_or_default();
        self.wahl = vorher.and_then(|v| self.aufgaben.iter().position(|(a, _)| *a == v)).unwrap_or(0);
        self.projekt = projekt;
    }

    fn ausfuehren(&mut self, befehl: Befehl) {
        let wechsel = matches!(befehl, Befehl::Projekt { .. } | Befehl::Neu { .. });
        let ergebnis = ausfuehren(befehl, self.name.clone());
        if ergebnis.is_ok() {
            self.modus = Modus::Normal;
            if wechsel {
                self.name = None;
            }
        }
        self.gemeldet = Instant::now();
        self.meldung = Some(ergebnis.map(|m| m.replace('\n', " · ")).map_err(|e| format!("{e:#}")));
    }

    /// Erfolgsmeldungen verschwinden, sonst widersprechen sie bald dem, was von außen geändert wurde.
    fn meldung_verfallen(&mut self) {
        if matches!(self.meldung, Some(Ok(_))) && self.gemeldet.elapsed() > Duration::from_secs(4) {
            self.meldung = None;
        }
    }

    fn taste(&mut self, t: KeyEvent) -> Aktion {
        if t.kind == KeyEventKind::Release {
            return Aktion::Nichts;
        }
        let strg = t.modifiers.contains(KeyModifiers::CONTROL);
        if strg && t.code == KeyCode::Char('c') {
            return Aktion::Ende;
        }
        self.meldung = None;
        let sofort = || Wann { vor: None, um: None };
        match &mut self.modus {
            Modus::Eingabe(frage, text) => match t.code {
                KeyCode::Esc => self.modus = Modus::Normal,
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Char(c) if !strg => text.push(c),
                KeyCode::Enter if !text.trim().is_empty() => {
                    let text = text.trim().to_string();
                    return Aktion::Los(match frage {
                        Frage::Aufgabe => Befehl::Start { aufgabe: vec![text], wann: sofort() },
                        Frage::PauseVor => Befehl::Pause { wann: Wann { vor: Some(text), um: None } },
                        Frage::Projekt => Befehl::Neu { name: text },
                    });
                }
                _ => {}
            },
            Modus::Projekte(i) => match t.code {
                KeyCode::Esc | KeyCode::Char('q' | 'p') => self.modus = Modus::Normal,
                KeyCode::Down | KeyCode::Char('j') => *i = (*i + 1).min(self.namen.len().saturating_sub(1)),
                KeyCode::Up | KeyCode::Char('k') => *i = i.saturating_sub(1),
                KeyCode::Char('n') => self.modus = Modus::Eingabe(Frage::Projekt, String::new()),
                KeyCode::Enter => {
                    if let Some(name) = self.namen.get(*i) {
                        return Aktion::Los(Befehl::Projekt { name: Some(name.clone()) });
                    }
                }
                _ => {}
            },
            Modus::Normal => match t.code {
                KeyCode::Char('q') => return Aktion::Ende,
                KeyCode::Down | KeyCode::Char('j') => self.wahl = (self.wahl + 1).min(self.aufgaben.len().saturating_sub(1)),
                KeyCode::Up | KeyCode::Char('k') => self.wahl = self.wahl.saturating_sub(1),
                KeyCode::Char('p') if self.namen.is_empty() => self.modus = Modus::Eingabe(Frage::Projekt, String::new()),
                KeyCode::Char('p') => {
                    let aktiv = self.projekt.as_ref().map(Projekt::name);
                    self.modus = Modus::Projekte(self.namen.iter().position(|n| Some(n) == aktiv.as_ref()).unwrap_or(0));
                }
                // Auch bei einer kaputten Datei: Im Editor lässt sie sich reparieren.
                KeyCode::Char('e') => return Aktion::Los(Befehl::Edit),
                KeyCode::Char('n') if self.projekt.is_some() => self.modus = Modus::Eingabe(Frage::Aufgabe, String::new()),
                KeyCode::Char('v') if self.laufend().is_some() => self.modus = Modus::Eingabe(Frage::PauseVor, String::new()),
                KeyCode::Char(' ') if self.projekt.is_some() => {
                    return Aktion::Los(match self.laufend() {
                        Some(_) => Befehl::Pause { wann: sofort() },
                        None => Befehl::Weiter { wann: sofort() },
                    });
                }
                KeyCode::Enter => {
                    if let Some((a, _)) = self.aufgaben.get(self.wahl) {
                        // Sonst entstünde bei jedem Enter ein neuer Eintrag für dieselbe Aufgabe.
                        if self.laufend().is_some_and(|e| e.aufgabe == *a) {
                            self.gemeldet = Instant::now();
                            self.meldung = Some(Ok(format!("„{a}“ läuft schon")));
                        } else {
                            return Aktion::Los(Befehl::Start { aufgabe: vec![a.clone()], wann: sofort() });
                        }
                    }
                }
                _ => {}
            },
        }
        Aktion::Nichts
    }

    fn laufend(&self) -> Option<&Eintrag> {
        self.projekt.as_ref()?.laufend()
    }

    fn zeichnen(&self, f: &mut Frame, jetzt: DateTime) {
        let [kopf, mitte, meldung, hilfe] =
            Layout::vertical([Constraint::Length(4), Constraint::Min(3), Constraint::Length(1), Constraint::Length(1)])
                .areas(f.area());
        self.kopf(f, kopf, jetzt);
        // In schmalen Fenstern zählt die Aufgabenliste.
        if mitte.width >= 70 {
            let [links, rechts] = Layout::horizontal([Constraint::Percentage(50); 2]).areas(mitte);
            self.aufgabenliste(f, links);
            self.heute(f, rechts, jetzt);
        } else {
            self.aufgabenliste(f, mitte);
        }
        self.meldungszeile(f, meldung);
        let tasten = match self.modus {
            Modus::Normal => "↵ Start  Leer Pause/Weiter  v Pause vor…  n Neu  p Projekt  e Editor  q Ende",
            Modus::Eingabe(..) => "↵ Übernehmen  Esc Abbrechen",
            Modus::Projekte(_) => "↵ Wechseln  n Neues Projekt  Esc Abbrechen",
        };
        f.render_widget(Line::from(format!(" {tasten}")).dim(), hilfe);
        if let Modus::Projekte(i) = self.modus {
            self.projektliste(f, mitte, i);
        }
    }

    fn kopf(&self, f: &mut Frame, flaeche: Rect, jetzt: DateTime) {
        let Some(p) = &self.projekt else {
            let text = if self.namen.is_empty() { "Noch kein Projekt. Mit p legst du eins an." } else { "Kein Projekt geladen" };
            return f.render_widget(Paragraph::new(text).block(Block::bordered().title(" stempel ")), flaeche);
        };
        let lage = match (p.laufend(), p.eintraege.last()) {
            (Some(e), _) => Line::from(vec![
                "● ".green(),
                e.aufgabe.clone().bold(),
                format!("  {}", zeit(e, jetzt)).green(),
                format!("  seit {}", seit(e.start, jetzt)).dim(),
            ]),
            (None, Some((_, e))) => Line::from(vec![
                "‖ Pause".yellow(),
                format!("  seit {}, zuletzt {}", seit(e.ende.unwrap_or(jetzt), jetzt), e.aufgabe).dim(),
            ]),
            (None, None) => Line::from("Noch nichts erfasst. Mit n startest du eine Aufgabe."),
        };
        let heute = summe(p, Bereich { von: Some(jetzt.date()), bis: Some(jetzt.date()), ist_monat: false }, jetzt);
        let monat = summe(p, Bereich::monat(jetzt.date()), jetzt);
        let summen = Line::from(format!("Heute {}   Monat {}", hm(heute), hm(monat)));
        let titel = format!(" {} ", p.name());
        f.render_widget(Paragraph::new(vec![lage, summen]).block(Block::bordered().title(titel.bold())), flaeche);
    }

    fn aufgabenliste(&self, f: &mut Frame, flaeche: Rect) {
        let laeuft = self.laufend().map(|e| e.aufgabe.as_str());
        let zeilen = self.aufgaben.iter().map(|(a, m)| {
            let punkt = if laeuft == Some(a) { "● ".green() } else { Span::raw("  ") };
            ListItem::new(Line::from(vec![format!("{:>9}  ", hm(*m)).dim(), punkt, Span::raw(a.as_str())]))
        });
        let liste = List::new(zeilen)
            .block(Block::bordered().title(" Aufgaben (Stunden im Monat) "))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        let mut zustand = ListState::default().with_selected((!self.aufgaben.is_empty()).then_some(self.wahl));
        f.render_stateful_widget(liste, flaeche, &mut zustand);
    }

    fn heute(&self, f: &mut Frame, flaeche: Rect, jetzt: DateTime) {
        let mut zeilen: Vec<Line> = vec![];
        for (_, e) in self.projekt.iter().flat_map(|p| &p.eintraege) {
            if e.start.date() == jetzt.date() {
                let ende = e.ende.map_or("…    ".into(), |x| x.strftime("%H:%M").to_string());
                zeilen.push(Line::from(vec![
                    format!("{}–{ende} {:>8}  ", e.start.strftime("%H:%M"), zeit(e, jetzt)).dim(),
                    Span::raw(e.aufgabe.as_str()),
                ]));
            }
        }
        // Passt nicht alles hinein, sind die neuesten Einträge wichtiger.
        let zu_viel = zeilen.len().saturating_sub(flaeche.height.saturating_sub(2) as usize);
        zeilen.drain(..zu_viel);
        f.render_widget(Paragraph::new(zeilen).block(Block::bordered().title(" Heute ")), flaeche);
    }

    fn meldungszeile(&self, f: &mut Frame, flaeche: Rect) {
        let fehler = |t: &str| Line::from(format!(" {t}")).style(Color::Red);
        let zeile = match (&self.meldung, &self.modus, &self.ladefehler) {
            (Some(Err(e)), ..) => fehler(e),
            (_, Modus::Eingabe(frage, text), _) => {
                let frage = match frage {
                    Frage::Aufgabe => "Neue Aufgabe",
                    Frage::PauseVor => "Pause seit wie lange? (15m, 1h30)",
                    Frage::Projekt => "Name des neuen Projekts",
                };
                Line::from(vec![format!(" {frage}: ").yellow(), Span::raw(text.as_str()), "█".into()])
            }
            (_, _, Some(e)) => fehler(e),
            (Some(Ok(m)), ..) => Line::from(format!(" {m}")).green(),
            _ => Line::default(),
        };
        f.render_widget(zeile, flaeche);
    }

    fn projektliste(&self, f: &mut Frame, mitte: Rect, wahl: usize) {
        let flaeche = mitte.centered(Constraint::Length(40), Constraint::Length(self.namen.len() as u16 + 2));
        let liste = List::new(self.namen.iter().map(String::as_str))
            .block(Block::bordered().title(" Projekt wechseln "))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        f.render_widget(Clear, flaeche);
        f.render_stateful_widget(liste, flaeche, &mut ListState::default().with_selected(Some(wahl)));
    }
}

fn zeit(e: &Eintrag, jetzt: DateTime) -> String {
    e.minuten(jetzt).map_or("?".into(), hm)
}

/// Uhrzeit, bei einem anderen Tag mit Datum davor.
fn seit(t: DateTime, jetzt: DateTime) -> String {
    t.strftime(if t.date() == jetzt.date() { "%H:%M" } else { "%d.%m. %H:%M" }).to_string()
}

fn summe(p: &Projekt, bereich: Bereich, jetzt: DateTime) -> i64 {
    p.eintraege.iter().filter(|(_, e)| bereich.passt(e.start.date())).filter_map(|(_, e)| e.minuten(jetzt).ok()).sum()
}

fn aufgaben(p: &Projekt, jetzt: DateTime) -> Vec<(String, i64)> {
    let monat = Bereich::monat(jetzt.date());
    let mut liste: Vec<(String, i64)> = vec![];
    for (_, e) in p.eintraege.iter().rev() {
        let m = if monat.passt(e.start.date()) { e.minuten(jetzt).unwrap_or(0) } else { 0 };
        match liste.iter_mut().find(|(a, _)| *a == e.aufgabe) {
            Some((_, summe)) => *summe += m,
            None => liste.push((e.aufgabe.clone(), m)),
        }
    }
    liste
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    const JETZT: &str = "2027-02-03T12:00";

    fn app(zeiten: &[&str]) -> App {
        let eintraege = zeiten.iter().enumerate().map(|(i, z)| (i, Eintrag::lesen(z).unwrap())).collect();
        let mut app = App::neu(None);
        app.namen = vec!["andere".into(), "relaunch".into()];
        app.setzen(Some(Projekt { pfad: "relaunch.zeit".into(), zeilen: vec![], eintraege }), JETZT.parse().unwrap());
        app
    }
    fn druecken(app: &mut App, tasten: &str) -> Aktion {
        let mut letzte = Aktion::Nichts;
        for c in tasten.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                '\x08' => KeyCode::Backspace,
                c => KeyCode::Char(c),
            };
            letzte = app.taste(code.into());
        }
        letzte
    }
    fn bild(app: &App, breite: u16, hoehe: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(breite, hoehe)).unwrap();
        t.draw(|f| app.zeichnen(f, JETZT.parse().unwrap())).unwrap();
        t.backend().to_string()
    }

    const ZEITEN: [&str; 4] = [
        "2027-01-29 09:00 - 11:00  Alt",
        "2027-02-02 09:00 - 10:00  API",
        "2027-02-03 09:00 - 10:30  Login",
        "2027-02-03 11:00 -        API",
    ];

    #[test]
    fn aufgaben_neueste_zuerst_mit_monatssumme() {
        let app = app(&ZEITEN);
        assert_eq!(app.aufgaben, [("API".into(), 120), ("Login".into(), 90), ("Alt".into(), 0)]);
    }

    #[test]
    fn anzeige() {
        let app = app(&ZEITEN);
        let b = bild(&app, 100, 14);
        for s in ["● API  1:00 h  seit 11:00", "Heute 2:30 h   Monat 3:30 h", "09:00–10:30   1:30 h  Login"] {
            assert!(b.contains(s), "{s} fehlt in\n{b}");
        }
        for (breite, hoehe) in [(40, 10), (10, 3), (1, 1)] {
            bild(&app, breite, hoehe);
        }
    }

    #[test]
    fn tasten() {
        let mut a = app(&ZEITEN);
        assert!(matches!(druecken(&mut a, " "), Aktion::Los(Befehl::Pause { .. })));
        assert!(matches!(druecken(&mut a, "\n"), Aktion::Nichts), "API läuft schon");
        assert!(matches!(druecken(&mut a, "j\n"), Aktion::Los(Befehl::Start { aufgabe, .. }) if aufgabe == ["Login"]));
        assert!(matches!(druecken(&mut a, "v15x\x08m\n"), Aktion::Los(Befehl::Pause { wann }) if wann.vor.as_deref() == Some("15m")));
        assert!(matches!(druecken(&mut a, "\x1bnq p\n"), Aktion::Los(Befehl::Start { aufgabe, .. }) if aufgabe == ["q p"]));
        assert!(matches!(druecken(&mut a, "\x1bpk\n"), Aktion::Los(Befehl::Projekt { name }) if name.as_deref() == Some("andere")));
        assert!(matches!(druecken(&mut a, "\x1bq"), Aktion::Ende));
        let mut b = app(&ZEITEN[..3]);
        assert!(matches!(druecken(&mut b, " "), Aktion::Los(Befehl::Weiter { .. })));
    }

    #[test]
    fn auswahl_folgt_der_aufgabe() {
        let mut a = app(&ZEITEN[..3]);
        druecken(&mut a, "j");
        assert_eq!(a.aufgaben[a.wahl].0, "API");
        let p = app(&ZEITEN).projekt;
        a.setzen(p, JETZT.parse().unwrap());
        assert_eq!((a.wahl, a.aufgaben[a.wahl].0.as_str()), (0, "API"));
    }
}

//! MCP-Server über stdio. Jedes Werkzeug führt denselben Befehl aus wie das CLI.

use crate::{ausfuehren, Befehl, Wann, Zeitraum};
use anyhow::Result;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use serde::Deserialize;

struct Server;

type Antwort = Result<String, String>;

fn los(b: Befehl) -> Antwort {
    ausfuehren(b, None).map_err(|e| format!("{e:#}"))
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Zeitpunkt {
    /// Vor wie vielen Minuten, z. B. 15 für „vor 15 Minuten“. Weglassen für jetzt.
    vor_minuten: Option<u32>,
    /// Alternativ die Uhrzeit heute als HH:MM, z. B. 14:30
    um: Option<String>,
}

impl From<Zeitpunkt> for Wann {
    fn from(z: Zeitpunkt) -> Self {
        // Manche Modelle füllen ungenutzte Felder mit 0 oder "".
        let um = z.um.filter(|u| !u.trim().is_empty());
        let vor = z.vor_minuten.filter(|m| *m > 0).map(|m| m.to_string());
        Wann { vor, um }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Start {
    /// Name der Aufgabe, so wie der Nutzer sie nennt
    aufgabe: String,
    #[serde(flatten)]
    wann: Zeitpunkt,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Monat {
    /// Monat, z. B. „januar“, „januar 2026“ oder „2027-01“
    monat: Option<String>,
}

impl From<Monat> for Zeitraum {
    fn from(m: Monat) -> Self {
        Zeitraum { monat: m.monat.filter(|m| !m.trim().is_empty()).into_iter().collect(), von: None, bis: None }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Name {
    /// Projektname; weglassen, um alle Projekte aufzulisten
    name: Option<String>,
}

#[tool_router]
impl Server {
    #[tool(description = "Startet eine Aufgabe. Eine laufende Aufgabe wird dabei beendet.")]
    fn start(&self, Parameters(p): Parameters<Start>) -> Antwort {
        los(Befehl::Start { aufgabe: vec![p.aufgabe], wann: p.wann.into() })
    }

    #[tool(description = "Hält die laufende Aufgabe an (Pause, Stopp, Feierabend), auch rückwirkend.")]
    fn pause(&self, Parameters(p): Parameters<Zeitpunkt>) -> Antwort {
        los(Befehl::Pause { wann: p.into() })
    }

    #[tool(description = "Setzt die zuletzt angehaltene Aufgabe fort.")]
    fn weiter(&self, Parameters(p): Parameters<Zeitpunkt>) -> Antwort {
        los(Befehl::Weiter { wann: p.into() })
    }

    #[tool(description = "Zeigt, welche Aufgabe gerade läuft und wie viel heute gearbeitet wurde.")]
    fn status(&self) -> Antwort {
        los(Befehl::Status)
    }

    #[tool(description = "Listet erfasste Zeiten und Summen auf, alle oder nur die eines Monats.")]
    fn liste(&self, Parameters(p): Parameters<Monat>) -> Antwort {
        los(Befehl::Liste { zeitraum: p.into() })
    }

    #[tool(description = "Listet die Projekte auf oder wechselt das aktive Projekt.")]
    fn projekt(&self, Parameters(p): Parameters<Name>) -> Antwort {
        los(Befehl::Projekt { name: p.name.filter(|n| !n.trim().is_empty()) })
    }

    #[tool(description = "Erstellt die Rechnung für einen Monat, ohne Angabe für den Vormonat. \
Markiert die Zeiten als abgerechnet, deshalb nur auf ausdrücklichen Wunsch des Nutzers verwenden.")]
    fn rechnung(&self, Parameters(p): Parameters<Monat>) -> Antwort {
        los(Befehl::Rechnung { zeitraum: p.into(), nummer: None })
    }
}

#[tool_handler(
    name = "stempel",
    instructions = "Zeiterfassung eines Freelancers. Es läuft höchstens eine Aufgabe. \
Bei Angaben wie „Pause vor 15 Minuten“ vor_minuten setzen, nicht selbst eine Uhrzeit ausrechnen."
)]
impl ServerHandler for Server {}

pub fn starten() -> Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        Server.serve(rmcp::transport::stdio()).await?.waiting().await?;
        Ok(())
    })
}

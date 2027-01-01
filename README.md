# stempel

Zeiterfassung im Terminal. Eine Textdatei pro Projekt, immer nur ein laufender Timer, Rechnung als ZUGFeRD-PDF und XRechnung-XML.

    cargo install --git https://github.com/Th3Link/stempel    # oder im Quellordner: cargo install --path .

    stempel neu relaunch            # Projekt anlegen und aktivieren
    stempel config                  # Absender, Rechnungskopf, Nummern (stempel.toml)
    stempel edit                    # Kunde, Stundensatz und Zeiten des Projekts

    stempel start API bauen
    stempel pause --vor 15m         # oder --um 14:30
    stempel weiter
    stempel                         # was läuft?
    stempel liste januar
    stempel projekt relaunch        # Projekt wechseln
    stempel tui                     # dasselbe als kleine Oberfläche

    stempel rechnung                # Vormonat abrechnen
    stempel rechnung januar         # oder 1, 2027-01, „januar 2026“
    stempel rechnung --von 2027-01-01 --bis 2027-01-15

Ohne Jahr ist immer der letzte solche Monat gemeint: „Dezember“ im Januar heißt Dezember des Vorjahres.

Eine Beispielrechnung mit passender `stempel.toml` und Projektdatei liegt in [beispiel](beispiel).

## TUI

| Taste | Wirkung |
| --- | --- |
| ↑ ↓ oder k j | Aufgabe wählen |
| Enter | gewählte Aufgabe starten, eine laufende wird beendet |
| Leertaste | Pause, danach weiter |
| v | rückwirkend pausieren, z. B. `15m` |
| n | neue Aufgabe starten |
| p | Projekt wechseln oder mit n anlegen |
| e | Projektdatei im Editor öffnen |
| q | beenden; eine laufende Aufgabe läuft weiter |

Änderungen von außen, etwa über MCP oder in einem anderen Terminal, erscheinen nach spätestens einer Sekunde.

## Dateien

Alles liegt in `~/stempel` (änderbar über `STEMPEL_DIR`): `stempel.toml`, je Projekt eine `.zeit`-Datei und fertige Rechnungen in `rechnungen/`.

    [zeiten]
    2027-01-04 09:00 - 10:30  Startseite  [RE-2027-001]
    2027-01-04 10:45 -        API bauen

Ohne Ende läuft der Eintrag noch. Liegt das Ende vor dem Start, ging es über Mitternacht; die Zeit zählt zum Starttag.
Die Nummer in Klammern setzt `rechnung`, damit keine Zeit doppelt abgerechnet wird.

Rechnungsnummern zählen über alle Projekte hoch. Gab es dieses Jahr schon Rechnungen aus einem anderen Programm,
einmal mit `--nummer RE-2027-008` weitermachen, danach geht es automatisch bei 009 weiter.
Zum Neuerstellen PDF und XML löschen und denselben Monat mit `--nummer` der alten Rechnung abrechnen.

## MCP

`stempel mcp` ist ein MCP-Server über stdio mit den Werkzeugen start, pause, weiter, status, liste, projekt und rechnung.
Für llama-server zum Beispiel als `mcp.json`, gestartet mit `--mcp-servers-config mcp.json`:

    { "mcpServers": { "stempel": { "command": "stempel", "args": ["mcp"] } } }

## Noch nicht unterstützt

Kunden im Ausland mit Reverse Charge, Gutschriften und Stornos.

## Lizenz

[AGPL-3.0-only](LICENSE). Die Liberation-Schriften in `assets/` stehen unter ihrer [eigenen Lizenz](assets/LICENSE-LiberationSans).

# Lemon

Native Windows-App in Rust mit GPUI. Lemon verwendet Windows Media Foundation und Windows.Media.Editing für die Vorschau und den MP4-Export. Für die Standardfunktionen sind weder ein Webserver noch FFmpeg erforderlich.

## Dein erster Schnitt

1. Öffne `dist\Lemon.exe`. Über das Ordnersymbol neben **Projects** legst du ein Projekt an. **New chat** erstellt einen weiteren Chat im aktiven Projekt.
2. Ziehe ein oder mehrere Videos ins Fenster oder nutze **Strg+O**. Die **Library** gehört zum Projekt. Ein Rechtsklick auf das Vorschaubild öffnet die Aktionen für den aktuellen Schnitt und für einen neuen Chat.
3. Ziehe einen Clip auf die Timeline, um ihn anzuhängen. Ziehe ihn direkt auf die Videovorschau, um ihn ab der aktuellen Position als Bild-in-Bild einzublenden. Auf der zweiten Videospur kannst du den Clip verschieben. Über das Kontextmenü lässt er sich auf die Auswahl kürzen oder aus der Spur entfernen.
4. Markiere mit der Maus einen Zeitbereich. Per Rechtsklick kannst du nur die Auswahl behalten oder sie herausschneiden. Über die Schere teilst du einen Clip an der Abspielposition. Ziehe die entstandenen Abschnitte aufeinander, um ihre Reihenfolge zu ändern.
5. **Export** schreibt die Auswahl als MP4. Für den gesamten Schnitt entfernst du die Auswahl mit dem kleinen × bei der Bereichsdauer. Wähle einen neuen Dateinamen, da Lemon vorhandene Dateien bewahrt.

## Kreative Werkzeuge

**Edit timeline** öffnet die große Vorschau mit integrierter Wiedergabeleiste und Inspector. Wähle einen Clip in der Spur. Ziehe seine Kanten zum Kürzen oder verschiebe ihn auf der Hauptspur. Mit Strg oder Umschalt wählst du mehrere Hauptclips aus. **Snap** rastet an Schnittkanten ein. Halte Alt gedrückt, um es kurz auszuschalten. Die Hauptspur bleibt lückenlos. Rückgängig stellt gekürztes Material wieder her.

- Über **Text**, **Shape**, **Image**, **Music** und **Video layer** fügst du Ebenen an der Abspielposition ein. Im Inspector kannst du Zahlen direkt bearbeiten. Enter übernimmt die Eingabe, Esc verwirft sie. Über **On canvas** verschiebst und skalierst du das Objekt im Bild. Beim Ziehen zeigt der Rahmen die neue Position, beim Loslassen aktualisiert sich das Bild.
- Mit **Zoom at playhead** setzt du Zoomwerte zu verschiedenen Zeitpunkten. Lemon interpoliert dazwischen. Wähle für den Einstieg einer Grafik **fade**, **slide** oder **bounce**. Einblendungen beginnen unsichtbar. Gehe in der Vorschau eine halbe Sekunde weiter, um das Ergebnis zu sehen.
- Lautstärke, Geschwindigkeit, Fades, Helligkeit, Kontrast, Sättigung, Drehung und Masken sind je nach Ebene verfügbar. Bilder und Musik aus dem Inspector bleiben mit den gewählten Dateien verknüpft.
- Ein Rechtsklick auf einen Chat bietet **New variation** für einen unabhängigen Schnitt mit gemeinsam genutzten Quelldateien und leerem Chatverlauf. **Next episode** beginnt im selben Projekt mit leerer Timeline, dem bisherigen Look, verfügbaren Stilnamen und einer editierbaren Zieldauer, sofern bekannt.

## Chat und Agenten

Mit **Local tools** kannst du einfache Schnittaufträge auf Deutsch und Englisch offline ausprobieren. Importiere ein Video von mindestens fünf Sekunden und schreibe zum Beispiel

> Behalte die ersten 4 Sekunden, teile bei 2 und setze den Titel „Morgenlicht“.

Öffne **Review** unter der Antwort. Wechsle zwischen **Before** und **After**, spiele die Vorschau ab und schalte einzelne Schritte an oder aus. Die Zeiten beziehen sich jeweils auf den Schnitt nach dem vorangegangenen Schritt. **Apply selected** speichert die bisherige Fassung in der Versionshistorie und übernimmt die angehakten Änderungen. **Cancel** verwirft die Vorschau. Ein Sprung zur Abspielposition wie „Springe zu 00:03“ funktioniert direkt im Chat.

Weitere Beispiele mit Clips aus dem Projekt

- „Welche Szenen hat @1?“ zeigt die verfügbaren Analysedaten.
- „Nutze @1 und hänge @2 an, entferne Pausen und füge Untertitel hinzu.“ erstellt einen Vorschlag für zwei Clips. Für Pausen und Untertitel benötigt Lemon die lokale Analyse und passende Tonspuren.

Während der Agent antwortet, zeigt Lemon den aktuellen Arbeitsschritt und bei unterstützten Anbietern den eintreffenden Text an. Du kannst die Antwort stoppen oder in anderen Chats weiterarbeiten. Mit **Strg+F** suchst du in älteren Nachrichten. Per Rechtsklick kannst du Nachrichten kopieren oder als Entwurf wiederverwenden.

Unter **Settings → AI** kannst du die lokale Anmeldung von Codex oder Claude Code auswählen. Unter **API & local** stehen Ollama und OpenAI-kompatible Endpunkte zur Verfügung. API-Schlüssel gelten nur für die laufende Sitzung. Die Anzeige unten zeigt verfügbare Kontolimits oder die lokale Nutzung der Sitzung.

Über **Steer** oder Enter während einer laufenden Antwort brichst du die Anfrage ab und startest sie mit deiner Korrektur neu. Das kann beim Anbieter zusätzliche Nutzung verursachen. **Queue** merkt bis zu acht weitere Nachrichten für diesen Chat vor. Die nächste Nachricht startet nach einer erfolgreichen Antwort, auch wenn du den Chat wechselst. Abbruch, Fehler und Beenden der App verwerfen ausstehende Aufträge. **Clear** leert nur die Warteschlange.

Über `@` → **Edit several videos** wählst du für die nächste Nachricht bis zu acht Chats desselben Projekts aus. Alle erhalten denselben Auftrag einschließlich expliziter Referenzen und Stile beim aktuell ausgewählten Anbieter. Jeder Auftrag erhält den Verlauf und Schnitt des jeweiligen Chats. Prüfe und bestätige jeden Vorschlag separat. Jeder Chat erzeugt eine eigene Anfrage.

## Referenzen und Stile

Tippe `@` oder klicke auf das Symbol unter dem Eingabefeld. Wähle **Add reference** für ein JPEG, PNG oder Video und hinterlege eine Anweisung. Das Dropdown zeigt direkt die Videos und Dateien deiner Projektbibliothek. Tippe zum Filtern weiter und wähle einen Eintrag per Klick oder mit den Pfeiltasten und Tab. **Import media** öffnet die Dateiauswahl. Bei Videos kannst du die mittlere Abspielposition anpassen. Eine Referenz dient als Beispiel und wird nicht als Clip eingefügt. **Styles** in der Seitenleiste speichert Anweisungen mit optionalen Beispieldateien. Du kannst einen Stil aus dem aktuellen Schnitt vorschlagen lassen oder über das Lesezeichen an einer Antwort beginnen. Verwende im Entwurf `@` für Projektclips und `#` für bis zu sechs Stile. Ein Klick auf eine Zeitmarke im Entwurf springt zur Stelle oder spielt den Bereich ab.

Ein Beispiel für ein bildfähiges Modell nach dem Speichern von `#produkt` ist „Nutze @1 mit #produkt. Blende von Sekunde 1 bis 3 den Preis 29 € unten links ein und zoome im ersten Clip langsam auf 120 %.“ Mit **Local tools** kannst du lokal „Textebene 1 bis 3 slide „Hallo““ ausprobieren.

Pro Nachricht sind bis zu fünf Referenzen einschließlich der Stildateien möglich. Die Dateien bleiben lokal verknüpft. An das ausgewählte externe Modell gehen die Anweisungen, Referenznamen, Notizen, eine geschätzte Farbpalette und pro Bild eine Vorschau. Für Videos gehen drei Standbilder bei 10 %, der gewählten Stelle und 90 % sowie eine Schätzung der Szenenwechsel aus bis zu 48 Stichproben mit. Kurze Schnitte können fehlen. Für Bildauswertung ist ein bildfähiges Modell erforderlich.

## Projektwissen und Medien

Ein Rechtsklick auf das Projekt öffnet **Project memory**. Dort kannst du Vorgaben für alle Chats hinterlegen, bisherige Schnittentscheidungen ansehen und einzelne Einträge vergessen lassen.

**Was erhält der Agent?** Beim Senden erhält der gewählte Anbieter den jüngsten Chatverlauf und verfügbare Metadaten des aktiven Videos wie Dateiname, Dauer und Abspielposition. Standardmäßig kommen Projektname, Briefing, zuletzt bestätigte Änderungen, Clipnamen, Schnittzeiten und Analysezusammenfassungen hinzu. Schalte **Remember edits and include project context** aus, um den zusätzlichen Projektkontext für externe Anbieter zu deaktivieren. Explizite Verweise wie `@2` geben weiterhin die Informationen zum genannten Clip mit.

Über **+** kannst du für eine einzelne Nachricht drei Standbilder anhängen, bei 10 %, an der Abspielposition und bei 90 % der Videodauer. Dafür braucht der Anbieter ein bildfähiges Modell. Ein Transkript oder eine Notiz kannst du zuerst in den Entwurf einfügen und vor dem Senden bearbeiten.

Die lokale Analyse sucht nach Szenenwechseln, gesprochenen Abschnitten und Pausen. Sie schlägt anhand von Bildwechseln und Ton mögliche Highlights vor. Die Ergebnisse sind Schätzungen. Mit **Strg+L → Search library** findest du Videos anhand von Dateinamen, automatisch vergebenen Tags wie „Hochformat“ und bereits erkannten Wörtern. Tippe im Chat `@`, um einen Clip aus dem aktuellen Projekt einzufügen. Ein Rechtsklick auf den Clip öffnet **Analysis & proxy** mit Details und Zeitangaben.

**Activity** zeigt laufende Agenten, Analysen, Vorschaukopien und MP4-Exporte. Du kannst Aufgaben abbrechen und zu laufenden Chats springen. Mehrere Exporte können mit unterschiedlichen Dateinamen parallel laufen. Jeder verwendet den Schnitt zum Zeitpunkt des Exportstarts. Beim eingebauten Demo-Clip „Afterglow“ greift ein Abbruch erst nach dem Erzeugen des temporären Quellvideos. Lass Lemon für laufende Exporte geöffnet.

## Text, Stil und Versionen

- Über **Captions** kannst du Untertitel lokal erstellen, SRT oder WebVTT importieren und SRT ausgeben. Ziehe Blöcke in der Untertitelspur, um das Timing anzupassen. Doppelklick öffnet den Text. Leere den Text und speichere, um einen Untertitel zu entfernen.
- **Captions → Edit video by transcript** schneidet Bild und Ton. Übernimm das erkannte Transkript oder importiere Untertitel. Markiere ganze Zeilen oder klicke einen Satz an und lösche einzelne Wörter. Prüfe den Schnitt vor der Übernahme in der Vorschau. Bei Satzzeitstempeln schätzt Lemon die Wortgrenzen durch gleichmäßige Aufteilung. Korrigiere reine Schreibfehler im normalen Untertiteleditor.
- Die lokale Erkennung verwendet die installierte Windows-Sprache. Alternativ unterstützt Lemon whisper.cpp über die Umgebungsvariablen `LEMON_WHISPER_CLI` und `LEMON_WHISPER_MODEL`. Beide erwarten absolute Dateipfade.
- **… → Style & transitions** bietet drei Schriften, vier Farbvarianten und Übergänge an Clipgrenzen. Speichere Kombinationen als Stil für andere Projekte. **Opening title** fügt einen animierten Einstieg hinzu.
- **Timeline notes** enthält zeitgebundene Notizen. Klicke auf eine Zeit, um dorthin zu springen, oder auf den Text, um ihn in den Chatentwurf zu übernehmen. Rechtsklick öffnet weitere Optionen.
- **Version history** speichert benannte Schnittstände im jeweiligen Chat. Rückgängig und Wiederholen gelten für die laufende Sitzung.

## Tastatur und Fenster

| Aktion | Taste |
| --- | --- |
| Neuer Chat | Strg+N |
| Videos importieren | Strg+O |
| Bibliothek ein- oder ausblenden | Strg+L |
| Im Chat suchen | Strg+F |
| Schnitt rückgängig machen oder wiederholen | Strg+Z oder Strg+Y außerhalb der Texteingabe |
| Wiedergabe starten oder pausieren | Leertaste außerhalb der Texteingabe |
| MP4 exportieren | Strg+E |
| Inspector öffnen oder schließen | Strg+Umschalt+E |
| Im Inspector teilen oder alle Hauptclips auswählen | Strg+B oder Strg+A |
| Im Inspector 1/30 Sekunde vor oder zurück | Pfeil rechts oder links, mit Umschalt eine Sekunde |
| Einstellungen | Strg+, |
| Dialog schließen | Esc |

Ziehe die beiden Trennlinien, um die Spaltenbreiten zu ändern. Ein Doppelklick setzt die jeweilige Breite zurück. Unter **Settings → Appearance** kannst du die Oberflächenanimationen reduzieren.

## Daten und Grenzen

Lemon speichert Projekte, Chats, Schnittstände und Einstellungen unter `%LOCALAPPDATA%\Lemon\workspace.json`. Alle zwei Sekunden prüft die App Entwürfe, Abspielposition und laufende Antworten auf Änderungen. Ist die Hauptdatei beschädigt, bewahrt Lemon sie separat auf und versucht beim Start, `workspace.previous.json` zu laden. Unterbrochene Anfragen werden gekennzeichnet. Ein erneuter Versand erfordert deine Aktion.

Neue Importkopien liegen unter `%LOCALAPPDATA%\Lemon\media`. Frühere verknüpfte Dateien bleiben an ihrem bisherigen Ort. Löschaktionen entfernen nach Bestätigung die Einträge aus Lemon. Originale, lokale Videokopien und zwischengespeicherte Analysen inklusive Transkripten bleiben auf dem Datenträger. Sichere für ein Backup den gesamten Lemon-Ordner und gegebenenfalls noch verknüpfte Quelldateien.

Die Vorschau verwendet nach Möglichkeit die GPU über Direct3D 11 und wechselt bei Bedarf auf Softwaredekodierung. Bei Videos mit einer Kantenlänge über 1440 Pixeln erstellt Lemon beim Öffnen eine kleinere Vorschaukopie. Analyseergebnisse und Vorschaukopien liegen in `%LOCALAPPDATA%\Lemon\cache`. Für unveränderte Importkopien kann Lemon vorhandene Analysen auf NTFS direkt laden. Bei extern verknüpften Dateien prüft die App den Dateiinhalt. Der Export greift immer auf die Quelldateien zu.

Bei aktiviertem Projektkontext erhält der Agent auch die Namen der Projektdateien und eine begrenzte Zusammenfassung der manuellen Änderungen. Rückgängig gemachte Anpassungen fallen beim Vergleich der Schnittstände heraus. Explizit angehängte Referenzen und genannte Stile werden unabhängig von dieser Einstellung übermittelt.

Unter **Settings → Storage** siehst du die Größen von Importen, Vorschaukopien und Analysen inklusive Transkripten. **Clear cache** entfernt nach Bestätigung erkannte Cachedateien. Projektkopien und Originale bleiben erhalten. Die Dateigrößen können durch gemeinsam genutzte Daten höher sein als der tatsächliche Platzverbrauch.

Bild-in-Bild startet stumm oben rechts. Größe, Position und Ton lassen sich im Inspector anpassen. Der Export orientiert sich am ersten Clip. Komplexe Effekte werden auf der CPU berechnet, die Audiomischung benötigt temporären Speicherplatz. Bei geänderter Geschwindigkeit kann sich die Tonhöhe ändern. Vor Abschluss prüft Lemon die Auflösung, die Abweichung der Dauer (maximal 0,5 Sekunden), die Dekodierbarkeit eines Bildes und die erwartete Tonspur. Bei Änderungen während des Exports weist Lemon auf den früheren Schnittstand hin.

## Aus dem Quellcode

Mit Rust für Windows/MSVC, Visual Studio C++ Build Tools und Windows SDK im Projektverzeichnis ausführen.

```powershell
cargo build --release --locked
cargo test --locked
```

Das reguläre Build-Ergebnis liegt unter `target\release\lemon.exe`. Mit `--target-dir target/optimized` liegt es unter `target\optimized\release\lemon.exe`. Die optionalen Integrationstests verwenden `LEMON_TEST_VIDEO` für ein bewegtes MP4 mit Tonspur von mindestens drei Sekunden und `LEMON_TEST_WAV` für eine lokale Sprachaufnahme. Die CLI-Tests erfordern lokal angemeldete Anbieter. In Debug-Builds erlaubt `LEMON_TEST_WORKSPACE` eine separate JSON-Datei für Oberflächentests.

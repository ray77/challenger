//! Interface language: German or English.
//!
//! All texts in the code are written in German; `t()` returns the English
//! version when English is active. "Automatisch" follows the system language:
//! German only when the system is set to German, otherwise English.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LangSetting {
    Auto,
    German,
    English,
}

impl LangSetting {
    pub fn key(self) -> &'static str {
        match self {
            LangSetting::Auto => "auto",
            LangSetting::German => "de",
            LangSetting::English => "en",
        }
    }
    pub fn from_key(k: &str) -> Option<Self> {
        Some(match k {
            "auto" => LangSetting::Auto,
            "de" => LangSetting::German,
            "en" => LangSetting::English,
            _ => return None,
        })
    }
}

// 0 = auto, 1 = German, 2 = English
static SETTING: AtomicU8 = AtomicU8::new(0);

pub fn setting() -> LangSetting {
    match SETTING.load(Ordering::Relaxed) {
        1 => LangSetting::German,
        2 => LangSetting::English,
        _ => LangSetting::Auto,
    }
}

pub fn set(s: LangSetting) {
    SETTING.store(
        match s {
            LangSetting::Auto => 0,
            LangSetting::German => 1,
            LangSetting::English => 2,
        },
        Ordering::Relaxed,
    );
}

/// True when the operating system's language is German.
pub fn system_is_german() -> bool {
    static SYS: OnceLock<bool> = OnceLock::new();
    *SYS.get_or_init(|| {
        let loc = sys_locale::get_locale()
            .or_else(|| std::env::var("LC_ALL").ok())
            .or_else(|| std::env::var("LC_MESSAGES").ok())
            .or_else(|| std::env::var("LANG").ok())
            .unwrap_or_default()
            .to_lowercase();
        loc.starts_with("de")
    })
}

/// True when the interface is shown in English.
pub fn en() -> bool {
    match setting() {
        LangSetting::German => false,
        LangSetting::English => true,
        LangSetting::Auto => !system_is_german(),
    }
}

/// English text of a German one, whatever the language setting (tests).
#[cfg(test)]
pub fn english(de: &str) -> &str {
    dict().get(de).copied().unwrap_or(de)
}

/// Translate a fixed German text.
pub fn t(de: &'static str) -> &'static str {
    if !en() {
        return de;
    }
    dict().get(de).copied().unwrap_or(de)
}

/// Translate a German template and fill in its `{}` placeholders in order.
pub fn tf(de: &'static str, args: &[&dyn Display]) -> String {
    let tmpl = t(de);
    let mut out = String::with_capacity(tmpl.len() + 16);
    let mut it = args.iter();
    let mut rest = tmpl;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

fn dict() -> &'static HashMap<&'static str, &'static str> {
    static D: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    D.get_or_init(|| PAIRS.iter().copied().collect())
}

const PAIRS: &[(&str, &str)] = &[
    // Places
    ("Schnellzugriff", "Quick access"),
    ("Dieser Rechner", "This Computer"),
    ("Senden an", "Send to"),
    ("Umbenennen rückgängig", "Undo rename"),
    ("Festplattenvollzugriff …", "Full Disk Access …"),
    ("Festplattenvollzugriff", "Full Disk Access"),
    ("Challenger hat Festplattenvollzugriff.", "Challenger has Full Disk Access."),
    ("Damit Challenger alle Ordner zeigen kann (z. B. Mail, Safari, Time Machine, andere Benutzer) und nicht ständig nachfragt, braucht es „Festplattenvollzugriff“. Das darf nur der Benutzer selbst einschalten:", "To show every folder (e.g. Mail, Safari, Time Machine, other users) without constant prompts, Challenger needs “Full Disk Access”. Only you can turn it on:"),
    ("Auf „Einstellungen öffnen“ klicken – es öffnet sich „Datenschutz & Sicherheit“, Bereich „Festplattenvollzugriff“.", "Click “Open Settings” – Privacy & Security → Full Disk Access opens."),
    ("Ist Challenger in der Liste: Schalter einschalten. Sonst auf „+“ klicken und Challenger auswählen – oder Challenger aus dem Finder-Fenster in die Liste ziehen.", "If Challenger is listed, turn it on. Otherwise click “+” and choose Challenger – or drag Challenger from the Finder window into the list."),
    ("Mit Passwort oder Touch ID bestätigen und Challenger neu starten.", "Confirm with your password or Touch ID and restart Challenger."),
    ("Programm: {}", "App: {}"),
    ("Einstellungen öffnen", "Open Settings"),
    ("Später", "Later"),
    ("Format des Namens:", "Name format:"),
    ("Name mit Index", "Name and index"),
    ("Name mit Zähler", "Name and counter"),
    ("Beginnt mit:", "Start numbers at:"),
    ("{} Objekte umbenennen", "Rename {} items"),
    ("Text ersetzen", "Replace text"),
    ("Text hinzufügen", "Add text"),
    ("Suchen:", "Find:"),
    ("Ersetzen durch:", "Replace with:"),
    ("Vor dem Namen", "Before name"),
    ("Nach dem Namen", "After name"),
    ("Namensformat:", "Name format:"),
    ("Name und Index", "Name and index"),
    ("Name und Zähler", "Name and counter"),
    ("Name und Datum", "Name and date"),
    ("Position:", "Where:"),
    ("Eigenes Format:", "Custom format:"),
    ("Beginnen bei:", "Start numbers at:"),
    ("Beispiel: {}", "Example: {}"),
    ("Ungültiger Name: \"{}\"", "Invalid name: \"{}\""),
    ("Der Name \"{}\" käme mehrfach vor.", "The name \"{}\" would occur more than once."),
    ("\"{}\" ist ein Systemordner von macOS und kann nicht umbenannt werden – auch nicht im Finder.", "\"{}\" is a macOS system folder and can't be renamed – not in Finder either."),
    ("Keine Berechtigung, \"{}\" umzubenennen. Der Ordner oder die Datei ist geschützt oder gehört einem anderen Benutzer.", "No permission to rename \"{}\". It is protected or belongs to another user."),
    ("\"{}\" konnte nicht umbenannt werden: {}", "\"{}\" could not be renamed: {}"),
    ("Ordner mit Challenger öffnen", "Open folders with Challenger"),
    ("macOS erlaubt nicht, den Finder für Ordner zu ersetzen. So geht es trotzdem: Rechtsklick auf einen Ordner, dann „Öffnen mit“ und Challenger wählen, oder den Ordner auf das Challenger-Symbol im Dock ziehen.", "macOS does not allow replacing Finder for folders. What works: right-click a folder, choose “Open With” and then Challenger, or drag the folder onto Challenger's Dock icon."),
    ("Paketinhalt anzeigen", "Show package contents"),
    ("Alias", "Alias"),
    ("Symbolischer Link", "Symbolic link"),
    ("Ziel:", "Target:"),
    ("Ziel nicht gefunden", "Target not found"),
    ("E-Mail-Empfänger", "Mail recipient"),
    ("E-Mail", "Email"),
    ("Nachrichten", "Messages"),
    ("Desktop (Kopie)", "Desktop (copy)"),
    ("Desktop (Alias erstellen)", "Desktop (create alias)"),
    ("{} Alias", "{} Alias"),
    ("Alias konnte nicht erstellt werden: {}", "Could not create alias: {}"),
    ("AirDrop ist nicht verfügbar. Bitte AirDrop und Bluetooth/WLAN einschalten.", "AirDrop is not available. Please turn on AirDrop and Bluetooth/Wi-Fi."),
    ("Nachrichten ist nicht verfügbar.", "Messages is not available."),
    ("Es ist kein E-Mail-Programm eingerichtet.", "No mail program is set up."),
    ("Dateisystem", "File System"),
    ("Papierkorb", "Recycle Bin"),
    ("Dokumente", "Documents"),
    ("Bilder", "Pictures"),
    ("Musik", "Music"),
    // Columns
    ("Änderungsdatum", "Date modified"),
    ("Typ", "Type"),
    ("Größe", "Size"),
    ("Erstelldatum", "Date created"),
    // Ribbon
    ("Datei", "File"),
    ("Start", "Home"),
    ("Freigeben", "Share"),
    ("Ansicht", "View"),
    ("Neues Fenster öffnen", "Open new window"),
    ("Im Terminal öffnen", "Open in Terminal"),
    ("Dunkler Modus", "Dark mode"),
    ("Schließen", "Close"),
    ("Challenger beenden", "Quit Challenger"),
    ("Anmeldung", "Login"),
    ("Challenger beim Anmelden ohne Fenster starten", "Start Challenger at login without a window"),
    ("Challenger läuft dann im Hintergrund wie nach dem Schließen des Fensters; ein Klick auf das Symbol im Dock öffnet es. macOS führt es in den Systemeinstellungen unter „Anmeldeobjekte“ als Hintergrundobjekt.", "Challenger then runs in the background as after closing its window; clicking its Dock icon opens it. macOS lists it as a background item under “Login Items” in System Settings."),
    ("Nur die installierte App (Challenger.app) kann beim Anmelden starten.", "Only the installed app (Challenger.app) can start at login."),
    ("Bitte Challenger zuerst in den Ordner „Programme“ ziehen und von dort starten.", "Please drag Challenger into the Applications folder first and start it from there."),
    ("Die Einstellung konnte nicht geändert werden: {}", "The setting could not be changed: {}"),
    ("Hilfe", "Help"),
    ("Zwischenablage", "Clipboard"),
    ("Vom Schnell-\nzugriff lösen", "Unpin from\nQuick access"),
    ("An Schnell-\nzugriff anheften", "Pin to Quick\naccess"),
    ("Kopieren", "Copy"),
    ("Einfügen", "Paste"),
    ("Ausschneiden", "Cut"),
    ("Pfad kopieren", "Copy path"),
    ("Organisieren", "Organize"),
    ("Verschieben\nnach", "Move\nto"),
    ("Kopieren\nnach", "Copy\nto"),
    ("Löschen", "Delete"),
    ("In den Papierkorb verschieben", "Recycle"),
    ("Endgültig löschen", "Permanently delete"),
    ("Umbenennen", "Rename"),
    ("Neu", "New"),
    ("Neuer\nOrdner", "New\nfolder"),
    ("Neues Element", "New item"),
    ("Ordner", "Folder"),
    ("Textdokument", "Text Document"),
    ("Öffnen", "Open"),
    ("Eigen-\nschaften", "Proper-\nties"),
    ("Auswählen", "Select"),
    ("Alles auswählen", "Select all"),
    ("Nichts auswählen", "Select none"),
    ("Auswahl umkehren", "Invert selection"),
    ("Senden", "Send"),
    ("ZIP-Datei\nerstellen", "Zip"),
    ("Pfad\nkopieren", "Copy\npath"),
    ("Mit App\nöffnen", "Open\nwith app"),
    ("Bereiche", "Panes"),
    ("Navigations-\nbereich", "Navigation\npane"),
    ("Vorschaufenster", "Preview pane"),
    ("Detailbereich", "Details pane"),
    ("Extra große Symbole", "Extra large icons"),
    ("Große Symbole", "Large icons"),
    ("Mittelgroße Symbole", "Medium icons"),
    ("Kleine Symbole", "Small icons"),
    ("Liste", "List"),
    ("Kacheln", "Tiles"),
    ("Inhalt", "Content"),
    ("Aktuelle Ansicht", "Current view"),
    ("Sortieren\nnach", "Sort\nby"),
    ("Aufsteigend", "Ascending"),
    ("Absteigend", "Descending"),
    ("Ein-/ausblenden", "Show/hide"),
    ("Elementkontrollkästchen", "Item check boxes"),
    ("Dateinamenerweiterungen", "File name extensions"),
    ("Ausgeblendete Elemente", "Hidden items"),
    ("Optionen", "Options"),
    ("Komprimieren", "Compress"),
    ("Komprimieren …", "Compress …"),
    ("In neuem Fenster öffnen", "Open in new window"),
    ("ZIP", "ZIP"),
    ("7-Zip", "7-Zip"),
    ("Windows-kompatibel (ohne macOS-Systemdateien)", "Windows compatible (without macOS system files)"),
    ("Vor dem Komprimieren nachfragen", "Ask before compressing"),
    ("\"{}\" komprimieren", "Compress \"{}\""),
    ("{} Elemente komprimieren", "Compress {} items"),
    ("Name:", "Name:"),
    ("Format", "Format"),
    ("ZIP – lässt sich überall ohne Zusatzprogramm öffnen", "ZIP – opens everywhere without extra software"),
    ("7-Zip – kleiner, unter Windows wird 7-Zip benötigt", "7-Zip – smaller, needs 7-Zip on Windows"),
    ("Windows-kompatibel", "Windows compatible"),
    (
        "Lässt macOS-Systemdateien weg (.DS_Store, ._-Dateien, .Spotlight-V100, .fseventsd, .Trashes, __MACOSX …), überspringt Verknüpfungen und ersetzt Zeichen, die Windows nicht erlaubt.",
        "Leaves out macOS system files (.DS_Store, ._ files, .Spotlight-V100, .fseventsd, .Trashes, __MACOSX …), skips symbolic links and replaces characters Windows doesn't allow.",
    ),
    ("Diese Auswahl merken und nicht mehr fragen", "Remember this choice and don't ask again"),
    ("Änderbar unter Ansicht → Optionen.", "You can change this under View → Options."),
    ("Abbrechen", "Cancel"),
    ("Wird abgebrochen …", "Cancelling …"),
    ("Archiv wird abgeschlossen …", "Finishing the archive …"),
    ("Namen werden für Windows angepasst …", "Adjusting names for Windows …"),
    ("Teile werden zusammengefügt …", "Joining the parts …"),
    ("{} ins Archiv geschrieben", "{} written to the archive"),
    ("{} von {} Dateien · {} von {}", "{} of {} files · {} of {}"),
    ("Das Archiv konnte nicht erstellt werden: {}", "The archive could not be created: {}"),
    ("Zeilen abwechselnd hinterlegen", "Alternating row colors"),
    ("Sprache", "Language"),
    ("Automatisch (Systemsprache)", "Automatic (system language)"),
    // Address bar
    ("Zuletzt besuchte Orte", "Recent locations"),
    ("Aktualisieren (F5)", "Refresh (F5)"),
    ("\"{}\" durchsuchen", "Search {}"),
    // Navigation pane / menus
    ("In neuem Fenster öffnen", "Open in new window"),
    ("Vom Schnellzugriff lösen", "Unpin from Quick access"),
    ("An Schnellzugriff anheften", "Pin to Quick access"),
    ("Auswerfen", "Eject"),
    ("In neuer Registerkarte öffnen", "Open in new tab"),
    ("Speicherort öffnen", "Open file location"),
    ("Dateispeicherort öffnen", "Open file location"),
    ("Als Pfad kopieren", "Copy as path"),
    ("Eigenschaften", "Properties"),
    ("Anzeigen", "View"),
    ("Sortieren nach", "Sort by"),
    ("Aktualisieren", "Refresh"),
    ("Standardspalten wiederherstellen", "Restore default columns"),
    // Status bar
    ("Element", "item"),
    ("Elemente", "items"),
    ("    {} {} ausgewählt", "    {} {} selected"),
    ("    Zwischenablage: {} {} ({})", "    Clipboard: {} {} ({})"),
    ("ausgeschnitten", "cut"),
    ("kopiert", "copied"),
    // Content
    ("Keine Elemente entsprechen den Suchkriterien.", "No items match your search."),
    ("Dieser Ordner ist leer.", "This folder is empty."),
    ("Typ: {}", "Type: {}"),
    ("Änderungsdatum: {}", "Date modified: {}"),
    ("Größe: {}", "Size: {}"),
    ("Häufig verwendete Ordner ({})", "Frequent folders ({})"),
    ("Zuletzt verwendete Dateien ({})", "Recent files ({})"),
    (
        "Nach dem Öffnen einiger Dateien werden hier die neuesten angezeigt.",
        "After you've opened some files, we'll show the most recent ones here.",
    ),
    ("Geräte und Laufwerke", "Devices and drives"),
    ("{} frei von {}", "{} free of {}"),
    ("{}\nBelegt: {}\nFrei: {}\nGesamt: {}", "{}\nUsed: {}\nFree: {}\nTotal: {}"),
    ("Wählen Sie die Datei aus, für die eine Vorschau angezeigt werden soll.", "Select a file to preview."),
    ("Keine Vorschau verfügbar.", "No preview available."),
    ("Wählen Sie eine Datei aus, um Details anzuzeigen.", "Select a file to see its details."),
    ("{} Elemente ausgewählt", "{} items selected"),
    ("Geändert", "Modified"),
    ("Ort", "Location"),
    ("Vorschau", "Preview"),
    // Delete dialog
    ("diese {} Elemente", "these {} items"),
    ("Möchten Sie {} wirklich endgültig löschen?", "Are you sure you want to permanently delete {}?"),
    ("Möchten Sie {} wirklich in den Papierkorb verschieben?", "Are you sure you want to move {} to the Recycle Bin?"),
    ("Element löschen", "Delete File"),
    ("Dieser Vorgang kann nicht rückgängig gemacht werden.", "This action can't be undone."),
    ("Ja", "Yes"),
    ("Nein", "No"),
    // Properties
    ("Eigenschaften von {} Elementen", "Properties of {} items"),
    ("Eigenschaften von {}", "{} Properties"),
    ("{} Elemente", "{} items"),
    ("Dateityp:", "Type of file:"),
    ("Mehrere Typen", "Multiple types"),
    ("Ort:", "Location:"),
    ("Größe:", "Size:"),
    ("Größe auf Datenträger:", "Size on disk:"),
    ("Status:", "Status:"),
    ("Liegt in der Cloud (iCloud) – nur online verfügbar", "Stored in the cloud (iCloud) – available online only"),
    ("Teilweise in der Cloud: {} von {} Dateien liegen nur in iCloud", "Partly in the cloud: {} of {} files are only in iCloud"),
    ("Teilweise in der Cloud", "Partly in the cloud"),
    ("Inhalt:", "Contains:"),
    ("{} Dateien, {} Ordner", "{} Files, {} Folders"),
    ("Geändert:", "Modified:"),
    ("Erstellt:", "Created:"),
    ("Attribute:", "Attributes:"),
    ("Schreibgeschützt", "Read-only"),
    ("Lesen/Schreiben", "Read/Write"),
    (
        "{} Dateien ({}) liegen nur in iCloud und sind nicht auf diesem Mac geladen – sie belegen hier fast keinen Platz.",
        "{} files ({}) are only in iCloud and not downloaded to this Mac – they take up almost no space here.",
    ),
    (
        "{} Dateien sind vom Dateisystem komprimiert gespeichert und brauchen weniger Platz als ihre Größe.",
        "{} files are stored compressed by the file system and use less space than their size.",
    ),
    (
        "Die meisten Dateien belegen auf dem Datenträger weniger Platz als ihre Größe (z. B. Platzhalter, komprimierte oder geteilte Dateien).",
        "Most files use less space on disk than their size (for example placeholders, compressed or shared files).",
    ),
    ("„Größe auf Datenträger“ ist kleiner, weil:", "\"Size on disk\" is smaller because:"),
    ("Fertig. {} Elemente konnten nicht gelesen werden (keine Berechtigung).", "Done. {} items could not be read (no permission)."),
    ("Fertig.", "Done."),
    ("Größe wird berechnet …", "Calculating size …"),
    // Errors
    ("Auf \"{}\" kann nicht zugegriffen werden.\n{}", "\"{}\" is not accessible.\n{}"),
    ("\"{}\" wurde nicht gefunden.", "Can't find \"{}\"."),
    ("\"{}\" konnte nicht geöffnet werden: {}", "Could not open \"{}\": {}"),
    ("Element konnte nicht erstellt werden: {}", "Could not create the item: {}"),
    ("Die ZIP-Datei konnte nicht erstellt werden.", "The zip file could not be created."),
    ("Das Programm \"zip\" wurde nicht gefunden: {}", "The \"zip\" program was not found: {}"),
    ("\"{}\" konnte nicht ausgeworfen werden.\n{}", "\"{}\" could not be ejected.\n{}"),
    ("Auswerfen fehlgeschlagen: {}", "Eject failed: {}"),
    ("Ein Dateiname darf kein \"/\" enthalten.", "A file name can't contain \"/\"."),
    ("In diesem Ordner gibt es bereits ein Element namens \"{}\".", "There is already an item named \"{}\" in this folder."),
    ("Umbenennen fehlgeschlagen: {}", "Rename failed: {}"),
    ("Ein Ordner kann nicht in sich selbst kopiert werden.", "A folder can't be copied into itself."),
    ("Ein Ordner kann nicht in sich selbst verschoben werden.", "A folder can't be moved into itself."),
    ("Kein Benutzerordner", "No home folder"),
    // New items
    ("Neuer Ordner", "New folder"),
    ("Neues Textdokument", "New Text Document"),
    ("Archiv", "Archive"),
    // Help
    ("Tastenkürzel", "Keyboard shortcuts"),
    ("Über Challenger", "About Challenger"),
    ("Nach Updates suchen …", "Check for Updates …"),
    ("Challenger aktualisieren", "Update Challenger"),
    ("Suche nach Updates …", "Checking for updates …"),
    ("Challenger {} ist die neueste Version.", "Challenger {} is the latest version."),
    ("Challenger {} ist verfügbar.", "Challenger {} is available."),
    ("Installiert ist Version {}.", "Installed is version {}."),
    ("Challenger lädt das Update, ersetzt die App und startet neu. Offene Server-Verbindungen werden dabei getrennt.", "Challenger downloads the update, replaces the app and restarts. Open server connections are closed."),
    ("Jetzt aktualisieren", "Update Now"),
    ("Update wird geladen …", "Downloading update …"),
    ("Update installiert – Challenger startet neu …", "Update installed – Challenger is restarting …"),
    ("Das Update ist fehlgeschlagen.", "The update failed."),
    ("Die Update-Information konnte nicht geladen werden: {}", "Could not load the update information: {}"),
    ("Die Update-Information auf dem Server ist ungültig.", "The update information on the server is invalid."),
    ("Updates gehen nur in der installierten App (Challenger.app).", "Updates only work in the installed app (Challenger.app)."),
    ("Download fehlgeschlagen: {}", "Download failed: {}"),
    ("Prüfen …", "Checking …"),
    ("Die heruntergeladene Datei ist beschädigt (Prüfsumme stimmt nicht).", "The downloaded file is damaged (checksum does not match)."),
    ("Das Update konnte nicht geöffnet werden: {}", "Could not open the update: {}"),
    ("Das Update enthält nicht die angekündigte Version.", "The update does not contain the announced version."),
    ("Das Update ist nicht von Challenger signiert – es wird nicht installiert.", "The update is not signed by Challenger – it will not be installed."),
    ("Installieren …", "Installing …"),
    ("Das Update konnte nicht kopiert werden: {}", "Could not copy the update: {}"),
    ("Die App konnte nicht ersetzt werden: {}", "Could not replace the app: {}"),
    ("Die installierte App ist nicht dauerhaft signiert – Updates sind nicht möglich.", "The installed app has no lasting signature – updates are not possible."),
    ("Dateimanager für macOS", "File manager for macOS"),
    ("Doppelklick / Eingabe", "Double-click / Enter"),
    ("Zurück", "Back"),
    ("Vorwärts", "Forward"),
    ("Übergeordneter Ordner", "Parent folder"),
    ("In den Papierkorb", "To the Recycle Bin"),
    ("Kopieren / Ausschneiden / Einfügen", "Copy / Cut / Paste"),
    ("Neues Fenster", "New window"),
    ("Suchen", "Search"),
    ("Menüband ein-/ausblenden", "Show/hide the Ribbon"),
    ("⌘-[ / Wahl-Pfeil links / Rückschritt", "⌘-[ / Option-Left Arrow / Delete"),
    ("⌘-] / Wahl-Pfeil rechts", "⌘-] / Option-Right Arrow"),
    ("⌘-Pfeil nach oben / Wahl-Pfeil nach oben", "⌘-Up Arrow / Option-Up Arrow"),
    ("F2 / Maustaste lange halten", "F2 / Hold mouse button"),
    ("⌘-Rückschritt / Entf", "⌘-Delete / Forward Delete"),
    ("Wahl-⌘-Rückschritt / Umschalt-Entf", "Option-⌘-Delete / Shift-Forward Delete"),
    ("Umschalt-⌘-N", "Shift-⌘-N"),
    ("Fenster schließen", "Close Window"),
    ("macOS-Systemintegration …", "macOS Integration …"),
    ("macOS-Systemintegration", "macOS Integration"),
    ("„Im Finder anzeigen“", "“Show in Finder”"),
    ("Challenger anstelle des Finders verwenden", "Use Challenger instead of Finder"),
    ("Programme, die eine Datei „im Finder anzeigen“ (z. B. Downloads im Browser, „Im Finder zeigen“), öffnen dann Challenger mit der markierten Datei. Gilt für Programme, die danach gestartet werden. Einige Apple-Programme nutzen weiterhin den Finder.", "Programs that “show a file in Finder” (e.g. browser downloads, “Show in Finder”) then open Challenger with the file selected. Applies to programs started afterwards. Some Apple programs keep using Finder."),
    ("Berechtigungen", "Permissions"),
    ("Festplattenvollzugriff erteilt", "Full Disk Access granted"),
    ("Festplattenvollzugriff fehlt", "Full Disk Access missing"),
    ("Einrichten …", "Set up …"),
    ("Ordner aus Dock und Finder-Fenstern", "Folders from the Dock and Finder windows"),
    ("Schreibtisch", "Desktop"),
    ("Doppelklick auf einen Ordner auf dem Schreibtisch öffnet Challenger", "Double-clicking a folder on the desktop opens Challenger"),
    ("Solange Challenger läuft, fängt es den Doppelklick ab und zeigt den Ordner statt des Finders. Mit gedrückter Wahltaste öffnet weiterhin der Finder. Dafür braucht Challenger die Berechtigung „Bedienungshilfen“.", "While Challenger is running it catches the double-click and shows the folder instead of Finder. Hold Option to open it in Finder as before. Challenger needs the “Accessibility” permission for this."),
    ("Bedienungshilfen erteilt", "Accessibility granted"),
    ("Bedienungshilfen fehlt", "Accessibility missing"),
    ("Finder wiederherstellen", "Restore Finder"),
    ("Die Einstellung konnte nicht geändert werden.", "The setting could not be changed."),
    ("⌘-I / Wahl-Eingabe", "⌘-I / Option-Enter"),
    ("Wahl-⌘-Rückschritt", "Option-⌘-Delete"),
    ("⌘-Rückschritt", "⌘-Delete"),
    ("Menüband minimieren (⌘-F1)", "Minimize the Ribbon (⌘-F1)"),
    ("Menüband erweitern (⌘-F1)", "Expand the Ribbon (⌘-F1)"),
    ("Zurück (⌘-[)", "Back (⌘-[)"),
    ("Vorwärts (⌘-])", "Forward (⌘-])"),
    ("Nach oben (⌘-Pfeil nach oben)", "Up (⌘-Up Arrow)"),
    // File types
    ("Dateiordner", "File folder"),
    ("Markdown-Datei", "Markdown File"),
    ("Tabellendokument", "Spreadsheet"),
    ("Präsentation", "Presentation"),
    ("Komprimierter Ordner", "Compressed (zipped) Folder"),
    ("ZIP-komprimierter Ordner", "Compressed (zipped) Folder"),
    ("7-Zip-Archiv", "7-Zip Archive"),
    ("GZ-Archiv", "GZ Archive"),
    ("XZ-Archiv", "XZ Archive"),
    ("Programm", "Program"),
    ("Anwendung", "Application"),
    ("{}-Datei", "{} File"),
    // Cloud
    ("Teils in der Cloud", "Partly in the cloud"),
    ("In der Cloud", "In the cloud"),
    (
        "Ein Teil der Dateien liegt nur in iCloud und ist nicht auf diesem Mac geladen.",
        "Some files are only in iCloud and not downloaded to this Mac.",
    ),
    (
        "Nur online verfügbar: liegt in iCloud und belegt auf diesem Mac fast keinen Platz. Beim Öffnen wird es heruntergeladen.",
        "Available online only: stored in iCloud and takes up almost no space on this Mac. It is downloaded when you open it.",
    ),
    // Servers
    ("Der Server erlaubt nur die Anmeldung mit SSH-Schlüssel.", "The server only allows logging in with an SSH key."),
    ("Bei „Anmeldung“ ist jetzt „SSH-Schlüssel“ gewählt – Schlüssel auswählen (oder „Automatisch“ lassen) und erneut verbinden.", "“SSH key” is now chosen under “Login” – choose the key (or leave “Automatic”) and connect again."),
    ("Der Server erlaubt keine Anmeldung mit SSH-Schlüssel – bitte bei „Anmeldung“ „Passwort“ wählen.", "The server does not allow logging in with an SSH key – choose “Password” under “Login”."),
    ("Kein SSH-Schlüssel gefunden: Der ssh-agent hat keinen, und in {} liegt keiner der üblichen Schlüssel (id_ed25519, id_ecdsa, id_rsa). Bitte die Schlüsseldatei auswählen.", "No SSH key found: ssh-agent has none, and {} contains none of the usual keys (id_ed25519, id_ecdsa, id_rsa). Please choose the key file."),
    ("Der Server hat keinen der Schlüssel angenommen (ssh-agent und {}). Der öffentliche Schlüssel (.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen – oder die passende Schlüsseldatei auswählen.", "The server accepted none of the keys (ssh-agent and {}). The public key (.pub) must be in ~/.ssh/authorized_keys on the server – or choose the matching key file."),
    ("Schlüsseldatei nicht gefunden: {}", "Key file not found: {}"),
    ("Der Schlüssel {} ist mit einer Passphrase geschützt – bitte die Passphrase eingeben.", "The key {} is protected with a passphrase – please enter the passphrase."),
    ("Die Passphrase für den Schlüssel {} ist falsch.", "The passphrase for the key {} is wrong."),
    ("Der Schlüssel {} konnte nicht gelesen werden (Format wird nicht unterstützt).", "The key {} could not be read (format not supported)."),
    ("Der Server hat den Schlüssel {} abgelehnt. Der öffentliche Schlüssel ({}.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen.", "The server rejected the key {}. The public key ({}.pub) must be in ~/.ssh/authorized_keys on the server."),
    ("Anmeldung", "Login"),
    ("SSH-Schlüssel", "SSH key"),
    ("Schlüssel", "Key"),
    ("Automatisch (ssh-agent, ~/.ssh)", "Automatic (ssh-agent, ~/.ssh)"),
    ("Andere Datei …", "Other file …"),
    ("nur bei geschütztem Schlüssel", "only for a protected key"),
    ("Passphrase im Schlüsselbund sichern", "Save passphrase in the keychain"),
    ("Anmeldung mit SSH-Schlüssel: Der öffentliche Schlüssel (.pub) muss auf dem Server in ~/.ssh/authorized_keys stehen. „Automatisch“ probiert die Schlüssel im ssh-agent und id_ed25519, id_ecdsa, id_rsa in ~/.ssh.", "Login with an SSH key: the public key (.pub) must be in ~/.ssh/authorized_keys on the server. “Automatic” tries the keys in ssh-agent and id_ed25519, id_ecdsa, id_rsa in ~/.ssh."),
    ("SSH-Schlüssel auswählen (die private Datei, nicht .pub)", "Choose the SSH key (the private file, not .pub)"),
    ("{} ist kein privater SSH-Schlüssel.", "{} is not a private SSH key."),
    ("Die Passphrase konnte nicht im Schlüsselbund gesichert werden: {}", "The passphrase could not be saved in the keychain: {}"),
    ("Mit Server verbinden …", "Connect to Server …"),
    ("Mit Server verbinden", "Connect to Server"),
    ("    Verbunden über {}", "    Connected via {}"),
    ("Wird geladen …", "Loading …"),
    ("Adresse kopieren", "Copy Address"),
    ("Auf Servern gibt es keinen Papierkorb.", "Servers have no trash."),
    ("Die Verbindung zum Server besteht nicht mehr.", "The connection to the server no longer exists."),
    ("Das Passwort konnte nicht im Schlüsselbund gesichert werden: {}", "The password could not be saved in the keychain: {}"),
    ("Verbindung zu \"{}\" fehlgeschlagen.\n{}", "Connecting to \"{}\" failed.\n{}"),
    ("Der Ordner konnte nicht erstellt werden: {}", "The folder could not be created: {}"),
    ("Löschen fehlgeschlagen: {}", "Deleting failed: {}"),
    (
        "Kopieren innerhalb eines Servers ist nicht möglich. Zum Verschieben \"Ausschneiden\" verwenden – oder zuerst auf den Mac kopieren.",
        "Copying within a server is not possible. Use \"Cut\" to move – or copy to the Mac first.",
    ),
    (
        "Zwischen zwei Servern kann nicht direkt kopiert werden. Bitte zuerst auf den Mac kopieren.",
        "Items cannot be copied directly between two servers. Please copy them to the Mac first.",
    ),
    ("Zum Hochladen auf \"{}\" loslassen", "Release to upload to \"{}\""),
    ("{} (verbindet …)", "{} (connecting …)"),
    ("Trennen", "Disconnect"),
    ("In \"Downloads\" laden", "Download to \"Downloads\""),
    ("Übertragungen", "Transfers"),
    ("Hochladen auf \"{}\"", "Uploading to \"{}\""),
    ("Herunterladen von \"{}\"", "Downloading from \"{}\""),
    ("Hochladen fehlgeschlagen: {}", "Upload failed: {}"),
    ("Herunterladen fehlgeschlagen: {}", "Download failed: {}"),
    ("Bitte einen Server (Domain oder IP-Adresse) eingeben.", "Please enter a server (domain or IP address)."),
    ("Der Port muss eine Zahl zwischen 1 und 65535 sein.", "The port must be a number between 1 and 65535."),
    ("Die Serverliste konnte nicht gesichert werden: {}", "The server list could not be saved: {}"),
    ("Gespeicherte Server", "Saved Servers"),
    ("Noch keine Server gespeichert.", "No servers saved yet."),
    ("+ Neuer Server", "+ New Server"),
    ("optional, z. B. Webserver", "optional, e.g. Web server"),
    ("Protokoll", "Protocol"),
    ("Domain oder IP-Adresse", "Domain or IP address"),
    ("Benutzer", "User"),
    ("Passwort", "Password"),
    ("Passwort im Schlüsselbund sichern", "Remember password in keychain"),
    ("Startordner", "Start folder"),
    ("leer = Standardordner des Servers", "empty = the server's default folder"),
    (
        "Verschlüsselt. Bietet der Server kein SFTP, verbindet Challenger automatisch per SCP.",
        "Encrypted. If the server offers no SFTP, Challenger connects via SCP automatically.",
    ),
    ("Achtung: FTP überträgt Passwort und Daten unverschlüsselt.", "Caution: FTP sends the password and data unencrypted."),
    (
        "FTP mit TLS-Verschlüsselung; das Zertifikat des Servers wird von macOS geprüft.",
        "FTP with TLS encryption; macOS checks the server's certificate.",
    ),
    ("Der Server \"{}\" ist noch nicht bekannt.", "The server \"{}\" is not known yet."),
    ("Schlüssel ({}): {}", "Key ({}): {}"),
    (
        "Nur verbinden, wenn dieser Fingerabdruck zum Server gehört (z. B. vom Anbieter oder Administrator). Er wird dann gespeichert und bei jeder Verbindung geprüft.",
        "Only connect if this fingerprint belongs to the server (e.g. from the provider or administrator). It is then saved and checked on every connection.",
    ),
    ("Vertrauen und verbinden", "Trust and Connect"),
    ("Sichern", "Save"),
    ("Verbinde …", "Connecting …"),
    ("Verbinden", "Connect"),
    ("SFTP (SCP als Ersatz)", "SFTP (SCP as fallback)"),
    ("FTPS (FTP mit TLS)", "FTPS (FTP with TLS)"),
    (
        "ACHTUNG: Der Schlüssel des Servers \"{}\" hat sich geändert ({}). Das kann ein Angriff sein – die Verbindung wurde abgelehnt. Wenn der Server neu eingerichtet wurde, den alten Eintrag aus known_hosts entfernen.",
        "WARNING: The key of the server \"{}\" has changed ({}). This may be an attack – the connection was refused. If the server was set up again, remove the old entry from known_hosts.",
    ),
    ("Anmeldung fehlgeschlagen: Benutzername oder Passwort ist falsch.", "Login failed: the user name or password is wrong."),
    ("Keine Verbindung zum Server: {}", "Cannot connect to the server: {}"),
    ("Sichere Verbindung (TLS) nicht möglich: {}", "Secure connection (TLS) not possible: {}"),
    ("Abgebrochen.", "Cancelled."),
    ("Übertragung vorzeitig beendet.", "The transfer ended early."),
    ("\"{}\" wird nicht gelöscht.", "\"{}\" is not deleted."),
    ("Server nicht gefunden.", "Server not found."),
    ("Der Server hat keinen Schlüssel gesendet.", "The server sent no key."),
    // Pictures (preview / details pane)
    ("Bild", "Image"),
    ("Abmessungen", "Dimensions"),
    ("Auflösung", "Resolution"),
    ("Farbe", "Color"),
    ("Farbprofil", "Color profile"),
    ("Einzelbilder", "Frames"),
    ("Graustufen", "Grayscale"),
    ("{} Bit", "{}-bit"),
    ("Transparenz", "Transparency"),
    ("Aufnahme", "Photo"),
    ("Aufnahmedatum", "Date taken"),
    ("Kamera", "Camera"),
    ("Objektiv", "Lens"),
    ("Belichtung", "Exposure"),
    ("Brennweite", "Focal length"),
    (" (entspricht {} mm)", " ({} mm equivalent)"),
    ("Blitz", "Flash"),
    ("ausgelöst", "fired"),
    ("nicht ausgelöst", "did not fire"),
    ("Urheber", "Author"),
    ("Aufnahmeort", "Location"),
    ("Höhe", "Altitude"),
    ("O", "E"),
    ("In Karten zeigen", "Show in Maps"),
    ("Alle Metadaten", "All metadata"),
    // Type names from the format list (fsops::FORMATS)
    ("Amiga-Diskettenabbild", "Amiga Disk File"),
    ("Bitmap-Bild", "Bitmap Image"),
    ("Kommagetrennte Werte", "Comma-Separated Values"),
    ("Apple-Festplattenimage", "Apple Disk Image"),
    ("Microsoft Word-Dokument", "Microsoft Word Document"),
    ("Elektronische Publikation", "Electronic Publication"),
    ("Windows-Programm", "Windows Executable"),
    ("Gzip-komprimierte Datei", "Gzip Compressed File"),
    ("Abbild eines optischen Datenträgers", "Optical Disc Image"),
    ("Joint Photographic Experts Group-Bild", "Joint Photographic Experts Group Image"),
    ("Matroska-Video", "Matroska Video"),
    ("QuickTime-Film", "QuickTime Movie"),
    ("MPEG-4-Video", "MPEG-4 Video"),
    ("OpenDocument-Text", "OpenDocument Text"),
    ("Microsoft PowerPoint-Präsentation", "Microsoft PowerPoint Presentation"),
    ("Roshal-Archiv", "Roshal Archive"),
    ("Tape-Archiv", "Tape Archive"),
    ("Reiner Text", "Plain Text"),
    ("Waveform-Audiodatei", "Waveform Audio File"),
    ("WebP-Bild", "WebP Image"),
    ("Microsoft Excel-Tabelle", "Microsoft Excel Spreadsheet"),
    ("ZIP-Archiv", "ZIP Archive"),
    // Unpacking archives
    ("Entpacken", "Extract"),
    ("Entpacken …", "Extracting …"),
    ("Entpackt", "Extracted"),
    ("Mit App öffnen", "Open with app"),
    ("Dieses Archivformat wird nicht unterstützt.", "This archive format is not supported."),
    ("Kein Ordner", "No folder"),
    ("Das Archiv ist beschädigt oder wird nicht unterstützt ({}).", "The archive is damaged or not supported ({})."),
    ("Ein Teil des mehrteiligen Archivs fehlt.", "A part of the multi-part archive is missing."),
    ("\"{}\" konnte nicht entpackt werden: {}", "Could not extract \"{}\": {}"),
    ("Danach noch {} Archive", "{} more archives after this one"),
    ("Passwort erforderlich", "Password required"),
    ("\"{}\" ist mit einem Passwort geschützt.", "\"{}\" is protected with a password."),
    ("Das Passwort ist falsch.", "The password is wrong."),
];

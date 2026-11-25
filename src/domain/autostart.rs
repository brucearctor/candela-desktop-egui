//! The autostart entry, as data.
//!
//! A freedesktop `.desktop` file in the autostart directory is what makes a
//! Linux desktop start the app at login. The content is pure text, so it is built
//! and parsed here where it can be asserted without touching a real desktop.

/// The filename this app owns. Anything else in the autostart directory belongs
/// to another program.
pub const FILE_NAME: &str = "candela-desktop.desktop";

/// The launchd label, which is also the plist's filename, on macOS.
pub const LAUNCH_AGENT_LABEL: &str = "com.candelahq.candela-desktop";

/// Marks an entry as ours, so a file someone else put at our name is never
/// mistaken for one we wrote.
pub const MARKER: &str = "X-Candela-Desktop=true";

/// What is currently on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartState {
    /// No entry: the app does not start at login.
    Absent,
    /// One of ours, enabled.
    Enabled,
    /// A file at our path that this app did not write. Left alone.
    Foreign,
}

impl AutostartState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Absent => "off",
            Self::Enabled => "on",
            Self::Foreign => "managed by someone else",
        }
    }

    pub fn is_enabled(self) -> bool {
        self == Self::Enabled
    }
}

/// Renders the entry.
///
/// `Exec` is the absolute path of this binary, quoted because a home directory may
/// contain spaces. `Hidden=false` is explicit because some desktop environments
/// honour a stale `Hidden=true` over the file's presence.
pub fn desktop_entry(exec: &str, name: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment=LLM observability for your machine\n\
         Exec=\"{exec} --tray-only\"\n\
         Terminal=false\n\
         Hidden=false\n\
         X-GNOME-Autostart-enabled=true\n\
         {MARKER}\n"
    )
}

/// Whether a .desktop file's contents were written by this app.
pub fn is_ours(contents: &str) -> bool {
    contents.lines().any(|line| line.trim() == MARKER)
}

/// The `Exec` line's target, for the settings page to show what would launch.
pub fn exec_target(contents: &str) -> Option<String> {
    let line = contents.lines().find(|line| line.starts_with("Exec="))?;

    let value = line.trim_start_matches("Exec=").trim();
    Some(value.trim_matches('"').to_owned())
}

/// The plist filename launchd reads from `~/Library/LaunchAgents`.
pub fn launch_agent_name() -> String {
    format!("{LAUNCH_AGENT_LABEL}.plist")
}

/// Renders the launchd property list that starts the app at login.
///
/// `RunAtLoad` is what "at login" means to launchd. `KeepAlive` is deliberately
/// absent: the user can quit from the tray, and the app must not resurrect
/// itself. `--tray-only` matches the Linux entry, so a login start does not pop a
/// window over whatever the user is doing.
pub fn launch_agent(exec: &str, label: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{exec}</string>\n\
         \t\t<string>--tray-only</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>LimitLoadToSessionType</key>\n\
         \t<string>Aqua</string>\n\
         \t<!-- {MARKER} -->\n\
         </dict>\n\
         </plist>\n",
        exec = escape_xml(exec),
    )
}

/// Whether a plist was written by this app.
///
/// The marker is a comment rather than a key on purpose: launchd rejects unknown
/// top-level keys on some versions, and a comment cannot change what it does.
pub fn launch_agent_is_ours(contents: &str) -> bool {
    contents.contains(MARKER)
}

/// The executable a LaunchAgent would start, for the settings page.
pub fn launch_agent_program(contents: &str) -> Option<String> {
    let after = contents.split("<key>ProgramArguments</key>").nth(1)?;
    let start = after.find("<string>")? + "<string>".len();
    let end = after[start..].find("</string>")? + start;
    Some(unescape_xml(after[start..end].trim()))
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn unescape_xml(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_a_valid_desktop_file_that_starts_the_app() {
        let entry = desktop_entry("/usr/bin/candela-desktop", "Candela");

        assert!(entry.starts_with("[Desktop Entry]"));
        assert!(entry.contains("Type=Application"));
        assert!(entry.contains("Name=Candela"));
        assert!(
            entry.contains("Exec=\"/usr/bin/candela-desktop --tray-only\""),
            "starting at login must not pop a window: {entry}"
        );
        assert!(entry.contains("Terminal=false"));
        assert!(entry.contains("Hidden=false"));
        assert!(entry.contains(MARKER));
        assert!(entry.ends_with('\n'));
    }

    #[test]
    fn a_path_with_spaces_is_quoted() {
        let entry = desktop_entry("/home/a b/candela-desktop", "Candela");
        assert!(entry.contains("Exec=\"/home/a b/candela-desktop --tray-only\""));
        assert_eq!(
            exec_target(&entry).as_deref(),
            Some("/home/a b/candela-desktop --tray-only")
        );
    }

    #[test]
    fn our_entries_are_recognised_and_foreign_ones_are_not() {
        assert!(is_ours(&desktop_entry("/bin/candela", "Candela")));

        let foreign = "[Desktop Entry]\nType=Application\nName=Something else\nExec=/bin/other\n";
        assert!(!is_ours(foreign));
        assert_eq!(exec_target(foreign).as_deref(), Some("/bin/other"));
    }

    #[test]
    fn an_entry_without_an_exec_line_has_no_target() {
        assert_eq!(exec_target("[Desktop Entry]\nName=x\n"), None);
    }

    #[test]
    fn the_states_read_as_a_person_would_say_them() {
        assert!(!AutostartState::Absent.is_enabled());
        assert!(AutostartState::Enabled.is_enabled());
        assert!(!AutostartState::Foreign.is_enabled());
        assert_eq!(AutostartState::Absent.label(), "off");
    }

    #[test]
    fn the_launch_agent_starts_the_app_hidden_at_login() {
        let plist = launch_agent(
            "/Applications/Candela.app/Contents/MacOS/candela-desktop",
            LAUNCH_AGENT_LABEL,
        );

        assert!(plist.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(plist.contains("<key>Label</key>"));
        assert!(plist.contains(LAUNCH_AGENT_LABEL));
        assert!(plist.contains("<key>ProgramArguments</key>"));
        assert!(plist.contains("<string>--tray-only</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        assert!(plist.contains("<true/>"));
        assert!(
            !plist.contains("<key>KeepAlive</key>"),
            "a quit must stay quit"
        );
        assert!(launch_agent_is_ours(&plist));
    }

    #[test]
    fn an_executable_with_xml_characters_is_escaped_and_read_back() {
        let plist = launch_agent("/Users/a&b/<Candela>/candela-desktop", LAUNCH_AGENT_LABEL);

        assert!(plist.contains("a&amp;b"));
        assert!(
            !plist.contains("<Candela>"),
            "raw angle brackets would break the XML"
        );
        assert_eq!(
            launch_agent_program(&plist).as_deref(),
            Some("/Users/a&b/<Candela>/candela-desktop")
        );
    }

    #[test]
    fn a_plist_without_our_marker_is_someone_elses() {
        let foreign = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
                       <key>Label</key><string>com.example.other</string></dict></plist>";
        assert!(!launch_agent_is_ours(foreign));
        assert_eq!(launch_agent_program(foreign), None);
    }

    #[test]
    fn the_launch_agent_filename_is_the_label() {
        assert_eq!(launch_agent_name(), "com.candelahq.candela-desktop.plist");
    }
}

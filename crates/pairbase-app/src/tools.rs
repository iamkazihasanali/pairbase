//! The AI tools Pairbase can connect itself to, and where each keeps its
//! list of MCP servers.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    ClaudeCode,
    ClaudeDesktop,
    Codex,
    Antigravity,
    Cursor,
}

const ALL: [Tool; 5] = [Tool::ClaudeCode, Tool::ClaudeDesktop, Tool::Codex, Tool::Antigravity, Tool::Cursor];

/// The name of this tool, if `mcp` was started for one we know.
pub fn name(id: &str) -> Option<&'static str> {
    ALL.iter().find(|t| t.id() == id).map(|t| t.name())
}

/// Every tool with what it needs, for the window.
pub fn list() -> Value {
    let (home, exe) = (home(), exe());
    ALL.iter()
        .map(|tool| {
            let file = tool.file(&home);
            json!({
                "id": tool, "name": tool.name(), "file": shorter(&file, &home), "text": tool.text(&exe),
                "found": tool.folder(&home).exists(), "connected": tool.is_connected(&file, &exe),
            })
        })
        .collect::<Vec<_>>()
        .into()
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// The program, as others can start it. An AppImage runs from a folder that is
/// gone once it closes, so there it is the AppImage file itself.
pub fn program() -> io::Result<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    Ok(outside(std::env::current_exe()?, var("APPDIR"), var("APPIMAGE")))
}

/// Programs started from another AppImage inherit its variables, so they only
/// count if the program is in that folder.
fn outside(exe: PathBuf, folder: Option<PathBuf>, image: Option<PathBuf>) -> PathBuf {
    match (folder, image) {
        (Some(folder), Some(image)) if exe.starts_with(&folder) => image,
        _ => exe,
    }
}

fn exe() -> String {
    program().unwrap_or_default().display().to_string()
}

fn shorter(file: &Path, home: &Path) -> String {
    file.strip_prefix(home)
        .map_or_else(|_| file.display().to_string(), |rest| format!("~/{}", rest.display()))
}

impl Tool {
    fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::ClaudeDesktop => "claude-desktop",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Cursor => "cursor",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Cursor => "Cursor",
        }
    }

    fn file(self, home: &Path) -> PathBuf {
        let claude =
            if cfg!(target_os = "macos") { "Library/Application Support/Claude" } else { ".config/Claude" };
        match self {
            Self::ClaudeCode => home.join(".claude.json"),
            Self::ClaudeDesktop => home.join(claude).join("claude_desktop_config.json"),
            Self::Codex => home.join(".codex/config.toml"),
            Self::Antigravity => home.join(".gemini/config/mcp_config.json"),
            Self::Cursor => home.join(".cursor/mcp.json"),
        }
    }

    /// Something that is there when the tool is installed.
    fn folder(self, home: &Path) -> PathBuf {
        match self {
            Self::ClaudeCode => home.join(".claude"),
            Self::Antigravity => home.join(".gemini/config"),
            _ => self.file(home).parent().map(Path::to_owned).unwrap_or_default(),
        }
    }

    fn entry(self, exe: &str) -> Value {
        json!({ "command": exe, "args": ["mcp", self.id()] })
    }

    /// What to add by hand.
    fn text(self, exe: &str) -> String {
        match self {
            Self::Codex => {
                let mut settings = toml_edit::DocumentMut::new();
                // Nothing is there yet that could be in the way.
                let _ = self.put_toml(&mut settings, exe);
                settings.to_string().trim().to_owned()
            }
            _ => {
                let whole = json!({ "mcpServers": { "pairbase": self.entry(exe) } });
                serde_json::to_string_pretty(&whole).unwrap_or_default()
            }
        }
    }

    fn is_connected(self, file: &Path, exe: &str) -> bool {
        let Ok(text) = fs::read_to_string(file) else { return false };
        if self == Self::Codex {
            let settings: Option<toml_edit::DocumentMut> = text.parse().ok();
            let command =
                settings.as_ref().and_then(|s| s.get("mcp_servers")?.get("pairbase")?.get("command"));
            return command.and_then(|c| c.as_str()) == Some(exe);
        }
        let settings: Value = serde_json::from_str(&text).unwrap_or_default();
        settings["mcpServers"]["pairbase"]["command"] == exe
    }

    /// Adds Pairbase to the tool's settings and leaves the rest as it is.
    pub fn connect(self) -> Result<(), String> {
        self.connect_in(&home(), &exe())
    }

    fn connect_in(self, home: &Path, exe: &str) -> Result<(), String> {
        let file = self.file(home);
        // People keep these files elsewhere and link to them.
        let file = fs::canonicalize(&file).unwrap_or(file);
        let shown = shorter(&file, home);
        let failed = |e: io::Error| format!("{shown} could not be changed: {e}");
        let old = match fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(failed(e)),
        };
        let text = old.as_deref().unwrap_or_default();
        let new = if self == Self::Codex { self.toml(text, exe) } else { self.json(text, exe) };
        let new = new.ok_or_else(|| {
            format!("{shown} is written in a way Pairbase can't change safely, so add the text below by hand")
        })?;
        if old.as_deref() != Some(&new) {
            replace(&file, old.as_deref(), &new).map_err(failed)?;
        }
        Ok(())
    }

    /// `None` if the file isn't what it should be. It is never guessed at.
    fn json(self, text: &str, exe: &str) -> Option<String> {
        let mut settings: Value =
            if text.trim().is_empty() { Map::new().into() } else { serde_json::from_str(text).ok()? };
        let servers = settings.as_object_mut()?.entry("mcpServers").or_insert_with(|| Map::new().into());
        servers.as_object_mut()?.insert("pairbase".into(), self.entry(exe));
        Some(serde_json::to_string_pretty(&settings).ok()? + "\n")
    }

    fn toml(self, text: &str, exe: &str) -> Option<String> {
        let mut settings: toml_edit::DocumentMut = text.parse().ok()?;
        self.put_toml(&mut settings, exe)?;
        Some(settings.to_string())
    }

    fn put_toml(self, settings: &mut toml_edit::DocumentMut, exe: &str) -> Option<()> {
        let servers = settings.entry("mcp_servers").or_insert_with(|| {
            let mut table = toml_edit::Table::new();
            table.set_implicit(true);
            table.into()
        });
        let mut args = toml_edit::Array::new();
        args.extend(["mcp", self.id()]);
        let mut entry = toml_edit::Table::new();
        entry.insert("command", toml_edit::value(exe));
        entry.insert("args", toml_edit::value(args));
        servers.as_table_mut()?.insert("pairbase", entry.into());
        Some(())
    }
}

/// Swaps the file in one step and keeps the old one next to it.
fn replace(file: &Path, old: Option<&str>, new: &str) -> io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    let beside = |end: &str| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        folder.join(format!("{name}.{end}"))
    };
    let tmp = beside("pairbase-new");
    let _ = fs::remove_file(&tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&tmp)?;
    out.write_all(new.as_bytes())?;
    out.sync_all()?;
    let done = (|| {
        if let Some(old) = old {
            // This also copies who may read it.
            fs::copy(file, beside("pairbase-backup"))?;
            fs::set_permissions(&tmp, fs::metadata(file)?.permissions())?;
            // The tool may be running and have saved something meanwhile.
            if fs::read_to_string(file)? != old {
                return Err(io::Error::other("it was just changed by something else; try again"));
            }
        }
        fs::rename(&tmp, file)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/Apps/My \"Pair\"base.app/Pairbase";

    #[test]
    fn an_appimage_is_started_by_its_file() {
        let path = |p: &str| Some(PathBuf::from(p));
        let inside = PathBuf::from("/tmp/.mount_Pair/usr/bin/Pairbase");
        let image = || path("/home/me/Pairbase.AppImage");
        assert_eq!(outside(inside.clone(), path("/tmp/.mount_Pair"), image()), image().unwrap());
        // Pairbase isn't the AppImage here: a terminal that started it is.
        let installed = PathBuf::from("/usr/bin/Pairbase");
        assert_eq!(outside(installed.clone(), path("/tmp/.mount_Term"), image()), installed);
        assert_eq!(outside(inside.clone(), None, None), inside);
    }

    #[test]
    fn connects_every_tool_and_keeps_the_rest() {
        for tool in ALL {
            let home = tempfile::tempdir().unwrap();
            let file = tool.file(home.path());
            // Without any settings yet.
            tool.connect_in(home.path(), EXE).unwrap();
            assert!(tool.is_connected(&file, EXE), "{tool:?}");
            assert!(!tool.is_connected(&file, "/elsewhere"));
            // With settings of its own, and an older place of the app.
            let old = if tool == Tool::Codex {
                "# mine\nmodel = \"x\" # keep\n\n[mcp_servers.other]\ncommand = \"o\"\n\n[mcp_servers.pairbase]\ncommand = \"/old\"\n"
            } else {
                r#"{"z": 1, "mcpServers": {"other": {"command": "o"}, "pairbase": {"command": "/old"}}, "a": 12345678901234567890}"#
            };
            fs::write(&file, old).unwrap();
            tool.connect_in(home.path(), EXE).unwrap();
            assert!(tool.is_connected(&file, EXE), "{tool:?}");
            let new = fs::read_to_string(&file).unwrap();
            if tool == Tool::Codex {
                assert!(
                    new.starts_with("# mine\nmodel = \"x\" # keep\n\n[mcp_servers.other]\ncommand = \"o\"\n"),
                    "{new}"
                );
            } else {
                let new: Value = serde_json::from_str(&new).unwrap();
                assert_eq!(new["mcpServers"]["other"]["command"], "o");
                assert_eq!(new["a"], json!(12345678901234567890u64));
                assert_eq!(new.as_object().unwrap().keys().next().unwrap(), "z", "the order stays");
            }
            let backup = format!("{}.pairbase-backup", file.display());
            assert_eq!(fs::read_to_string(&backup).unwrap(), old);
            // Again changes nothing, not even the backup.
            tool.connect_in(home.path(), EXE).unwrap();
            assert_eq!(fs::read_to_string(&backup).unwrap(), old);
            // What the window shows to copy is the same thing.
            fs::write(&file, tool.text(EXE)).unwrap();
            assert!(tool.is_connected(&file, EXE), "{}", tool.text(EXE));
        }
    }

    #[test]
    fn leaves_unclear_files_alone() {
        for (tool, texts) in [
            (Tool::Cursor, ["{ // mine\n}", "[]", r#"{"mcpServers": 1}"#]),
            (Tool::Codex, ["= x", "mcp_servers = 1", "[mcp_servers"]),
        ] {
            for text in texts {
                let home = tempfile::tempdir().unwrap();
                let file = tool.file(home.path());
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, text).unwrap();
                assert!(tool.connect_in(home.path(), EXE).is_err(), "{text}");
                assert_eq!(fs::read_to_string(&file).unwrap(), text);
                assert_eq!(
                    fs::read_dir(file.parent().unwrap()).unwrap().count(),
                    1,
                    "nothing is left behind"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn follows_links_and_keeps_who_may_read() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let home = tempfile::tempdir().unwrap();
        let real = home.path().join("dotfiles.json");
        fs::write(&real, "{}").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&real, home.path().join(".claude.json")).unwrap();
        Tool::ClaudeCode.connect_in(home.path(), EXE).unwrap();
        assert!(home.path().join(".claude.json").is_symlink());
        assert!(Tool::ClaudeCode.is_connected(&real, EXE));
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
    }
}

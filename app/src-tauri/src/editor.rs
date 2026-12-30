//! Opening a file from the file viewer in the user's editor, at a line. The editor is
//! chosen in Settings and kept in the app's config folder (`editor.json`).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// How an editor is told to open a file at a line.
#[derive(Clone, Copy)]
enum Open {
    /// `<scheme>://file<path>:<line>:<col>`, opened with `open`. Works without the
    /// editor's command-line tool installed.
    Url(&'static str),
    /// Sublime Text's `subl`, inside the app: `subl <path>:<line>:<col>`.
    Subl,
    /// Xcode's `xed -l <line> <path>`.
    Xed,
    /// A JetBrains IDE's own executable: `<exe> --line <line> --column <col> <path>`. It
    /// hands the file to the running IDE.
    JetBrains,
    /// `open -a <app> <path>`, without a line.
    App,
}

struct Editor {
    id: &'static str,
    label: &'static str,
    /// App bundle names, any of which means the editor is installed.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    apps: &'static [&'static str],
    open: Open,
}

const EDITORS: &[Editor] = &[
    Editor { id: "cursor", label: "Cursor", apps: &["Cursor.app"], open: Open::Url("cursor") },
    Editor { id: "vscode", label: "Visual Studio Code", apps: &["Visual Studio Code.app"], open: Open::Url("vscode") },
    Editor {
        id: "vscode-insiders",
        label: "VS Code Insiders",
        apps: &["Visual Studio Code - Insiders.app"],
        open: Open::Url("vscode-insiders"),
    },
    Editor { id: "windsurf", label: "Windsurf", apps: &["Windsurf.app"], open: Open::Url("windsurf") },
    Editor { id: "zed", label: "Zed", apps: &["Zed.app", "Zed Preview.app"], open: Open::Url("zed") },
    Editor { id: "sublime", label: "Sublime Text", apps: &["Sublime Text.app"], open: Open::Subl },
    Editor { id: "xcode", label: "Xcode", apps: &["Xcode.app"], open: Open::Xed },
    Editor {
        id: "intellij",
        label: "IntelliJ IDEA",
        apps: &["IntelliJ IDEA.app", "IntelliJ IDEA CE.app", "IntelliJ IDEA Ultimate.app"],
        open: Open::JetBrains,
    },
    Editor { id: "webstorm", label: "WebStorm", apps: &["WebStorm.app"], open: Open::JetBrains },
    Editor { id: "rubymine", label: "RubyMine", apps: &["RubyMine.app"], open: Open::JetBrains },
    Editor {
        id: "pycharm",
        label: "PyCharm",
        apps: &["PyCharm.app", "PyCharm CE.app", "PyCharm Community Edition.app", "PyCharm Professional Edition.app"],
        open: Open::JetBrains,
    },
    Editor { id: "goland", label: "GoLand", apps: &["GoLand.app"], open: Open::JetBrains },
    Editor { id: "rustrover", label: "RustRover", apps: &["RustRover.app"], open: Open::JetBrains },
    Editor { id: "phpstorm", label: "PhpStorm", apps: &["PhpStorm.app"], open: Open::JetBrains },
    Editor { id: "nova", label: "Nova", apps: &["Nova.app"], open: Open::App },
    Editor { id: "bbedit", label: "BBEdit", apps: &["BBEdit.app"], open: Open::App },
];

/// The default app for the file's type (`open <path>`).
const SYSTEM: &str = "system";
/// The user's own command, with `{file}`, `{line}` and `{col}`.
const CUSTOM: &str = "custom";

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct EditorPref {
    /// An editor id, `system` or `custom`. Empty: not chosen yet.
    #[serde(default)]
    pub editor: String,
    /// The command for `custom`.
    #[serde(default)]
    pub command: String,
}

#[derive(Serialize)]
pub struct EditorChoice {
    pub id: String,
    pub label: String,
}

#[cfg(target_os = "macos")]
fn app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/Applications"), PathBuf::from("/System/Applications")];
    if let Some(h) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(&h).join("Applications"));
        // JetBrains Toolbox keeps its IDEs here.
        dirs.push(PathBuf::from(h).join("Applications/JetBrains Toolbox"));
    }
    dirs
}

#[cfg(target_os = "macos")]
fn find_app(e: &Editor) -> Option<PathBuf> {
    app_dirs().into_iter().flat_map(|d| e.apps.iter().map(move |a| d.join(a))).find(|p| p.is_dir())
}

/// Where an editor's program is on Windows, below a folder programs are installed in. A
/// `*` at the end of a folder stands for a version. Its command-line launchers are batch
/// files; the program itself takes the same arguments.
#[cfg(windows)]
fn exes(id: &str) -> &'static [&'static str] {
    match id {
        "cursor" => &["cursor/Cursor.exe"],
        "vscode" => &["Microsoft VS Code/Code.exe"],
        "vscode-insiders" => &["Microsoft VS Code Insiders/Code - Insiders.exe"],
        "windsurf" => &["Windsurf/Windsurf.exe"],
        "zed" => &["Zed/bin/zed.exe", "Zed/Zed.exe"],
        "sublime" => &["Sublime Text/subl.exe", "Sublime Text 3/subl.exe"],
        "intellij" => &["JetBrains/IntelliJ IDEA*/bin/idea64.exe", "IntelliJ IDEA*/bin/idea64.exe"],
        "webstorm" => &["JetBrains/WebStorm*/bin/webstorm64.exe", "WebStorm*/bin/webstorm64.exe"],
        "rubymine" => &["JetBrains/RubyMine*/bin/rubymine64.exe", "RubyMine*/bin/rubymine64.exe"],
        "pycharm" => &["JetBrains/PyCharm*/bin/pycharm64.exe", "PyCharm*/bin/pycharm64.exe"],
        "goland" => &["JetBrains/GoLand*/bin/goland64.exe", "GoLand*/bin/goland64.exe"],
        "rustrover" => &["JetBrains/RustRover*/bin/rustrover64.exe", "RustRover*/bin/rustrover64.exe"],
        "phpstorm" => &["JetBrains/PhpStorm*/bin/phpstorm64.exe", "PhpStorm*/bin/phpstorm64.exe"],
        _ => &[],
    }
}

/// The file `rel` below `base`; of several versions the last.
#[cfg(windows)]
fn below(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut at = base.to_path_buf();
    for part in rel.split('/') {
        at = match part.strip_suffix('*') {
            None => at.join(part),
            Some(start) => {
                let mut dirs: Vec<PathBuf> = std::fs::read_dir(&at).ok()?.flatten().map(|e| e.path()).collect();
                dirs.retain(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(start)));
                dirs.sort();
                dirs.pop()?
            }
        };
    }
    at.is_file().then_some(at)
}

#[cfg(windows)]
fn find_app(e: &Editor) -> Option<PathBuf> {
    let dir = |v: &str| std::env::var_os(v).filter(|d| !d.is_empty()).map(PathBuf::from);
    let bases = [dir("LOCALAPPDATA").map(|d| d.join("Programs")), dir("ProgramFiles"), dir("ProgramFiles(x86)")];
    bases.iter().flatten().find_map(|b| exes(e.id).iter().find_map(|r| below(b, r)))
}

/// Endings the default app may be asked to open. Windows runs scripts when they are
/// "opened" (`.js`, `.py`, `.bat`, ...), and the files here are not the user's own words.
#[cfg(windows)]
const DOCUMENTS: &[&str] = &[
    "txt", "md", "log", "csv", "json", "xml", "yaml", "yml", "toml", "css", "html", "htm", "pdf", "png", "jpg", "jpeg",
    "gif", "webp", "bmp", "svg", "docx", "xlsx", "pptx",
];

#[cfg(windows)]
fn is_document(file: &str) -> bool {
    Path::new(file).extension().is_some_and(|e| DOCUMENTS.iter().any(|d| e.eq_ignore_ascii_case(d)))
}

/// An editor's command-line launcher on Linux. Xcode, Nova and BBEdit have none there.
#[cfg(not(any(target_os = "macos", windows)))]
fn bins(id: &str) -> &'static [&'static str] {
    match id {
        "cursor" => &["cursor"],
        "vscode" => &["code"],
        "vscode-insiders" => &["code-insiders"],
        "windsurf" => &["windsurf"],
        "zed" => &["zed", "zeditor"],
        "sublime" => &["subl"],
        "intellij" => &["idea", "intellij-idea-ultimate", "intellij-idea-community"],
        "webstorm" => &["webstorm"],
        "rubymine" => &["rubymine"],
        "pycharm" => &["pycharm", "pycharm-professional", "pycharm-community"],
        "goland" => &["goland"],
        "rustrover" => &["rustrover"],
        "phpstorm" => &["phpstorm"],
        _ => &[],
    }
}

/// `PATH`, then where snaps and per-user installs (JetBrains Toolbox too) put commands,
/// which an app started from the desktop may not have on its `PATH`.
#[cfg(not(any(target_os = "macos", windows)))]
fn find_app(e: &Editor) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    dirs.push(PathBuf::from("/snap/bin"));
    if let Some(h) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(h.join(".local/bin"));
        dirs.push(h.join(".local/share/JetBrains/Toolbox/scripts"));
    }
    dirs.into_iter().flat_map(|d| bins(e.id).iter().map(move |b| d.join(b))).find(|p| p.is_file())
}

/// The installed editors, then the system default and a custom command.
pub fn installed() -> Vec<EditorChoice> {
    let mut out: Vec<EditorChoice> = EDITORS
        .iter()
        .filter(|e| find_app(e).is_some())
        .map(|e| EditorChoice { id: e.id.into(), label: e.label.into() })
        .collect();
    out.push(EditorChoice { id: SYSTEM.into(), label: "Default app for the file".into() });
    out.push(EditorChoice { id: CUSTOM.into(), label: "Custom command".into() });
    out
}

/// The saved choice; when none is saved, Cursor if installed, else the first installed
/// editor, else the system default.
pub fn resolved(saved: EditorPref) -> EditorPref {
    if !saved.editor.is_empty() {
        return saved;
    }
    let first = EDITORS.iter().find(|e| find_app(e).is_some()).map(|e| e.id).unwrap_or(SYSTEM);
    EditorPref { editor: first.into(), command: saved.command }
}

pub fn read(path: Option<PathBuf>) -> EditorPref {
    path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn write(path: Option<PathBuf>, pref: &EditorPref) -> Result<(), String> {
    let path = path.ok_or("no config directory")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, serde_json::to_string(pref).unwrap()).map_err(|e| e.to_string())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn percent_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(unix)]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The custom command taken apart at spaces outside double quotes, with its placeholders
/// filled in. No shell is involved, so nothing in a file's name can mean something else.
#[cfg(windows)]
fn fill(template: &str, file: &str, line: u32, col: u32) -> Vec<String> {
    let mut words = vec![];
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    for c in template.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            ' ' if !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
        .into_iter()
        .map(|w| w.replace("{line}", &line.to_string()).replace("{col}", &col.to_string()).replace("{file}", file))
        .collect()
}

/// The custom command with its placeholders filled in (each value shell-quoted).
#[cfg(unix)]
fn fill(template: &str, file: &str, line: u32, col: u32) -> String {
    template
        .replace("{file}", &shell_quote(file))
        .replace("{line}", &line.to_string())
        .replace("{col}", &col.to_string())
}

#[cfg(target_os = "macos")]
fn jetbrains_exe(app: &Path) -> Option<PathBuf> {
    let dir = app.join("Contents/MacOS");
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    files.into_iter().next()
}

/// The command that opens `file` at `line`:`col` with `pref`.
#[cfg(not(target_os = "macos"))]
fn command(pref: &EditorPref, file: &str, line: u32, col: u32) -> Result<Command, String> {
    match pref.editor.as_str() {
        #[cfg(windows)]
        SYSTEM => {
            let mut c = Command::new("notepad.exe");
            c.arg(file);
            return Ok(c);
        }
        #[cfg(unix)]
        SYSTEM => {
            let mut c = Command::new("xdg-open");
            c.arg(file);
            return Ok(c);
        }
        CUSTOM => return custom(pref, file, line, col),
        _ => {}
    }
    let e = EDITORS.iter().find(|e| e.id == pref.editor).ok_or_else(|| format!("unknown editor {}", pref.editor))?;
    let exe = find_app(e).ok_or_else(|| format!("{} is not installed", e.label))?;
    let mut c = Command::new(exe);
    let at = format!("{file}:{line}:{col}");
    match e.open {
        // The VS Code family needs -g to read a line from the path; Zed does not.
        Open::Url("zed") | Open::Subl => c.arg(at),
        Open::Url(_) => c.args(["-g", &at]),
        Open::JetBrains => c.args(["--line", &line.to_string(), "--column", &col.to_string(), file]),
        Open::Xed | Open::App => c.arg(file),
    };
    Ok(c)
}

fn custom(pref: &EditorPref, file: &str, line: u32, col: u32) -> Result<Command, String> {
    if !pref.command.contains("{file}") {
        return Err("the custom editor command needs {file} in it (Settings)".into());
    }
    #[cfg(unix)]
    {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &fill(&pref.command, file, line, col)]);
        Ok(c)
    }
    #[cfg(windows)]
    {
        let words = fill(&pref.command, file, line, col);
        // Most editors' commands are batch files, which must be named in full.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = [PathBuf::new()].into_iter().chain(std::env::split_paths(&path));
        let exe = dirs
            .flat_map(|d| ["", ".exe", ".cmd", ".bat"].map(|e| d.join(format!("{}{e}", words[0]))))
            .find(|p| p.is_absolute() && p.extension().is_some() && p.is_file())
            .ok_or_else(|| format!("{} was not found on the PATH", words[0]))?;
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(exe);
        c.args(&words[1..]).creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        Ok(c)
    }
}

/// The command that opens `file` at `line`:`col` with `pref`.
#[cfg(target_os = "macos")]
fn command(pref: &EditorPref, file: &str, line: u32, col: u32) -> Result<Command, String> {
    let open = |args: &[&str]| {
        let mut c = Command::new("/usr/bin/open");
        c.args(args);
        c
    };
    match pref.editor.as_str() {
        SYSTEM => return Ok(open(&[file])),
        CUSTOM => return custom(pref, file, line, col),
        _ => {}
    }
    let e = EDITORS.iter().find(|e| e.id == pref.editor).ok_or_else(|| format!("unknown editor {}", pref.editor))?;
    let app = find_app(e).ok_or_else(|| format!("{} is not installed", e.label))?;
    Ok(match e.open {
        Open::Url(scheme) => open(&[&format!("{scheme}://file{}:{line}:{col}", percent_path(file))]),
        Open::Subl => {
            let mut c = Command::new(app.join("Contents/SharedSupport/bin/subl"));
            c.arg(format!("{file}:{line}:{col}"));
            c
        }
        Open::Xed => {
            let mut c = Command::new("/usr/bin/xed");
            c.args(["-l", &line.to_string(), file]);
            c
        }
        Open::JetBrains => {
            let exe = jetbrains_exe(&app).ok_or_else(|| format!("{} could not be started", e.label))?;
            let mut c = Command::new(exe);
            c.args(["--line", &line.to_string(), "--column", &col.to_string(), file]);
            c
        }
        Open::App => open(&["-a", &app.to_string_lossy(), file]),
    })
}

pub fn open_file(pref: &EditorPref, file: &str, line: Option<u32>, col: Option<u32>) -> Result<(), String> {
    if !Path::new(file).is_absolute() || !Path::new(file).exists() {
        return Err(format!("{file} is not a file on this computer"));
    }
    #[cfg(windows)]
    if pref.editor == SYSTEM && is_document(file) {
        return crate::win::shell_open(file);
    }
    let c = command(pref, file, line.unwrap_or(1).max(1), col.unwrap_or(1).max(1))?;
    spawn(c)
}

/// Starts a launcher and collects it when it exits, so it leaves no zombie behind.
fn spawn(mut c: Command) -> Result<(), String> {
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn reveal(file: &str) -> Result<(), String> {
    if !Path::new(file).is_absolute() || !Path::new(file).exists() {
        return Err(format!("{file} is not a file on this computer"));
    }
    #[cfg(target_os = "macos")]
    let c = {
        let mut c = Command::new("/usr/bin/open");
        c.args(["-R", file]);
        c
    };
    #[cfg(windows)]
    let c = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("explorer.exe");
        // Explorer wants the quotes around the path alone; a path cannot hold any.
        c.raw_arg(format!("/select,\"{}\"", file.replace('/', "\\")));
        c
    };
    // Linux has no common way to select a file in the file manager: open its folder.
    #[cfg(not(any(target_os = "macos", windows)))]
    let c = {
        let mut c = Command::new("xdg-open");
        c.arg(Path::new(file).parent().unwrap_or_else(|| Path::new("/")));
        c
    };
    spawn(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_custom_commands_carry_the_line() {
        assert_eq!(percent_path("/Users/me/My Proj/a#b.rs"), "/Users/me/My%20Proj/a%23b.rs");
        #[cfg(unix)]
        assert_eq!(fill("nvim +{line} {file}", "/tmp/it's here.rs", 12, 3), r"nvim +12 '/tmp/it'\''s here.rs'");
        #[cfg(windows)]
        {
            let words = fill(r#""C:\My Tools\ed.exe" -g {file}:{line}:{col}"#, r"C:\a b\%PATH%&x.rs", 12, 3);
            assert_eq!(words, [r"C:\My Tools\ed.exe", "-g", r"C:\a b\%PATH%&x.rs:12:3"]);
            assert!(
                is_document("C:\\x\\README.MD") && !is_document("C:\\x\\run.js") && !is_document("C:\\x\\Makefile")
            );
        }
        let pref = EditorPref { editor: CUSTOM.into(), command: "nvim".into() };
        assert!(command(&pref, "/tmp/x", 1, 1).is_err());
    }
}

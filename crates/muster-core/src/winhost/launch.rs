//! Turning an argv into a Windows command line: finding the program, seeing through
//! npm's `.cmd` launchers, and quoting.

use std::path::{Path, PathBuf};

const EXTS: [&str; 4] = ["exe", "com", "cmd", "bat"];

fn with_ext(p: &Path) -> Option<PathBuf> {
    let known = p.extension().is_some_and(|e| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)));
    if known {
        return p.is_file().then(|| p.to_path_buf());
    }
    // npm also puts an extensionless shell script beside its `.cmd`; that one is not
    // runnable here.
    EXTS.iter().map(|e| PathBuf::from(format!("{}.{e}", p.display()))).find(|p| p.is_file())
}

/// The program `name` stands for: a path, or a name looked up on `PATH`. The current
/// folder is not searched (a project must not be able to replace `claude`).
pub fn find_program(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return with_ext(p);
    }
    if name.contains(['/', '\\']) {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|d| d.is_absolute()).find_map(|d| with_ext(&d.join(name)))
}

fn is_batch(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// The program and leading arguments npm's `.cmd` launcher runs. Going through cmd.exe
/// would lose line breaks in a prompt and reinterpret `%` and `"`.
fn npm_shim(cmd: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(cmd).ok()?;
    let dir = cmd.parent()?;
    // `... & "%_prog%" --flag "%dp0%\node_modules\pkg\cli.js" %*`, or `"%dp0%\...\x.exe" %*`.
    let line = text.lines().rev().find(|l| l.trim_end().ends_with("%*"))?;
    let at = line.rfind("\"%dp0%\\")?;
    let rel = line[at + "\"%dp0%\\".len()..].split('"').next()?;
    let target = dir.join(rel);
    if !target.is_file() {
        return None;
    }
    let target_s = target.to_string_lossy().into_owned();
    if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return Some(vec![target_s]);
    }
    let (_, flags) = line[..at].rsplit_once("\"%_prog%\"")?;
    // The launcher runs node; anything else is left to cmd.exe.
    if !text.contains("node") {
        return None;
    }
    let node = Some(dir.join("node.exe")).filter(|p| p.is_file()).or_else(|| find_program("node"))?;
    let mut out = vec![node.to_string_lossy().into_owned()];
    out.extend(flags.split_whitespace().map(str::to_string));
    out.push(target_s);
    Some(out)
}

/// What to start for `name`: the program, and the arguments that come before the caller's.
pub fn program(name: &str) -> Option<Vec<String>> {
    let p = find_program(name)?;
    if is_batch(&p) {
        if let Some(v) = npm_shim(&p) {
            return Some(v);
        }
    }
    Some(vec![p.to_string_lossy().into_owned()])
}

/// Appends `arg` quoted the way the C runtime takes a command line apart.
fn push_quoted(out: &mut String, arg: &str) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
        } else {
            if c == '"' {
                out.extend(std::iter::repeat_n('\\', slashes + 1));
            }
            slashes = 0;
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
}

pub fn command_line(argv: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in argv.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_quoted(&mut out, a);
    }
    out
}

/// A command line that runs a batch file through cmd.exe, with nothing in the arguments
/// left for cmd.exe to interpret.
fn batch_line(script: &Path, args: &[String]) -> Result<String, String> {
    let script = script.to_string_lossy();
    if script.contains(['"', '%']) {
        return Err(format!("{script}: a path with these characters cannot be started"));
    }
    let mut out = format!("cmd.exe /e:ON /v:OFF /d /c \"\"{script}\"");
    for a in args {
        if a.contains(['\r', '\n', '\0']) {
            return Err(format!("{script} is a batch file, which cannot take text with line breaks"));
        }
        out.push_str(" \"");
        let mut slashes = 0;
        for c in a.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', slashes));
                    out.push('"');
                    slashes = 0;
                }
                // `%` starts a variable; this expands to nothing and leaves the sign.
                '%' => {
                    out.push_str("%%cd:~,");
                    slashes = 0;
                }
                _ => slashes = 0,
            }
            out.push(c);
        }
        out.extend(std::iter::repeat_n('\\', slashes));
        out.push('"');
    }
    out.push('"');
    Ok(out)
}

/// The command line for `argv`, or why it cannot be run.
pub fn resolve(argv: &[String]) -> Result<String, String> {
    let (name, args) = argv.split_first().ok_or("nothing to run")?;
    let program = find_program(name).ok_or_else(|| format!("{name} was not found on this computer's PATH"))?;
    if !is_batch(&program) {
        let mut all = vec![program.to_string_lossy().into_owned()];
        all.extend_from_slice(args);
        return Ok(command_line(&all));
    }
    if let Some(mut all) = npm_shim(&program) {
        all.extend_from_slice(args);
        return Ok(command_line(&all));
    }
    batch_line(&program, args)
}

/// The shell for "Shell" cards: `MUSTER_SHELL`, else PowerShell 7, else Windows
/// PowerShell. `$SHELL` is not used: inside Git Bash it holds a path Windows cannot run.
pub fn shell() -> String {
    std::env::var("MUSTER_SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| find_program("pwsh").map(|p| p.to_string_lossy().into_owned()))
        .or_else(|| find_program("powershell").map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "cmd.exe".into())
}

fn is_powershell(shell: &str) -> bool {
    Path::new(shell).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("pwsh") || s.eq_ignore_ascii_case("powershell"))
}

/// An interactive shell, which first shows `note`.
pub fn shell_argv(shell: &str, note: Option<&str>) -> Vec<String> {
    let mut v = vec![shell.to_string()];
    if is_powershell(shell) {
        v.push("-NoLogo".into());
        if let Some(n) = note {
            v.extend(["-NoExit".into(), "-Command".into(), format!("Write-Host '{}'", n.replace('\'', "''"))]);
        }
    }
    v
}

/// Git for Windows' bash, never the `bash.exe` in System32 (that one is WSL).
pub fn git_bash() -> Option<PathBuf> {
    let configured = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let beside_git = find_program("git").and_then(|g| Some(g.parent()?.parent()?.join("bin").join("bash.exe")));
    let usual = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Git").join("bin").join("bash.exe"));
    [configured, beside_git, usual].into_iter().flatten().find(|p| p.is_file())
}

/// Writes a project's setup script next to `base` and returns the argv that runs it:
/// Git Bash for a script starting with `#!`, PowerShell otherwise.
pub fn setup_argv(script: &str, base: &Path) -> std::io::Result<Vec<String>> {
    let text = script.replace("\r\n", "\n");
    if text.starts_with("#!") {
        let bash = git_bash().ok_or_else(|| {
            std::io::Error::other("the worktree setup script starts with #!, which needs Git for Windows")
        })?;
        let path = base.with_extension("sh");
        std::fs::write(&path, text)?;
        return Ok(vec![bash.to_string_lossy().into_owned(), "-l".into(), path.to_string_lossy().replace('\\', "/")]);
    }
    let path = base.with_extension("ps1");
    // The mark at the start tells Windows PowerShell the file is UTF-8. A script's exit
    // code is otherwise 0 even when its last program failed.
    std::fs::write(
        &path,
        format!("\u{feff}{text}\nif ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }}\n").replace('\n', "\r\n"),
    )?;
    let ps = find_program("pwsh").or_else(|| find_program("powershell"));
    let ps = ps.ok_or_else(|| std::io::Error::other("PowerShell was not found"))?;
    Ok([&ps.to_string_lossy(), "-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &path.to_string_lossy()]
        .iter()
        .map(|s| s.to_string())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn quoting() {
        assert_eq!(command_line(&v(&["a", "b c", ""])), r#"a "b c" """#);
        assert_eq!(command_line(&v(&[r#"say "hi""#])), r#""say \"hi\"""#);
        assert_eq!(command_line(&v(&[r"C:\a b\"])), r#""C:\a b\\""#);
        assert_eq!(command_line(&v(&[r"C:\x\"])), r"C:\x\");
        assert_eq!(command_line(&v(&["two\nlines"])), "\"two\nlines\"");
    }

    #[test]
    fn batch_arguments_are_inert() {
        let l = batch_line(Path::new(r"C:\t\x.cmd"), &v(&["%PATH%", r#"a" & calc"#])).unwrap();
        assert_eq!(l, r#"cmd.exe /e:ON /v:OFF /d /c ""C:\t\x.cmd" "%%cd:~,%PATH%%cd:~,%" "a"" & calc"""#);
        assert!(batch_line(Path::new(r"C:\t\x.cmd"), &v(&["a\nb"])).is_err());
    }

    #[test]
    fn npm_launchers_are_seen_through() {
        let dir = std::env::temp_dir().join(format!("muster-shim-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(r"node_modules\p")).unwrap();
        std::fs::write(dir.join("node.exe"), "").unwrap();
        std::fs::write(dir.join(r"node_modules\p\cli.js"), "").unwrap();
        std::fs::write(dir.join("p"), "#!/bin/sh\n").unwrap();
        std::fs::write(
            dir.join("p.cmd"),
            "@ECHO off\r\nSET \"_prog=node\"\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\" --no-warnings \"%dp0%\\node_modules\\p\\cli.js\" %*\r\n",
        )
        .unwrap();
        let prog = dir.join("p").to_string_lossy().into_owned();
        let line = resolve(&[prog, "50% of\nlines".into()]).unwrap();
        let d = dir.display();
        assert_eq!(line, format!("{d}\\node.exe --no-warnings {d}\\node_modules\\p\\cli.js \"50% of\nlines\""));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

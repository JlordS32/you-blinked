use crate::procs::Proc;

const KINDS: [&str; 11] =
    [".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".mjs", ".wsf", ".py", ".pyw", ".sh"];
const WINDOWS_SHELLS: [&str; 6] =
    ["cmd.exe", "powershell.exe", "wscript.exe", "cscript.exe", "mshta.exe", "rundll32.exe"];
const POWERSHELL_FLAGS_WITH_VALUES: [&str; 9] = [
    "executionpolicy",
    "ep",
    "windowstyle",
    "version",
    "configurationname",
    "inputformat",
    "outputformat",
    "psconsolefile",
    "workingdirectory",
];

const INTERPRETERS: [&str; 6] = ["python", "java", "node", "perl", "ruby", "php"];
const FLAGS_WITH_VALUES: [&str; 8] =
    ["-r", "--require", "--import", "--loader", "--experimental-loader", "--env-file", "-X", "-W"];

#[derive(Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub path: Option<String>,
}

pub fn is_windows_shell(proc: &Proc) -> bool {
    WINDOWS_SHELLS.iter().any(|s| proc.is(s))
}

pub fn takes_commands(proc: &Proc) -> bool {
    let name = proc.name.to_ascii_lowercase();
    let is_interpreter = INTERPRETERS.iter().any(|i| name.starts_with(i));
    is_interpreter || is_windows_shell(proc) || run_by(proc, "").is_some()
}

pub fn of(proc: &Proc) -> Option<Script> {
    let file = run_by(proc, arguments(proc))??;
    let file = file.trim_matches('\'');
    let lower = file.to_ascii_lowercase();
    let kind = KINDS.iter().find(|k| lower.ends_with(**k))?;
    let name = file.rsplit(['\\', '/']).next()?.to_string();
    let is_full = file.get(1..3) == Some(":\\") || file.starts_with("\\\\");
    (name.len() > kind.len()).then(|| Script { name, path: is_full.then(|| file.to_string()) })
}

fn run_by(proc: &Proc, arguments: &str) -> Option<Option<String>> {
    match proc.name.to_ascii_lowercase().as_str() {
        "cmd.exe" => Some(by_cmd(arguments)),
        "powershell.exe" | "pwsh.exe" => Some(by_powershell(arguments)),
        "wscript.exe" | "cscript.exe" => Some(first_plain(arguments, '/')),
        "python.exe" | "pythonw.exe" | "py.exe" | "node.exe" | "bash.exe" | "sh.exe" => {
            Some(first_plain(arguments, '-'))
        }
        _ => None,
    }
}

fn arguments(proc: &Proc) -> &str {
    let command = proc.command.trim();
    let bare = command.trim_start_matches('"');
    match bare.get(..proc.path.len()) {
        Some(start) if !start.is_empty() && start.eq_ignore_ascii_case(&proc.path) => {
            bare[start.len()..].trim_start_matches('"')
        }
        _ => next_word(command).map_or("", |(_, rest)| rest),
    }
}

fn next_word(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    if let Some(inside) = text.strip_prefix('"') {
        let end = inside.find('"').unwrap_or(inside.len());
        return Some((inside[..end].to_string(), inside.get(end + 1..).unwrap_or("")));
    }
    let end = text.find(|c: char| c.is_whitespace() || "&|<>".contains(c)).unwrap_or(text.len());
    (end > 0).then(|| (text[..end].to_string(), &text[end..]))
}

fn by_cmd(arguments: &str) -> Option<String> {
    let mut rest = arguments;
    loop {
        let (word, after) = next_word(rest)?;
        let flag = word.to_ascii_lowercase();
        if !flag.starts_with('/') {
            return None;
        }
        if flag.starts_with("/c") || flag.starts_with("/k") {
            let start = rest.len() - rest.trim_start().len() + 2;
            rest = rest[start..].trim_start();
            break;
        }
        rest = after;
    }
    if rest.starts_with("\"\"") {
        rest = &rest[1..];
    } else if rest.starts_with('"') && rest[1..].trim_end().ends_with('"') {
        let inside = rest[1..].trim_end();
        let inside = &inside[..inside.len() - 1];
        if !inside.contains('"') && !is_one_file(inside) {
            rest = inside;
        }
    }
    let (word, after) = next_word(rest.trim_start_matches('@'))?;
    if word.eq_ignore_ascii_case("call") {
        return next_word(after).map(|w| w.0);
    }
    Some(word)
}

fn is_one_file(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    KINDS.iter().filter(|k| lower.ends_with(**k)).any(|k| lower.matches(k).count() == 1)
        && lower.get(1..3) == Some(":\\")
        && lower.matches(":\\").count() == 1
}

fn by_powershell(arguments: &str) -> Option<String> {
    let mut rest = arguments;
    loop {
        let (word, after) = next_word(rest)?;
        let Some(flag) = word.strip_prefix(['-', '/']) else { return called(rest) };
        let flag = flag.to_ascii_lowercase();
        if !flag.is_empty() && "file".starts_with(&flag) {
            return next_word(after).map(|w| w.0);
        }
        if !flag.is_empty() && "command".starts_with(&flag) {
            return called(after);
        }
        let has_value = flag.len() > 1 && POWERSHELL_FLAGS_WITH_VALUES.iter().any(|f| f.starts_with(&flag))
            || flag == "w";
        rest = if has_value { next_word(after)?.1 } else { after };
    }
}

fn called(text: &str) -> Option<String> {
    if let Some((word, _)) = next_word(text).filter(|(word, _)| is_one_file(word)) {
        return Some(word);
    }
    let text = text.trim_start().trim_start_matches(['"', '&', '.', '{', ' ']);
    if let Some(inside) = text.strip_prefix('\'') {
        return inside.split('\'').next().map(str::to_string);
    }
    let end = text.find(|c: char| c.is_whitespace() || "\"&|;<>}".contains(c)).unwrap_or(text.len());
    Some(text[..end].to_string())
}

fn first_plain(arguments: &str, flag: char) -> Option<String> {
    let mut rest = arguments;
    loop {
        let (word, after) = next_word(rest)?;
        if ["-c", "-m", "-e", "-p"].contains(&word.as_str()) {
            return None;
        }
        if FLAGS_WITH_VALUES.contains(&word.as_str()) {
            rest = next_word(after)?.1;
            continue;
        }
        if !word.starts_with(flag) {
            return Some(word);
        }
        rest = after;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, command: &str) -> Option<String> {
        of(&Proc { name: name.into(), command: command.into(), ..Default::default() }).map(|s| s.name)
    }

    #[test]
    fn finds_the_script_that_runs() {
        let cases = [
            ("cmd.exe", r#"cmd /c ""C:\My Tools\night update.bat" now""#, "night update.bat"),
            ("cmd.exe", r#""cmd.exe" /c "C:\My Tools\night update.bat""#, "night update.bat"),
            ("cmd.exe", r#"cmd /c "C:\x\go.bat now""#, "go.bat"),
            ("cmd.exe", r"C:\Windows\system32\cmd.exe /d /s /c C:\x\go.CMD & echo hi", "go.CMD"),
            ("cmd.exe", "cmd /c call setup.bat", "setup.bat"),
            (
                "powershell.exe",
                "powershell -NoProfile -ExecutionPolicy Bypass -File sync.ps1 -Quiet",
                "sync.ps1",
            ),
            ("powershell.exe", r"powershell -w hidden C:\x\sync.ps1", "sync.ps1"),
            ("powershell.exe", r#"powershell -Command "& 'C:\my x\sync.ps1' -Now""#, "sync.ps1"),
            ("wscript.exe", r#""C:\Windows\System32\WScript.exe" //B "C:\a b\run.vbs""#, "run.vbs"),
            ("powershell.exe", r#"powershell "C:\a b\x.ps1""#, "x.ps1"),
            ("node.exe", "node -r ./hook.js app.js", "app.js"),
            ("python.exe", "python -X utf8 tool.py", "tool.py"),
            ("python.exe", "python -u main.py --log other.js", "main.py"),
        ];
        for (name, command, expected) in cases {
            assert_eq!(run(name, command).as_deref(), Some(expected), "{command}");
        }
    }

    #[test]
    fn does_not_mistake_other_files_for_the_script() {
        let cases = [
            ("cmd.exe", r"cmd /c del C:\x\old.bat"),
            ("cmd.exe", r"cmd /c C:\tools\sync.exe --config C:\c\main.py"),
            ("cmd.exe", r"cmd /c echo hi > C:\t\a.js"),
            ("cmd.exe", "cmd /c ping localhost"),
            ("cmd.exe", "cmd"),
            ("cmd.exe", "cmd /c .bat"),
            ("powershell.exe", r"powershell -Command Remove-Item C:\x\a.ps1"),
            ("node.exe", "node config.json"),
            ("node.exe", "node -e require('./a.js')"),
            ("ping.exe", "ping a.bat"),
        ];
        for (name, command) in cases {
            assert_eq!(run(name, command), None, "{command}");
        }
    }

    #[test]
    fn knows_where_the_script_is() {
        let at = |path: &str, command: &str| {
            let (name, path) = (path.rsplit('\\').next().unwrap().to_string(), path.to_string());
            of(&Proc { name, path, command: command.into(), ..Default::default() }).unwrap().path
        };
        let cmd = r"C:\Windows\System32\cmd.exe";
        assert_eq!(at(cmd, r"cmd /c C:\x\go.cmd").as_deref(), Some(r"C:\x\go.cmd"));
        assert_eq!(at(cmd, "cmd /c go.cmd"), None);
        let node = r"C:\Program Files\nodejs\node.exe";
        let command = r"C:\Program Files\nodejs\node.exe C:\x\a.js";
        assert_eq!(at(node, command).as_deref(), Some(r"C:\x\a.js"));
    }
}

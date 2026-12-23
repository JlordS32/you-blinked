use crate::procs::Proc;

pub fn hidden_powershell(proc: &Proc) -> Option<String> {
    let mut words = proc.command.split_whitespace();
    if proc.is("powershell.exe") || proc.is("pwsh.exe") {
        words.next();
    } else {
        words.find(|word| is_powershell(word))?;
    }
    while let Some(word) = words.next() {
        if is_encoded_flag(word) {
            return decode(words.next()?.trim_matches('"')).filter(|text| looks_like_a_command(text));
        }
        if ends_the_flags(word) {
            return None;
        }
    }
    None
}

fn is_powershell(word: &str) -> bool {
    let word = word.trim_matches('"').to_ascii_lowercase();
    let name = word.rsplit(['\\', '/']).next().unwrap_or_default();
    ["powershell", "powershell.exe", "pwsh", "pwsh.exe"].contains(&name)
}

fn ends_the_flags(word: &str) -> bool {
    let Some(flag) = word.strip_prefix(['-', '/']) else { return false };
    let flag = flag.to_ascii_lowercase();
    !flag.is_empty() && ("file".starts_with(&flag) || "command".starts_with(&flag))
}

fn looks_like_a_command(text: &str) -> bool {
    text.chars().filter(char::is_ascii).count() * 2 >= text.chars().count()
}

fn is_encoded_flag(word: &str) -> bool {
    let Some(flag) = word.strip_prefix(['-', '/', '\u{2013}', '\u{2014}']) else { return false };
    let flag = flag.to_ascii_lowercase();
    flag == "ec" || (!flag.is_empty() && "encodedcommand".starts_with(&flag))
}

fn decode(text: &str) -> Option<String> {
    let bytes = base64(text)?;
    let wide: Vec<u16> = bytes.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
    let text = String::from_utf16(&wide).ok()?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = (held << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, command: &str) -> Option<String> {
        hidden_powershell(&Proc { name: name.into(), command: command.into(), ..Default::default() })
    }

    #[test]
    fn reads_scrambled_commands() {
        let code = "ZABpAHIAIAAiAGMAOgBcACIA";
        for flag in ["-enc", "-e", "-EncodedCommand", "/ec"] {
            let command = format!("powershell.exe -NoProfile {flag} {code}");
            assert_eq!(read("PowerShell.exe", &command).as_deref(), Some("dir \"c:\\\""));
        }
        assert_eq!(read("cmd.exe", &format!("cmd -e {code}")), None);
        let inside = format!(r"cmd /c C:\W\powershell.exe -w hidden -enc {code}");
        assert_eq!(read("cmd.exe", &inside).as_deref(), Some("dir \"c:\\\""));
        assert_eq!(read("powershell.exe", "powershell -ExecutionPolicy Bypass -File a.ps1"), None);
        assert_eq!(read("powershell.exe", "powershell -enc !!!"), None);
        assert_eq!(read("powershell.exe", &format!("powershell -File b.ps1 -e {code}")), None);
        assert_eq!(read("powershell.exe", "powershell b.ps1 -e production"), None);
    }
}

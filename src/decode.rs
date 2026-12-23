use crate::procs::Proc;

pub fn hidden_powershell(proc: &Proc) -> Option<String> {
    if !proc.is("powershell.exe") && !proc.is("pwsh.exe") {
        return None;
    }
    let mut words = proc.command.split_whitespace().skip(1);
    while let Some(word) = words.next() {
        if is_encoded_flag(word) {
            return decode(words.next()?.trim_matches('"'));
        }
    }
    None
}

fn is_encoded_flag(word: &str) -> bool {
    let Some(flag) = word.strip_prefix(['-', '/', '\u{2013}', '\u{2014}']) else { return false };
    let flag = flag.to_ascii_lowercase();
    flag == "ec" || (!flag.is_empty() && "encodedcommand".starts_with(&flag))
}

fn decode(text: &str) -> Option<String> {
    let bytes = base64(text)?;
    let wide: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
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
        assert_eq!(read("powershell.exe", "powershell -ExecutionPolicy Bypass -File a.ps1"), None);
        assert_eq!(read("powershell.exe", "powershell -enc !!!"), None);
    }
}

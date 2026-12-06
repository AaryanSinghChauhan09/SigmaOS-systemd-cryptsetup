//! `/etc/crypttab` parsing — static encrypted-filesystem
//! configuration consumed by systemd-cryptsetup/systemd-cryptsetup-generator.
//!
//! Format (crypttab(5)):
//!   `<name> <device> <password|keyfile|none|luks-UUID> <options>`
//! Options are comma-separated `key=value` pairs or bare flags
//! (`luks`, `tcrypt`, `plain`, `veracrypt`, `bitlk`, `discard`, …).

use std::fmt;

/// Filesystem type implied by the options/type field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsType {
    Luks,
    Luks2,
    Plain,
    Tcrypt,
    VeraCrypt,
    Bitlk,
    Verity,
}

/// One crypttab entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrypttabEntry {
    /// Mapped device name (e.g. `data` → `/dev/mapper/data`).
    pub name: String,
    /// Backing device path or spec (may contain spaces escaped as `\x20`).
    pub device: String,
    /// Third field: `none`, keyfile path, or `luks-<uuid>` source.
    pub password_field: String,
    /// Ordered options as (key, optional value); bare flags have `None`.
    pub options: Vec<(String, Option<String>)>,
}

impl CrypttabEntry {
    /// Filesystem type: explicit type option wins, else infer from the
    /// password field (`luks-…` ⇒ LUKS).
    pub fn fs_type(&self) -> Option<FsType> {
        for (k, v) in &self.options {
            if k == "type" {
                return match v.as_deref() {
                    Some("luks2") => Some(FsType::Luks2),
                    Some("luks") => Some(FsType::Luks),
                    Some("plain") => Some(FsType::Plain),
                    Some("tcrypt") => Some(FsType::Tcrypt),
                    Some("veracrypt") => Some(FsType::VeraCrypt),
                    Some("bitlk") => Some(FsType::Bitlk),
                    Some("verity") => Some(FsType::Verity),
                    _ => None,
                };
            }
        }
        // Bare type flags are also accepted by systemd.
        for (k, _) in &self.options {
            match k.as_str() {
                "luks" => return Some(FsType::Luks),
                "luks2" => return Some(FsType::Luks2),
                "plain" => return Some(FsType::Plain),
                "tcrypt" => return Some(FsType::Tcrypt),
                "veracrypt" => return Some(FsType::VeraCrypt),
                "bitlk" => return Some(FsType::Bitlk),
                "verity" => return Some(FsType::Verity),
                _ => {}
            }
        }
        // `luks-UUID` is a device-field token (and accepted in the
        // password field by some parsers).
        if self.device.starts_with("luks-") || self.password_field.starts_with("luks-") {
            Some(FsType::Luks)
        } else {
            None
        }
    }

    /// Look up an option value by key.
    pub fn option(&self, key: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.as_deref())
    }

    /// Whether a bare flag option is present.
    pub fn has_flag(&self, flag: &str) -> bool {
        self.options.iter().any(|(k, v)| k == flag && v.is_none())
    }

    /// Serialize back to a crypttab line.
    pub fn to_line(&self) -> String {
        let mut out = format!("{} {} {}", self.name, self.device, self.password_field);
        if !self.options.is_empty() {
            out.push(' ');
            let opts: Vec<String> = self
                .options
                .iter()
                .map(|(k, v)| match v {
                    Some(val) => format!("{k}={val}"),
                    None => k.clone(),
                })
                .collect();
            out.push_str(&opts.join(","));
        }
        out
    }
}

/// Parse failure with 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrypttabError {
    pub line: usize,
    pub reason: String,
}

impl fmt::Display for CrypttabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}
impl std::error::Error for CrypttabError {}

fn err(line: usize, reason: impl Into<String>) -> CrypttabError {
    CrypttabError {
        line,
        reason: reason.into(),
    }
}

/// Unescape crypttab `\xNN`/`\\` sequences in a field.
pub fn unescape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('x') => {
                    let h: String = chars.by_ref().take(2).collect();
                    if let Ok(n) = u8::from_str_radix(&h, 16) {
                        out.push(n as char);
                    }
                }
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Escape a field for crypttab output (space → `\x20`, `\` → `\\`).
pub fn escape(field: &str) -> String {
    let mut out = String::new();
    for c in field.chars() {
        match c {
            ' ' => out.push_str("\\x20"),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out
}

/// Split a line into fields honoring `\x20` escapes (crypttab uses
/// shell-like word splitting where escaped spaces don't split).
fn split_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                cur.push('\\');
                if let Some(n) = chars.next() {
                    cur.push(n);
                    if n == 'x' {
                        for _ in 0..2 {
                            if let Some(h) = chars.next() {
                                cur.push(h);
                            }
                        }
                    }
                }
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    fields.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        fields.push(cur);
    }
    fields
}

fn parse_options(
    field: &str,
    lineno: usize,
) -> Result<Vec<(String, Option<String>)>, CrypttabError> {
    let mut out = Vec::new();
    for opt in field.split(',') {
        let opt = opt.trim();
        if opt.is_empty() {
            continue;
        }
        match opt.split_once('=') {
            Some((k, v)) => {
                if k.is_empty() {
                    return Err(err(lineno, format!("empty option key in {opt:?}")));
                }
                out.push((k.to_string(), Some(v.to_string())));
            }
            None => out.push((opt.to_string(), None)),
        }
    }
    Ok(out)
}

/// Parse `/etc/crypttab` content.
pub fn parse(text: &str) -> Result<Vec<CrypttabEntry>, CrypttabError> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let lineno = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = split_fields(line);
        if fields.len() < 3 {
            return Err(err(
                lineno,
                format!("expected at least 3 fields, got {}", fields.len()),
            ));
        }
        let options = if fields.len() > 3 {
            parse_options(&fields[3], lineno)?
        } else {
            Vec::new()
        };
        out.push(CrypttabEntry {
            name: unescape(&fields[0]),
            device: unescape(&fields[1]),
            password_field: unescape(&fields[2]),
            options,
        });
    }
    Ok(out)
}

/// `crypttab` names become `/dev/mapper/<name>`.
pub fn mapper_path(name: &str) -> String {
    format!("/dev/mapper/{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_typical_crypttab_aaa() {
        let text = "# encrypted volumes\ndata /dev/sda2 none luks,discard\nswap /dev/sdb1 /run/cryptsetup/swap.key plain,size=256\n";
        let v = parse(text).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].name, "data");
        assert_eq!(v[0].device, "/dev/sda2");
        assert_eq!(v[0].password_field, "none");
        assert_eq!(v[0].fs_type(), Some(FsType::Luks));
        assert!(v[0].has_flag("discard"));
        assert_eq!(v[1].option("size"), Some("256"));
        assert_eq!(v[1].fs_type(), Some(FsType::Plain));
    }

    #[test]
    fn escaped_spaces_in_device_aaa() {
        let v = parse("vol /dev/disk/by-label/My\\x20Disk none luks\n").unwrap();
        assert_eq!(v[0].device, "/dev/disk/by-label/My Disk");
    }

    #[test]
    fn luks_uuid_source_implies_luks_aaa() {
        let v = parse("root luks-12345678-1234-1234-1234-123456789abc none\n").unwrap();
        assert_eq!(v[0].fs_type(), Some(FsType::Luks));
        let v2 = parse("root /dev/sda3 luks-12345678-1234-1234-1234-123456789abc\n").unwrap();
        assert_eq!(v2[0].fs_type(), Some(FsType::Luks));
    }

    #[test]
    fn roundtrip_line_aaa() {
        let v = parse("data /dev/sda2 none luks,discard,x-systemd.device-timeout=10s\n").unwrap();
        assert_eq!(
            v[0].to_line(),
            "data /dev/sda2 none luks,discard,x-systemd.device-timeout=10s"
        );
    }

    #[test]
    fn too_few_fields_fails_aaa() {
        assert!(parse("name /dev/sda1\n").is_err());
    }

    #[test]
    fn comments_and_blanks_skipped_aaa() {
        let v = parse("\n# comment\n\nvol /dev/x none plain\n").unwrap();
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn mapper_path_format_aaa() {
        assert_eq!(mapper_path("data"), "/dev/mapper/data");
    }
}

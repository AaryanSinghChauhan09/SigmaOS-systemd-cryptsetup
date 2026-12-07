// SPDX-License-Identifier: GPL-3.0-or-later
//! `cryptsetup` backend and systemd-cryptsetup-generator modeling.

use crate::crypttab::{mapper_path, CrypttabEntry, FsType};
use std::io;
use std::path::Path;
use std::process::Command;

/// Path to the cryptsetup binary.
pub fn cryptsetup_bin() -> String {
    std::env::var("SIGMAOS_CRYPTSETUP").unwrap_or_else(|_| "cryptsetup".into())
}

/// `cryptsetup isLuks <device>` → Ok(true/false).
pub fn is_luks(device: impl AsRef<Path>) -> io::Result<bool> {
    let out = Command::new(cryptsetup_bin())
        .arg("isLuks")
        .arg(device.as_ref())
        .output()?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        )),
    }
}

/// `cryptsetup luksDump <device>` → raw header dump.
pub fn luks_dump(device: impl AsRef<Path>) -> io::Result<String> {
    let out = Command::new(cryptsetup_bin())
        .arg("luksDump")
        .arg(device.as_ref())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Parsed luksDump header (subset: version, cipher, keyslots, tokens).
#[derive(Debug, Clone, Default)]
pub struct LuksHeader {
    /// LUKS version (1 or 2).
    pub version: Option<u32>,
    /// Cipher spec (e.g. `aes-xts-plain64`).
    pub cipher: Option<String>,
    /// PBKDF used.
    pub pbkdf: Option<String>,
    /// Number of keyslots.
    pub keyslots: Vec<u32>,
    /// Whether tokens area exists (LUKS2).
    pub has_tokens: bool,
}

/// Parse `cryptsetup luksDump` output into [`LuksHeader`].
pub fn parse_luks_dump(text: &str) -> LuksHeader {
    let mut h = LuksHeader::default();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Version:") {
            h.version = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = t.strip_prefix("Cipher:") {
            h.cipher = Some(rest.trim().to_string());
        } else if let Some(rest) = t.strip_prefix("PBKDF:") {
            h.pbkdf = Some(rest.trim().to_string());
        } else if t.starts_with("Keyslots:") {
            // "Keyslots: 0 1 2" header line followed by per-slot lines, or inline list.
            for tok in t.strip_prefix("Keyslots:").unwrap_or("").split_whitespace() {
                if let Ok(n) = tok.parse() {
                    h.keyslots.push(n);
                }
            }
        } else if t.starts_with("Tokens:") {
            h.has_tokens = true;
        }
    }
    // LUKS2 dump lists " 0: luks2" style keyslot lines instead.
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.split_once(':') {
            if rest.1.trim_start().starts_with("luks") {
                if let Ok(n) = rest.0.trim().parse::<u32>() {
                    if !h.keyslots.contains(&n) {
                        h.keyslots.push(n);
                    }
                }
            }
        }
    }
    h.keyslots.sort_unstable();
    h
}

/// `cryptsetup luksFormat` argv (dry-run style — caller executes).
pub fn luks_format_argv(device: &str, cipher: &str, key_size: &str, pbkdf: &str) -> Vec<String> {
    vec![
        "luksFormat".into(),
        "--type".into(),
        "luks2".into(),
        "--cipher".into(),
        cipher.into(),
        "--key-size".into(),
        key_size.into(),
        "--pbkdf".into(),
        pbkdf.into(),
        device.into(),
    ]
}

/// `cryptsetup open` argv for a crypttab entry.
pub fn open_argv(entry: &CrypttabEntry) -> Vec<String> {
    let mut v = vec!["open".to_string(), "--type".to_string()];
    match entry.fs_type() {
        Some(FsType::Luks) | Some(FsType::Luks2) | None => v.push("luks2".into()),
        Some(FsType::Plain) => v.push("plain".into()),
        Some(FsType::Tcrypt) => v.push("tcrypt".into()),
        Some(FsType::VeraCrypt) => v.push("veracrypt".into()),
        Some(FsType::Bitlk) => v.push("bitlk".into()),
        Some(FsType::Verity) => v.push("verity".into()),
    }
    if !entry.device.starts_with("luks-") {
        v.push(entry.device.clone());
    }
    v.push(entry.name.clone());
    // Keyfile/token handling: `none` → interactive; `luks-<uuid>` (in the
    // device or password field) → token; other path → --key-file.
    let token_src = if entry.device.starts_with("luks-") {
        Some(entry.device.as_str())
    } else if entry.password_field.starts_with("luks-") {
        Some(entry.password_field.as_str())
    } else {
        None
    };
    match token_src {
        Some(f) => {
            v.push("--token-id".into());
            v.push(f.trim_start_matches("luks-").into());
        }
        None => match entry.password_field.as_str() {
            "none" => {}
            path => {
                v.push("--key-file".into());
                v.push(path.into());
            }
        },
    }
    v
}

/// systemd-cryptsetup-generator: unit name for a crypttab entry.
pub fn service_unit_name(entry_name: &str) -> String {
    format!("systemd-cryptsetup@{entry_name}.service")
}

/// `.device` unit name for the mapped device.
pub fn device_unit_name(entry_name: &str) -> String {
    let escaped = mapper_path(entry_name)
        .trim_start_matches("/dev/")
        .replace('/', "-");
    format!("dev-{escaped}.device")
}

/// Dependencies a generated cryptsetup unit would declare.
pub fn unit_dependencies(entry: &CrypttabEntry) -> Vec<String> {
    let deps = vec![device_unit_name(&entry.name)];
    if let Some(dev) = entry.option("x-systemd.device-timeout") {
        let _ = dev; // consumed by device unit, not a dep
    }
    if entry.has_flag("noauto") {
        // noauto removes the default dependencies pull but deps still exist.
    }
    deps
}

/// Check whether the mapped device node exists.
pub fn is_unlocked(entry_name: &str) -> bool {
    Path::new(&mapper_path(entry_name)).exists()
}

/// List entries whose mapper devices are currently unlocked.
pub fn unlocked_entries(entries: &[CrypttabEntry]) -> Vec<&CrypttabEntry> {
    entries.iter().filter(|e| is_unlocked(&e.name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypttab::parse;

    #[test]
    fn open_argv_luks_keyfile() {
        let v = parse("data /dev/sda2 /etc/keydata luks,discard\n").unwrap();
        let argv = open_argv(&v[0]);
        assert_eq!(argv[0], "open");
        assert!(argv.contains(&"--key-file".into()));
        assert!(argv.contains(&"/etc/keydata".into()));
    }

    #[test]
    fn open_argv_luks_uuid_token() {
        let v = parse("root luks-aaaa-bbbb none\n").unwrap();
        let argv = open_argv(&v[0]);
        assert!(argv.contains(&"--token-id".into()));
    }

    #[test]
    fn generator_names() {
        let e = parse("data /dev/sda2 none luks\n").unwrap();
        assert_eq!(
            service_unit_name(&e[0].name),
            "systemd-cryptsetup@data.service"
        );
        assert_eq!(device_unit_name(&e[0].name), "dev-mapper-data.device");
    }

    #[test]
    fn parse_luks_dump_luks2() {
        let dump = "LUKS header information\nVersion:        2\nCipher name:    aes\nCipher mode:    xts-plain64\nPBKDF:          argon2id\nKeyslots:\n 0: luks2\n 1: luks2\nTokens:\n 0: systemd-tpm2\n";
        let h = parse_luks_dump(dump);
        assert_eq!(h.version, Some(2));
        assert!(h.has_tokens);
        assert_eq!(h.keyslots, vec![0, 1]);
    }

    #[test]
    fn is_luks_bad_device_errors_cleanly() {
        // nonexistent device → isLuks exits 2 → Err (not panic)
        let r = is_luks("/nonexistent-xyz");
        assert!(r.is_err());
    }

    #[test]
    fn unlocked_entries_empty_on_no_crypttab() {
        // /etc/crypttab doesn't exist on this host; entries list is caller-provided.
        let v = parse("nosuchdev /dev/null none plain\n").unwrap();
        assert!(unlocked_entries(&v).is_empty());
    }
}

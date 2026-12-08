#![forbid(unsafe_code)]
//! sigmaos-systemd-cryptsetup — inspect /etc/crypttab encrypted-volume
//! configuration (systemd-cryptsetup-generator input).

use std::process::exit;
use systemd_cryptsetup::crypttab as ct;

const DEFAULT_FILE: &str = "/etc/crypttab";

fn opt_value(args: &[String], flag: &str, default: &str) -> String {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .unwrap_or_else(|| default.to_string())
}

fn usage() -> ! {
    eprintln!("usage: sigmaos-systemd-cryptsetup <command> [--file PATH]");
    eprintln!("commands:");
    eprintln!("  list                 list crypttab entries");
    eprintln!("  get <name>           show one entry");
    eprintln!("  types                show inferred filesystem types");
    eprintln!("  check                validate file parses");
    exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    let file = opt_value(&args, "--file", DEFAULT_FILE);
    let result: Result<(), String> = (|| {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
        let entries = ct::parse(&text).map_err(|e| format!("{file}: {e}"))?;
        match args[0].as_str() {
            "list" => {
                use std::io::Write;
                let mut out = std::io::BufWriter::new(std::io::stdout().lock());
                for e in &entries {
                    let ty = e
                        .fs_type()
                        .map(|t| format!("{t:?}"))
                        .unwrap_or_else(|| "?".into());
                    let _ = writeln!(
                        out,
                        "{}\t{}\t{}\t{} -> {}",
                        e.name,
                        ct::mapper_path(&e.name),
                        e.device,
                        ty,
                        e.password_field
                    );
                }
            }
            "get" => {
                let name = args.get(1).ok_or("usage: get <name>")?;
                match entries.iter().find(|e| e.name == *name) {
                    Some(e) => println!("{}", e.to_line()),
                    None => return Err(format!("{name}: no such crypttab entry")),
                }
            }
            "types" => {
                for e in &entries {
                    let ty = e
                        .fs_type()
                        .map(|t| format!("{t:?}"))
                        .unwrap_or_else(|| "unknown".into());
                    println!("{}\t{ty}", e.name);
                }
            }
            "check" => {
                println!(
                    "ok: {} crypttab entr{} parsed",
                    entries.len(),
                    if entries.len() == 1 { "y" } else { "ies" }
                );
            }
            other => return Err(format!("unknown command: {other}")),
        }
        Ok(())
    })();
    match result {
        Ok(()) => {}
        Err(e) => {
            eprintln!("sigmaos-systemd-cryptsetup: {e}");
            if e.starts_with("unknown command") {
                usage();
            }
            exit(1);
        }
    }
}

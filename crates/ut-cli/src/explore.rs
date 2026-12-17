use super::*;
use ut_engine::discovery::{Kind, Packet};

pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or_default();
    let path = PathBuf::from(
        positional(args.get(1..).unwrap_or_default(), 0)
            .ok_or_else(|| UtError::Usage("explore requires a command and packet path".into()))?,
    );
    let value = |flag: &str| {
        flag_value(args, flag).ok_or_else(|| UtError::Usage(format!("Missing {flag}")))
    };
    let index = |flag: &str| {
        value(flag)?
            .parse::<usize>()
            .map_err(|_| UtError::Usage(format!("Invalid index for {flag}")))
    };
    let mut packet = if sub == "new" {
        Packet::empty()
    } else {
        Packet::open(&path)?
    };
    match sub {
        "new" | "add" => {
            let file = PathBuf::from(value("--file")?);
            if fs::canonicalize(&file)? == fs::canonicalize(&path).unwrap_or_default() {
                return Err(UtError::Usage("Use a separate findings packet.".into()));
            }
            packet.add_file(&file)?;
        }
        "import" => packet.import_anchors(Path::new(&value("--file")?))?,
        "anchor" => {
            let kind = match value("--kind")?.as_str() {
                "name" => Kind::Name,
                "parallel" => Kind::Parallel,
                "glossary" => Kind::Glossary,
                "grammar" => Kind::Grammar,
                _ => {
                    return Err(UtError::Usage(
                        "Use name, glossary, grammar or parallel.".into(),
                    ));
                }
            };
            packet.anchor(
                index("--document")?,
                index("--line")?,
                value("--signal")?,
                value("--meaning")?,
                kind,
            )?;
        }
        "undo" => packet.undo(if flag_value(args, "--anchor-id").is_some() {
            Some(index("--anchor-id")?)
        } else {
            None
        })?,
        "compare" => {
            if flag_value(args, "--out").is_some() || has_flag(args, "--no-export") {
                return Err(UtError::Usage("Comparison is a read-only query.".into()));
            }
            let result = packet.compare_file(Path::new(&value("--file")?))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", ut_core::sanitize_terminal_text(&result.display()));
            }
            return Ok(());
        }
        "segment" => {
            if flag_value(args, "--out").is_some() || has_flag(args, "--no-export") {
                return Err(UtError::Usage("Segmentation is a read-only query.".into()));
            }
            let result =
                packet.segment(index("--document")?, index("--line")?, &value("--signal")?)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", ut_core::sanitize_terminal_text(&result.display()));
            }
            return Ok(());
        }
        "report" => {}
        _ => {
            return Err(UtError::Usage(
                "Use explore new, add, import, anchor, segment, compare, undo or report.".into(),
            ));
        }
    }
    if has_flag(args, "--no-export") {
        packet.restrict();
    }
    if let Some(out) = flag_value(args, "--out") {
        if sub != "report" {
            return Err(UtError::Usage("Only explore report accepts --out.".into()));
        }
        packet.save(Path::new(&out), false, true)?;
    }
    if sub != "report" {
        packet.save(&path, sub != "new", false)?;
    }
    let findings = packet.report();
    if json {
        println!("{}", serde_json::to_string_pretty(&findings)?);
    } else {
        println!("{}", findings["summary"].as_str().unwrap_or_default());
        for f in findings["findings"].as_array().into_iter().flatten() {
            println!(
                "{}  {}  {}  {}",
                f["signal"], f["status"], f["locations"], f["alternatives"]
            );
        }
    }
    Ok(())
}

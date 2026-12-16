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
        "report" => {}
        _ => {
            return Err(UtError::Usage(
                "Use explore new, add, import, anchor, undo or report.".into(),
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

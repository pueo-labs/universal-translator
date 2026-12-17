use super::*;
use ut_engine::discovery::{Kind, Packet};

pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or_default();
    if sub == "patterns" {
        return patterns(&args[1..], json);
    }
    if sub == "lab" {
        let integer = |flag: &str, default: u64| {
            flag_value(args, flag).map_or(Ok(default), |v| {
                v.parse::<u64>()
                    .map_err(|_| UtError::Usage(format!("Invalid {flag}")))
            })
        };
        let count = usize::try_from(integer("--seeds", 24)?)
            .map_err(|_| UtError::Usage("Too many seeds.".into()))?;
        let result = ut_engine::language_lab::evaluate(
            integer("--seed", 1)?,
            count,
            flag_value(args, "--out-dir").as_deref().map(Path::new),
        )?;
        if json {
            println!("{}", serde_json::to_string_pretty(&result)?);
        } else {
            println!(
                "{} generated languages, {} word orders",
                result["seeds"], result["word_orders"]
            );
            for mode in ["text", "printed"] {
                for n in ["0", "1", "2", "4", "8"] {
                    let v = &result[mode][n];
                    println!(
                        "{mode} after {n} examples | {} correct, {} wrong, {} withheld, {} control guesses",
                        v["correct"], v["wrong"], v["abstained"], v["controls_guessed"]
                    );
                }
            }
        }
        return Ok(());
    }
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
        "worksheet" => {
            if has_flag(args, "--no-export") {
                return Err(UtError::Usage(
                    "A worksheet exports source material.".into(),
                ));
            }
            packet.worksheet(index("--document")?, Path::new(&value("--out")?))?;
            if json {
                println!("{{\"saved\":true}}")
            } else {
                println!("Saved a copy. Edit kind and meaning, then import the worksheet.")
            }
            return Ok(());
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
        "batch" => {
            if has_flag(args, "--no-export") || flag_value(args, "--out").is_some() {
                return Err(UtError::Usage(
                    "A batch writes local findings. Use an exportable packet and --out-dir.".into(),
                ));
            }
            let limit = if flag_value(args, "--limit").is_some() {
                index("--limit")?
            } else {
                usize::MAX
            };
            let report = packet.batch(
                Path::new(&value("--input-dir")?),
                Path::new(&value("--out-dir")?),
                has_flag(args, "--recursive"),
                has_flag(args, "--resume"),
                limit,
                &CancelToken::new(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "{} files, {} computed, {} reused, {} failed, {} pending",
                    report["total"],
                    report["computed"],
                    report["reused"],
                    report["failed"],
                    report["pending"]
                );
                println!(
                    "{} provisional, {} withheld. See summary.json for the next evidence to seek.",
                    report["provisional"], report["withheld"]
                );
            }
            if report["failed"] != 0 {
                return Err(UtError::UnsupportedInput {
                    code: "BATCH_PARTIAL".into(),
                    message: "Some documents could not be processed. See summary.json.".into(),
                });
            }
            return Ok(());
        }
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
                "Use explore new, add, import, worksheet, anchor, segment, compare, batch, patterns, lab, undo or report."
                    .into(),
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

fn patterns(args: &[String], json: bool) -> UtResult<()> {
    use ut_engine::patterns::{Study, read_text};
    let usage = || {
        UtError::Usage("Choose --example 0, 1 or 2, --study FILE, or --examples FILE --queries FILE [--answers FILE]. Use --adaptive to allow exceptions or --strict for agreement. Add --save FILE for a new copy.".into())
    };
    let mut mode = None;
    let mut values = std::collections::BTreeMap::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--json" {
            continue;
        }
        if matches!(arg.as_str(), "--adaptive" | "--strict") {
            if mode.replace(arg == "--adaptive").is_some() {
                return Err(usage());
            }
            continue;
        }
        let (key, value) = match arg.split_once('=') {
            Some(pair) => pair,
            None => (
                arg.as_str(),
                rest.next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(usage)?
                    .as_str(),
            ),
        };
        if value.is_empty() || values.insert(key, value).is_some() {
            return Err(usage());
        }
    }
    let mut study = if let Some(stage) = values.remove("--example") {
        Study::example(
            stage
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= 2)
                .ok_or_else(usage)?,
        )
    } else if let Some(file) = values.remove("--study") {
        Study::open(Path::new(file))?
    } else {
        let pairs = values.remove("--examples").ok_or_else(usage)?;
        let queries = values.remove("--queries").ok_or_else(usage)?;
        Study {
            schema_version: 1,
            adaptive: false,
            examples: read_text(Path::new(pairs))?,
            queries: read_text(Path::new(queries))?,
            references: values
                .remove("--answers")
                .map(|p| read_text(Path::new(p)))
                .transpose()?
                .unwrap_or_default(),
        }
    };
    if let Some(adaptive) = mode {
        study.adaptive = adaptive;
    }
    let save = values.remove("--save");
    if !values.is_empty() {
        return Err(usage());
    }
    let result = study.evaluate()?;
    if let Some(path) = save {
        study.save(Path::new(path))?;
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        println!("{}\n", result.score());
        for line in result.display().lines() {
            println!("{}", ut_core::sanitize_terminal_text(line))
        }
    }
    Ok(())
}

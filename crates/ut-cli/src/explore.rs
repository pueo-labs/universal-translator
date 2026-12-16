//! Read a small, movable set of transcriptions. No inference, uploads or TM writes.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    schema_version: u32,
    allow_export: bool,
    documents: Vec<Source>,
    anchors: Vec<Anchor>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    sha256: ut_core::ContentHash,
    text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    document: usize,
    line: usize,
    signal: String,
    meaning: String,
    kind: Kind,
    active: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Name,
    Parallel,
    Glossary,
    Grammar,
}

fn read(path: &Path, limit: u64) -> UtResult<String> {
    let mut data = String::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut data)?;
    if data.len() as u64 > limit || data.contains('\0') {
        return Err(UtError::Usage(format!(
            "Expected UTF-8 with no NUL, up to {limit} bytes."
        )));
    }
    Ok(data)
}

fn damaged(s: &str) -> bool {
    s.contains(['?', '�', '□', '…'])
}

impl Packet {
    fn validate(&self) -> UtResult<()> {
        if self.schema_version != 1
            || self.documents.is_empty()
            || self.documents.len() > 32
            || self.anchors.len() > 512
        {
            return Err(UtError::Usage(
                "Expected a v1 packet with 1 to 32 sources and up to 512 anchors.".into(),
            ));
        }
        let mut seen = HashSet::new();
        let mut count = 0;
        for doc in &self.documents {
            count += doc.text.split_whitespace().count();
            if doc.sha256 != ut_core::sha256_str(&doc.text)
                || !seen.insert(&doc.sha256)
                || doc.text.trim().is_empty()
                || doc.text.len() > 128 * 1024
                || count > 16384
            {
                return Err(UtError::Usage("Source changed, empty, duplicated or too large. Keep each under 128 KiB and the packet under 16,384 tokens.".into()));
            }
        }
        for anchor in &self.anchors {
            let valid = self
                .documents
                .get(anchor.document.wrapping_sub(1))
                .and_then(|doc| doc.text.lines().nth(anchor.line.wrapping_sub(1)))
                .is_some_and(|line| line.split_whitespace().any(|word| word == anchor.signal));
            if !valid
                || damaged(&anchor.signal)
                || anchor.meaning.trim().is_empty()
                || anchor.meaning.len() > 512
            {
                return Err(UtError::Usage("Each anchor needs an intact token on the cited line and a reading up to 512 bytes.".into()));
            }
        }
        Ok(())
    }

    fn report(&self) -> serde_json::Value {
        let mut locations = BTreeMap::<&str, Vec<[usize; 2]>>::new();
        let mut phrases = BTreeMap::<(&str, &str), Vec<[usize; 2]>>::new();
        for (document, source) in self.documents.iter().enumerate() {
            for (line, text) in source.text.lines().enumerate() {
                let loc = [document + 1, line + 1];
                let mut prev = None;
                for token in text.split_whitespace() {
                    locations.entry(token).or_default().push(loc);
                    if let Some(before) = prev {
                        phrases.entry((before, token)).or_default().push(loc);
                    }
                    prev = Some(token);
                }
            }
        }
        let mut notes = BTreeMap::<&str, Vec<&Anchor>>::new();
        for a in self.anchors.iter().filter(|a| a.active) {
            notes.entry(&a.signal).or_default().push(a);
        }
        let mut repeated = 0;
        let mut anchored = 0;
        let findings=locations.into_iter().map(|(signal,locs)| {
            let evidence=notes.get(signal).cloned().unwrap_or_default();
            let meanings=evidence.iter().filter(|a|!matches!(a.kind,Kind::Grammar))
                .map(|a|a.meaning.as_str()).collect::<std::collections::BTreeSet<_>>();
            if locs.len()>1 {repeated+=1;}
            if !meanings.is_empty(){anchored+=1;}
            let status=match meanings.len() {
                _ if damaged(signal)=>"unreadable",
                0=>"unexamined",1=>"provisional",_=>"contradicted",
            };
            let next=if meanings.len()>1 {
                Some(format!("Find an independent example of {signal} that distinguishes {}.",meanings.iter().copied().collect::<Vec<_>>().join(" from ")))
            } else {None};
            serde_json::json!({"signal":signal,"locations":locs,"status":status,"evidence":evidence,
                "alternatives":meanings,"next_example":next})
        }).collect::<Vec<_>>();
        let parallels = phrases
            .into_iter()
            .filter(|(_, locs)| locs.len() > 1)
            .map(|(tokens, locations)| serde_json::json!({"tokens":tokens,"locations":locations}))
            .collect::<Vec<_>>();
        serde_json::json!({"schema_version":1,"summary":format!("{repeated} repeated tokens. {anchored} tokens with proposed readings."),
            "documents":self.documents,"allow_export":self.allow_export,"history":self.anchors,
            "findings":findings,"repeated_sequences":parallels})
    }
}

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
        Packet {
            schema_version: 1,
            allow_export: !has_flag(args, "--no-export"),
            ..Packet::default()
        }
    } else {
        let mut raw: serde_json::Value = serde_json::from_str(&read(&path, LIMIT)?)?;
        // Recompute derived findings from the source and anchor history on every open.
        if let Some(fields) = raw.as_object_mut()
            && fields.contains_key("history")
            && !fields.contains_key("anchors")
        {
            for name in ["summary", "findings", "repeated_sequences"] {
                fields.remove(name);
            }
            if let Some(history) = fields.remove("history") {
                fields.insert("anchors".into(), history);
            }
        }
        let packet: Packet = serde_json::from_value(raw)?;
        packet.validate()?;
        packet
    };
    match sub {
        "new" | "add" => {
            let file = PathBuf::from(value("--file")?);
            if fs::canonicalize(&file)? == fs::canonicalize(&path).unwrap_or_default() {
                return Err(UtError::Usage("Use a separate findings packet.".into()));
            }
            let text = read(&file, 128 * 1024)?;
            let sha256 = ut_core::sha256_str(&text);
            if !packet.documents.iter().any(|d| d.sha256 == sha256) {
                packet.documents.push(Source {
                    name: file
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    sha256,
                    text,
                });
            }
        }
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
            packet.anchors.push(Anchor {
                kind,
                document: index("--document")?,
                line: index("--line")?,
                signal: value("--signal")?,
                meaning: value("--meaning")?,
                active: true,
            });
        }
        "undo" => {
            packet
                .anchors
                .iter_mut()
                .rfind(|a| a.active)
                .ok_or_else(|| UtError::Usage("No active anchor to retract.".into()))?
                .active = false
        }
        "report" => {}
        _ => {
            return Err(UtError::Usage(
                "Use explore new, add, anchor, undo or report.".into(),
            ));
        }
    }
    if has_flag(args, "--no-export") {
        packet.allow_export = false;
    }
    packet.validate()?;
    let export = flag_value(args, "--out");
    if export.is_some() && (!packet.allow_export || sub != "report") {
        return Err(UtError::SecurityRefusal {
            code: "EXPORT_DENIED".into(),
            message: "Only export an allowed packet from explore report.".into(),
        });
    }
    if sub != "report" {
        let data = serde_json::to_vec_pretty(&packet)?;
        if data.len() as u64 > LIMIT {
            return Err(UtError::Usage("Packet exceeds 4 MiB.".into()));
        }
        let staged = StagedOutput::write_bytes(&path, &ut_core::JobId::new(), &data)?;
        commit_staged_file(
            &staged.staged_path,
            &path,
            if sub == "new" {
                CollisionPolicy::Fail
            } else {
                CollisionPolicy::Overwrite
            },
        )?;
    }
    let findings = packet.report();
    if let Some(out) = export {
        let dest = Path::new(&out);
        let bytes = serde_json::to_vec_pretty(&findings)?;
        if bytes.len() as u64 > LIMIT {
            return Err(UtError::Usage(
                "Findings exceed 4 MiB. Split the sources before exporting.".into(),
            ));
        }
        let staged = StagedOutput::write_bytes(dest, &ut_core::JobId::new(), &bytes)?;
        commit_staged_file(&staged.staged_path, dest, CollisionPolicy::Fail)?;
    }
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

//! Read a small, movable set of transcriptions. No inference, uploads or TM writes.
#[path = "comparison.rs"]
mod comparison;
#[path = "study.rs"]
pub(crate) mod study;
#[path = "worksheet.rs"]
mod worksheet;
pub use comparison::{Comparison, Reading};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use ut_core::{CollisionPolicy, Identification, UtError, UtResult};
use ut_store::{StagedOutput, commit_staged_file};

const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packet {
    schema_version: u32,
    allow_export: bool,
    documents: Vec<Source>,
    anchors: Vec<Anchor>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    sha256: ut_core::ContentHash,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prior: Option<Prior>,
}

// A historical observation, never trusted as a language selection or a permission.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prior {
    language: String,
    target: Option<String>,
    status: String,
    evidence: String,
    action: String,
    pair_support: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    document: usize,
    line: usize,
    signal: String,
    meaning: String,
    kind: Kind,
    active: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Name,
    Parallel,
    Glossary,
    Grammar,
}

fn read(path: &Path, limit: u64) -> UtResult<String> {
    if !study::plain(path)?.is_file() {
        return Err(UtError::Usage("Choose a regular file.".into()));
    }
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

fn normalized(text: &str) -> String {
    text.trim_start_matches('\u{feff}')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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
                || !seen.insert(normalized(&doc.text))
                || normalized(&doc.text).is_empty()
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
                .and_then(|doc| {
                    doc.text
                        .trim_start_matches('\u{feff}')
                        .lines()
                        .nth(anchor.line.wrapping_sub(1))
                })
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

    pub fn report(&self) -> serde_json::Value {
        let mut locations = BTreeMap::<&str, Vec<[usize; 2]>>::new();
        let mut phrases = BTreeMap::<(&str, &str), Vec<[usize; 2]>>::new();
        for (document, source) in self.documents.iter().enumerate() {
            for (line, text) in source
                .text
                .trim_start_matches('\u{feff}')
                .lines()
                .enumerate()
            {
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
        // Propose structural slots only. A shared left context is not a translation.
        let mut contexts = BTreeMap::<&str, Vec<(&str, &Vec<[usize; 2]>)>>::new();
        for ((left, right), refs) in &phrases {
            if !damaged(left) && !damaged(right) {
                contexts.entry(left).or_default().push((right, refs));
            }
        }
        let slots = contexts
            .into_iter()
            .filter(|(_, choices)| choices.len() > 1)
            .map(|(prefix, choices)| serde_json::json!({"after":prefix,"continuations":choices}))
            .collect::<Vec<_>>();
        let parallels = phrases
            .iter()
            .filter(|(_, locs)| locs.len() > 1)
            .map(|(tokens, locations)| serde_json::json!({"tokens":tokens,"locations":locations}))
            .collect::<Vec<_>>();
        serde_json::json!({"schema_version":1,"summary":format!("{repeated} repeated tokens. {anchored} tokens with proposed readings."),
            "documents":self.documents,"allow_export":self.allow_export,"history":self.anchors,
            "possible_slots":slots,"findings":findings,"repeated_sequences":parallels})
    }
}

impl Packet {
    pub fn open(path: &Path) -> UtResult<Self> {
        let mut raw: serde_json::Value = serde_json::from_str(&read(path, LIMIT)?)?;
        // Recompute derived findings from the source and anchor history on every open.
        if let Some(fields) = raw.as_object_mut()
            && fields.contains_key("history")
            && !fields.contains_key("anchors")
        {
            for name in [
                "summary",
                "findings",
                "repeated_sequences",
                "possible_slots",
            ] {
                fields.remove(name);
            }
            if let Some(history) = fields.remove("history") {
                fields.insert("anchors".into(), history);
            }
        }
        let packet: Packet = serde_json::from_value(raw)?;
        packet.validate()?;

        Ok(packet)
    }
    pub fn empty() -> Self {
        Self {
            schema_version: 1,
            allow_export: true,
            ..Self::default()
        }
    }
    pub fn restrict(&mut self) {
        self.allow_export = false;
    }
    pub fn add_text(
        &mut self,
        name: String,
        text: String,
        prior: Option<&Identification>,
    ) -> UtResult<()> {
        let sha256 = ut_core::sha256_str(&text);
        if text.contains('\0') || name.len() > 1024 {
            return Err(UtError::Usage(
                "Provide plain UTF-8 text and a short name.".into(),
            ));
        }
        let identity = normalized(&text);
        if self
            .documents
            .iter()
            .any(|d| normalized(&d.text) == identity)
        {
            return Ok(());
        }
        let prior = prior.map(|r| Prior {
            language: r.detection.lang.clone(),
            target: r.target.clone(),
            status: format!("{:?}", r.status),
            evidence: r.evidence.clone(),
            action: r.action.clone(),
            pair_support: r.pair_support.into(),
        });
        self.documents.push(Source {
            name,
            text,
            sha256,
            prior,
        });
        if let Err(e) = self.validate() {
            self.documents.pop();
            return Err(e);
        }
        Ok(())
    }
    pub fn add_file(&mut self, file: &Path) -> UtResult<()> {
        self.add_text(
            file.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            read(file, 128 * 1024)?,
            None,
        )
    }
    pub fn anchor(
        &mut self,
        document: usize,
        line: usize,
        signal: String,
        meaning: String,
        kind: Kind,
    ) -> UtResult<()> {
        self.anchors.push(Anchor {
            document,
            line,
            signal,
            meaning,
            kind,
            active: true,
        });
        if let Err(e) = self.validate() {
            self.anchors.pop();
            return Err(e);
        }
        Ok(())
    }
    pub fn undo(&mut self, id: Option<usize>) -> UtResult<()> {
        self.anchors
            .iter_mut()
            .enumerate()
            .rfind(|(i, a)| a.active && id.is_none_or(|n| n == i + 1))
            .ok_or_else(|| UtError::Usage("No matching active anchor to retract.".into()))?
            .1
            .active = false;
        Ok(())
    }
    pub fn import_anchors(&mut self, file: &Path) -> UtResult<()> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Row {
            document: usize,
            line: usize,
            sha256: ut_core::ContentHash,
            signal: String,
            meaning: String,
            kind: Kind,
        }
        let raw = read(file, LIMIT)?;
        let raw = raw.trim_start_matches('\u{feff}');
        if raw.trim_start().starts_with('{') {
            return self.import_sheet(raw);
        }
        if raw.len() > 256 * 1024 {
            return Err(UtError::Usage("Use a list under 256 KiB.".into()));
        }
        let rows: Vec<Row> = serde_json::from_str(raw)?;
        if rows.is_empty() || rows.len() > 512 {
            return Err(UtError::Usage("Use 1 to 512 cited examples.".into()));
        }
        let mut candidate = self.clone();
        for row in rows {
            if candidate
                .documents
                .get(row.document.wrapping_sub(1))
                .map(|d| &d.sha256)
                != Some(&row.sha256)
            {
                return Err(UtError::Usage(
                    "Example source hash does not match the cited transcription.".into(),
                ));
            }
            candidate.anchor(row.document, row.line, row.signal, row.meaning, row.kind)?;
        }
        *self = candidate;
        Ok(())
    }
    pub fn save(&self, path: &Path, replace: bool, export: bool) -> UtResult<()> {
        self.validate()?;
        if export && !self.allow_export {
            return Err(UtError::SecurityRefusal {
                code: "EXPORT_DENIED".into(),
                message: "This packet does not allow findings export.".into(),
            });
        }
        let data = if export {
            serde_json::to_vec_pretty(&self.report())?
        } else {
            serde_json::to_vec_pretty(self)?
        };
        if data.len() as u64 > LIMIT {
            return Err(UtError::Usage(
                "Packet exceeds 4 MiB. Split the sources.".into(),
            ));
        }
        let staged = StagedOutput::write_bytes(path, &ut_core::JobId::new(), &data)?;
        commit_staged_file(
            &staged.staged_path,
            path,
            if replace && !export {
                CollisionPolicy::Overwrite
            } else {
                CollisionPolicy::Fail
            },
        )?;
        Ok(())
    }
    pub fn display(&self) -> String {
        use std::fmt::Write;
        let report = self.report();
        let mut text = format!("{}\n\n", report["summary"].as_str().unwrap_or_default());
        for (index, d) in self.documents.iter().enumerate() {
            let _ = writeln!(text, "Document {}   {}", index + 1, d.name);
            if let Some(r) = &d.prior {
                let _ = writeln!(text, "Initial assessment   {}   {}", r.evidence, r.action);
            }
            for (line, s) in d
                .text
                .trim_start_matches('\u{feff}')
                .lines()
                .enumerate()
                .take(100)
            {
                let _ = writeln!(text, "  {}    {}", line + 1, s);
            }
            if d.text.trim_start_matches('\u{feff}').lines().count() > 100 {
                text.push_str("First 100 lines shown.\n");
            }
        }
        text.push_str("\nReadings by source [document, line]\n");
        for f in report["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .take(200)
        {
            let _ = writeln!(
                text,
                "{}   {}   {}   {}",
                f["signal"], f["status"], f["alternatives"], f["locations"]
            );
            if let Some(next) = f["next_example"].as_str() {
                let _ = writeln!(text, "{next}");
            }
        }
        text.push_str("\nEvidence history\n");
        for (i, a) in self.anchors.iter().enumerate() {
            let _ = writeln!(
                text,
                "{}    [{}, {}]   {}  /  {}   {}",
                i + 1,
                a.document,
                a.line,
                a.signal,
                a.meaning,
                if a.active { "" } else { "retracted" }
            );
        }
        text
    }
}

/// Reconstruct one unspaced form using only intact, separately occurring forms
/// from other lines. The query and its duplicates never support their own split.
#[derive(Serialize)]
pub struct Segmentations {
    pub document: usize,
    pub line: usize,
    pub signal: String,
    pub status: &'static str,
    pub truncated: bool,
    pub alternatives: Vec<Vec<String>>,
    pub witnesses: BTreeMap<String, Vec<[usize; 2]>>,
}

impl Segmentations {
    pub fn display(&self) -> String {
        use std::fmt::Write;
        let mut text = match self.status {
            "unreadable" => "Damaged text. No splits proposed.",
            "unresolved" => "No complete split supported by other lines.",
            _ => "Possible boundaries from other lines. Meanings remain unknown.",
        }
        .to_owned();
        for parts in &self.alternatives {
            let _ = write!(text, "\n{}", parts.join(" | "));
        }
        if self.truncated {
            text.push_str("\nShowing the first eight alternatives.");
        }
        for (word, locations) in &self.witnesses {
            let _ = write!(text, "\n{word}   {locations:?}");
        }
        text
    }
}

impl Packet {
    pub fn segment(&self, document: usize, line: usize, signal: &str) -> UtResult<Segmentations> {
        use unicode_segmentation::UnicodeSegmentation;
        let source = self
            .documents
            .get(document.wrapping_sub(1))
            .and_then(|s| {
                s.text
                    .trim_start_matches('\u{feff}')
                    .lines()
                    .nth(line.wrapping_sub(1))
            })
            .filter(|row| row.split_whitespace().any(|t| t == signal))
            .ok_or_else(|| UtError::Usage("Choose an exact token on a cited line.".into()))?;
        if signal.len() > 512 || signal.graphemes(true).count() > 64 {
            return Err(UtError::Usage(
                "Choose a token up to 64 grapheme clusters and 512 UTF-8 bytes.".into(),
            ));
        }
        let mut out = Segmentations {
            document,
            line,
            signal: signal.into(),
            status: "unreadable",
            truncated: false,
            alternatives: vec![],
            witnesses: BTreeMap::new(),
        };
        if damaged(signal) {
            return Ok(out);
        }
        let mut known = BTreeMap::<&str, Vec<[usize; 2]>>::new();
        for (d, doc) in self.documents.iter().enumerate() {
            for (l, row) in doc.text.trim_start_matches('\u{feff}').lines().enumerate() {
                if row.trim() == source.trim() {
                    continue;
                }
                for form in row
                    .split_whitespace()
                    .filter(|s| s.len() < signal.len() && !damaged(s))
                {
                    let refs = known.entry(form).or_default();
                    let here = [d + 1, l + 1];
                    if refs.len() < 4 && refs.last() != Some(&here) {
                        refs.push(here);
                    }
                }
            }
        }
        // Dynamic programming bounds dense strings with exponentially many possible splits.
        let mut offsets: Vec<_> = signal.grapheme_indices(true).map(|(i, _)| i).collect();
        offsets.push(signal.len());
        let n = offsets.len() - 1;
        let mut paths = vec![Vec::<Vec<&str>>::new(); n + 1];
        paths[n].push(vec![]);
        for i in (0..n).rev() {
            let mut here = Vec::new();
            'extend: for j in i + 1..=n {
                let part = &signal[offsets[i]..offsets[j]];
                if !known.contains_key(part) {
                    continue;
                }
                for rest in &paths[j] {
                    let mut path = vec![part];
                    path.extend_from_slice(rest);
                    here.push(path);
                    if here.len() == 9 {
                        break 'extend;
                    }
                }
            }
            paths[i] = here;
        }
        out.truncated = paths[0].len() > 8;
        for path in paths[0].iter().take(8) {
            out.alternatives.push(
                path.iter()
                    .map(|&part| {
                        out.witnesses
                            .entry(part.into())
                            .or_insert_with(|| known[part].clone());
                        part.to_owned()
                    })
                    .collect(),
            );
        }
        out.status = match out.alternatives.len() {
            0 => "unresolved",
            1 => "possible",
            _ => "ambiguous",
        };
        Ok(out)
    }
}

#[cfg(test)]
mod splits {
    use super::*;

    #[test]
    fn exact_forms_only_without_glosses_or_splits_inside_graphemes() {
        let mut p = Packet::empty();
        p.add_text(
            "test".into(),
            "kalu\nka lu lu\nkal u\nk?lu\nkalu\nkazu\nx\u{301}y\nx \u{301}y\n木水\n木 水".into(),
            None,
        )
        .expect("source");
        let before = p.report();
        let s = p.segment(1, 1, "kalu").expect("compare");
        assert_eq!(s.status, "ambiguous");
        assert_eq!(s.alternatives, [["ka", "lu"], ["kal", "u"]]);
        assert_eq!(s.witnesses["lu"], [[1, 2]]);
        assert!(s.display().contains("kal | u"));
        assert_eq!(
            p.segment(1, 4, "k?lu").expect("damage").status,
            "unreadable"
        );
        assert_eq!(
            p.segment(1, 6, "kazu").expect("unknown").status,
            "unresolved"
        );
        assert_eq!(
            p.segment(1, 7, "x\u{301}y").expect("combining").status,
            "unresolved"
        );
        assert_eq!(p.segment(1, 9, "木水").expect("signs").status, "possible");
        assert!(p.segment(1, 1, "ka").is_err());
        assert!(p.segment(0, 1, "kalu").is_err());
        assert_eq!(p.report(), before);
    }

    #[test]
    fn bounded_dense_input() {
        let mut p = Packet::empty();
        let dense = "a".repeat(64);
        p.add_text(
            "repeat".into(),
            format!("a aa aaa\n{dense}\n{dense}a"),
            None,
        )
        .expect("source");
        let s = p.segment(1, 2, &dense).expect("bounded");
        assert_eq!(s.alternatives.len(), 8);
        assert!(s.truncated && s.display().contains("eight"));
        assert!(p.segment(1, 3, &format!("{dense}a")).is_err());
    }
}

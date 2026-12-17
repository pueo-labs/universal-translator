//! A line-aligned worksheet is a proposed set of citations, never a packet.
//! Recreate its shape from the source before applying any edits.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sheet {
    schema_version: u32,
    document: usize,
    sha256: ut_core::ContentHash,
    lines: Vec<Line>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    number: usize,
    source: String,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    signal: String,
    kind: Kind,
    meaning: String,
}

impl Packet {
    fn worksheet_for(&self, document: usize) -> UtResult<Sheet> {
        let doc = self
            .documents
            .get(document.wrapping_sub(1))
            .ok_or_else(|| UtError::Usage("Choose an existing document number.".into()))?;
        let lines = doc
            .text
            .trim_start_matches('\u{feff}')
            .lines()
            .enumerate()
            .filter_map(|(i, text)| {
                let mut seen = HashSet::new();
                let entries: Vec<_> = text
                    .split_whitespace()
                    .filter(|s| !damaged(s) && seen.insert(*s))
                    .map(|s| Entry {
                        signal: s.into(),
                        meaning: String::new(),
                        kind: Kind::Parallel,
                    })
                    .collect();
                (!entries.is_empty()).then(|| Line {
                    number: i + 1,
                    source: text.into(),
                    entries,
                })
            })
            .collect();
        Ok(Sheet {
            schema_version: 1,
            document,
            sha256: doc.sha256.clone(),
            lines,
        })
    }
    pub fn worksheet(&self, document: usize, path: &Path) -> UtResult<()> {
        self.validate()?;
        if !self.allow_export {
            return Err(UtError::SecurityRefusal {
                code: "EXPORT_DENIED".into(),
                message: "This packet does not allow worksheet export.".into(),
            });
        }
        let sheet = self.worksheet_for(document)?;
        if sheet.lines.is_empty() {
            return Err(UtError::Usage(
                "There are no intact tokens in this source.".into(),
            ));
        }
        let data = serde_json::to_vec_pretty(&sheet)?;
        if data.len() as u64 > LIMIT {
            return Err(UtError::Usage(
                "Use a shorter source for the worksheet.".into(),
            ));
        }
        let stage = StagedOutput::write_bytes(path, &ut_core::JobId::new(), &data)?;
        commit_staged_file(&stage.staged_path, path, CollisionPolicy::Fail)?;
        Ok(())
    }
    pub(super) fn import_sheet(&mut self, raw: &str) -> UtResult<()> {
        let sheet: Sheet = serde_json::from_str(raw)?;
        let reference = self.worksheet_for(sheet.document)?;
        let mismatch = || {
            UtError::Usage(
                "The worksheet must match the source. Change only kind and meaning.".into(),
            )
        };
        if sheet.schema_version != 1
            || sheet.sha256 != reference.sha256
            || sheet.lines.len() != reference.lines.len()
        {
            return Err(mismatch());
        }
        let mut candidate = self.clone();
        let mut filled = 0;
        for (line, expected) in sheet.lines.into_iter().zip(reference.lines) {
            if line.number != expected.number
                || line.source != expected.source
                || line.entries.len() != expected.entries.len()
            {
                return Err(mismatch());
            }
            for (entry, original) in line.entries.into_iter().zip(expected.entries) {
                if entry.signal != original.signal {
                    return Err(mismatch());
                }
                let proposed = entry.meaning.trim();
                if proposed.is_empty() {
                    continue;
                }
                filled += 1;
                if filled > 512 {
                    return Err(UtError::Usage("Use up to 512 filled entries.".into()));
                }
                let anchor = Anchor {
                    document: sheet.document,
                    line: line.number,
                    signal: entry.signal,
                    meaning: proposed.into(),
                    kind: entry.kind,
                    active: true,
                };
                if !candidate.anchors.contains(&anchor) {
                    candidate.anchors.push(anchor)
                }
            }
        }
        if filled == 0 {
            return Err(UtError::Usage(
                "Enter a proposed meaning or grammar note first.".into(),
            ));
        }
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sheets_preserve_lines_and_refuse_tampering_or_repeated_votes() {
        let mut packet = Packet::empty();
        packet
            .add_text("inventory".into(), "\u{feff}re re ? i\n\nka".into(), None)
            .expect("source");
        packet
            .add_text("copy".into(), " re  re ? i\r\nka ".into(), None)
            .expect("deduplicate");
        assert_eq!(packet.documents.len(), 1);
        let mut sheet = packet.worksheet_for(1).expect("worksheet");
        assert_eq!(sheet.lines[0].entries.len(), 2);
        assert_eq!(sheet.lines[1].number, 3);
        assert!(packet.worksheet_for(0).is_err());
        let json = |s: &Sheet| serde_json::to_string(s).expect("serialize");
        assert!(packet.import_sheet(&json(&sheet)).is_err());
        sheet.lines[0].entries[0].meaning = "boat".into();
        sheet.lines[1].entries[0].meaning = "plural".into();
        sheet.lines[1].entries[0].kind = Kind::Grammar;
        sheet.lines[1].entries[0].signal = "re".into();
        assert!(packet.import_sheet(&json(&sheet)).is_err());
        assert!(packet.anchors.is_empty());
        sheet.lines[1].entries[0].signal = "ka".into();
        for _ in 0..2 {
            packet.import_sheet(&json(&sheet)).expect("apply")
        }
        assert_eq!(packet.anchors.len(), 2);
        sheet.lines[1].number = 2;
        assert!(packet.import_sheet(&json(&sheet)).is_err());
        sheet.schema_version = 2;
        assert!(packet.import_sheet(&json(&sheet)).is_err());
        packet.restrict();
        assert!(packet.worksheet(1, Path::new(".")).is_err());
    }
}

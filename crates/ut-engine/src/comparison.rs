//! Compare a separate document to frozen evidence. Never add the query to the
//! frequency counts, assign a meaning to an unseen token or pick between conflicts.
use super::*;
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
pub struct Comparison {
    pub query_sha256: ut_core::ContentHash,
    pub tokens: usize,
    pub provisional: usize,
    pub withheld: usize,
    pub readings: Vec<Reading>,
}

#[derive(Serialize, Deserialize)]
pub struct Reading {
    pub signal: String,
    pub status: String,
    pub occurrences: Vec<[usize; 2]>,
    pub alternatives: BTreeMap<String, BTreeSet<[usize; 2]>>,
}

impl Comparison {
    pub fn display(&self) -> String {
        let mut output = format!(
            "Separate document · {} proposed readings · {} withheld\n",
            self.provisional, self.withheld
        );
        for r in &self.readings {
            let citations = r
                .alternatives
                .iter()
                .map(|(meaning, refs)| {
                    let refs = refs
                        .iter()
                        .map(|[doc, line]| format!("{doc}/{line}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{meaning} ({refs})")
                })
                .collect::<Vec<_>>()
                .join(" or ");
            output.push_str(&format!(
                "\n{} · {} · {} occurrences  {}",
                r.signal,
                r.status,
                r.occurrences.len(),
                citations
            ));
        }
        output
    }
}

impl Packet {
    pub fn compare_file(&self, file: &Path) -> UtResult<Comparison> {
        self.compare(&read(file, 128 * 1024)?)
    }

    pub(super) fn compare(&self, query: &str) -> UtResult<Comparison> {
        self.validate()?;
        let query = query.trim_start_matches('\u{feff}');
        let tokens = query.split_whitespace().count();
        if !(1..=16384).contains(&tokens) {
            return Err(UtError::Usage(
                "Compare 1 to 16,384 tokens in a separate transcription.".into(),
            ));
        }
        let clean = |s: &str| {
            s.trim_start_matches('\u{feff}')
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let normalized = clean(query);
        if self.documents.iter().any(|d| clean(&d.text) == normalized) {
            return Err(UtError::Usage(
                "This document is already in the evidence. Choose a separate transcription.".into(),
            ));
        }
        let known = self
            .documents
            .iter()
            .flat_map(|d| d.text.split_whitespace())
            .collect::<HashSet<_>>();
        let mut occurrences = BTreeMap::<&str, Vec<[usize; 2]>>::new();
        for (i, line) in query.trim_start_matches('\u{feff}').lines().enumerate() {
            for (j, s) in line.split_whitespace().enumerate() {
                occurrences.entry(s).or_default().push([i + 1, j + 1]);
            }
        }
        let mut readings = Vec::new();
        let mut provisional = 0;
        for (s, locations) in occurrences {
            let mut alternatives = BTreeMap::<String, BTreeSet<[usize; 2]>>::new();
            for a in self
                .anchors
                .iter()
                .filter(|a| a.active && !matches!(a.kind, Kind::Grammar) && a.signal == s)
            {
                alternatives
                    .entry(a.meaning.clone())
                    .or_default()
                    .insert([a.document, a.line]);
            }
            let status = match alternatives.len() {
                _ if damaged(s) => "unreadable",
                0 if !known.contains(s) => "unseen",
                0 => "unanchored",
                1 => {
                    provisional += locations.len();
                    "provisional"
                }
                _ => "conflict",
            };
            readings.push(Reading {
                signal: s.into(),
                status: status.into(),
                occurrences: locations,
                alternatives,
            });
        }
        readings.sort_by_key(|r| r.occurrences[0]);
        Ok(Comparison {
            query_sha256: ut_core::sha256_str(query),
            tokens,
            provisional,
            withheld: tokens - provisional,
            readings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_source_never_changes_history_or_inflates_independent_evidence() {
        let mut p = Packet::empty();
        p.add_text("a".into(), "ka lu\nke lu".into(), None)
            .expect("evidence");
        for _ in 0..2 {
            p.anchor(1, 1, "ka".into(), "go".into(), Kind::Parallel)
                .expect("reading");
        }
        p.anchor(1, 1, "lu".into(), "verb".into(), Kind::Grammar)
            .expect("grammar");
        let query = "ka ka\nlu na [?]";
        assert!(p.compare("  ka  lu\r\nke lu\n").is_err());
        assert!(p.compare("").is_err());
        assert!(p.compare(&"a ".repeat(16385)).is_err());
        let before = p.report();
        let result = p.compare(query).expect("compare");
        assert_eq!(result.provisional, 2);
        assert_eq!(result.withheld, 3);
        assert_eq!(result.readings[0].alternatives["go"].len(), 1);
        assert_eq!(result.readings[0].occurrences, [[1, 1], [1, 2]]);
        assert_eq!(result.readings[1].status, "unanchored");
        assert_eq!(result.readings[2].status, "unseen");
        assert_eq!(result.readings[3].status, "unreadable");
        assert_eq!(p.report(), before);
        p.anchor(1, 1, "ka".into(), "stay".into(), Kind::Parallel)
            .expect("conflict");
        let conflict = p.compare(query).expect("compare");
        assert_eq!(conflict.provisional, 0);
        assert!(conflict.display().contains("go (1/1) or stay (1/1)"));
        p.undo(None).expect("undo");
        assert_eq!(p.compare(query).expect("compare").provisional, 2);
    }
}

//! Inflect opaque forms from a small set of contrasts. The fitter has no access
//! to queries or answers. Never infer a translation, word class or language name.
#[path = "adaptive.rs"]
mod adaptive;
use crate::discovery::study::plain;
pub use adaptive::{Context, Hypothesis, Learned};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use ut_core::{UtError, UtResult, sha256_str};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub schema_version: u32,
    #[serde(default)]
    pub adaptive: bool,
    pub examples: String,
    pub queries: String,
    #[serde(default)]
    pub references: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Prefix,
    Suffix,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Rule {
    pub edge: Edge,
    pub remove: String,
    pub insert: String,
}

#[derive(Serialize)]
pub struct Group {
    pub lines: Vec<usize>,
    pub rules: BTreeSet<Rule>,
}

#[derive(Serialize)]
pub struct Split {
    pub edge: Edge,
    pub condition: String,
    pub matches: Group,
    pub otherwise: Group,
}

#[derive(Serialize)]
pub struct Prediction {
    pub hypotheses: Vec<usize>,
    pub form: String,
    pub proposed: Option<String>,
    pub status: &'static str,
    pub lines: Vec<usize>,
    pub expected: Option<String>,
    pub check: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExecutableRule {
    pub edge: Edge,
    pub condition_affix: Option<String>,
    pub remove: String,
    pub insert: String,
    pub support_lines: Vec<usize>,
}

impl ExecutableRule {
    pub fn apply(&self, stem: &str) -> Option<String> {
        if let Some(cond) = &self.condition_affix
            && !self.edge.applies(stem, cond)
        {
            return None;
        }
        let rule = Rule {
            edge: self.edge,
            remove: self.remove.clone(),
            insert: self.insert.clone(),
        };
        rule.apply(stem)
    }

    /// Convert this induced rule into a weighted `MorphRule` for FST compilation.
    pub fn to_morph_rule(
        &self,
        id: impl Into<String>,
        gloss: impl Into<String>,
    ) -> crate::morphology_fst::MorphRule {
        let spec = match self.edge {
            Edge::Prefix => crate::morphology_fst::MorphRuleKind::Prefix {
                prefix: self.insert.clone(),
                condition_prefix: self.condition_affix.clone(),
                remove_prefix: self.remove.clone(),
            },
            Edge::Suffix => crate::morphology_fst::MorphRuleKind::Suffix {
                suffix: self.insert.clone(),
                condition_suffix: self.condition_affix.clone(),
                remove_suffix: self.remove.clone(),
                stem_alternations: Vec::new(),
            },
        };
        crate::morphology_fst::MorphRule {
            id: id.into(),
            gloss: gloss.into(),
            paradigm_class: None,
            weight: 0.0,
            spec,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleVerification {
    pub matched: usize,
    pub counterexamples: Vec<(String, String, Option<String>)>,
    pub abstained: usize,
}

/// Compile discovered paradigm general rules or conditioned splits into deterministic executable transforms.
pub fn compile_executable_rules(report: &Report) -> Vec<ExecutableRule> {
    let mut out = Vec::new();
    if let Some(g) = &report.general {
        for r in &g.rules {
            out.push(ExecutableRule {
                edge: r.edge,
                condition_affix: None,
                remove: r.remove.clone(),
                insert: r.insert.clone(),
                support_lines: g.lines.clone(),
            });
        }
    }
    for split in &report.splits {
        for r in &split.matches.rules {
            out.push(ExecutableRule {
                edge: r.edge,
                condition_affix: Some(split.condition.clone()),
                remove: r.remove.clone(),
                insert: r.insert.clone(),
                support_lines: split.matches.lines.clone(),
            });
        }
    }
    out
}

/// Verify compiled executable grammar rules against observed `(source, target)` pairs.
pub fn verify_rules(rules: &[ExecutableRule], pairs: &[(&str, &str)]) -> RuleVerification {
    let mut matched = 0usize;
    let mut abstained = 0usize;
    let mut counterexamples = Vec::new();
    for &(src, expected) in pairs {
        let mut preds: BTreeSet<String> = BTreeSet::new();
        for rule in rules {
            if let Some(pred) = rule.apply(src) {
                preds.insert(pred);
            }
        }
        if preds.len() != 1 {
            abstained += 1;
            continue;
        }
        let only = preds.into_iter().next().unwrap_or_default();
        if only == expected {
            matched += 1;
        } else {
            counterexamples.push((src.to_string(), expected.to_string(), Some(only)));
        }
    }
    RuleVerification {
        matched,
        counterexamples,
        abstained,
    }
}

/// Convert all general, conditioned-split, and weighted fallback rules in a `Report` into `MorphRule`s.
pub fn compile_fst_rules(report: &Report) -> Vec<crate::morphology_fst::MorphRule> {
    let mut out: Vec<crate::morphology_fst::MorphRule> = compile_executable_rules(report)
        .into_iter()
        .enumerate()
        .map(|(idx, rule)| {
            let gloss = rule
                .condition_affix
                .as_ref()
                .map(|c| format!("PAT:{c}"))
                .unwrap_or_else(|| "INFLECT".into());
            rule.to_morph_rule(format!("pattern-{idx}"), gloss)
        })
        .collect();
    for (s_idx, split) in report.splits.iter().enumerate() {
        for (r_idx, r) in split.otherwise.rules.iter().enumerate() {
            let exec = ExecutableRule {
                edge: r.edge,
                condition_affix: None,
                remove: r.remove.clone(),
                insert: r.insert.clone(),
                support_lines: split.otherwise.lines.clone(),
            };
            let mut mr = exec.to_morph_rule(
                format!("pattern-otherwise-{s_idx}-{r_idx}"),
                "INFLECT.ELSEWHERE",
            );
            mr.weight = 1.0;
            out.push(mr);
        }
    }
    out
}

/// Compile a `patterns::Report` directly into a bidirectional `MorphFst` transducer.
pub fn compile_fst_transducer(report: &Report) -> UtResult<crate::morphology_fst::MorphFst> {
    let rules = compile_fst_rules(report);
    crate::morphology_fst::MorphFst::compile_grammar(&rules)
}

/// Induce non-concatenative rules (circumfix, infix, or reduplication) that explain all
/// observed `(source, target)` contrast pairs without conflicts.
pub fn discover_nonconcatenative_rules(
    pairs: &[(&str, &str)],
) -> Vec<crate::morphology_fst::MorphRule> {
    use crate::morphology_fst::{InfixAnchor, MorphAnalyzer, MorphRule, ReduplicationMode};

    let mut clean: Vec<(&str, &str)> = Vec::new();
    let mut seen = BTreeMap::<&str, &str>::new();
    for &(src, tgt) in pairs {
        if src.is_empty() || tgt.is_empty() || damaged(src) || damaged(tgt) {
            return Vec::new();
        }
        if let Some(&old) = seen.get(src) {
            if old != tgt {
                return Vec::new();
            }
            continue;
        }
        seen.insert(src, tgt);
        clean.push((src, tgt));
    }
    if clean.len() < 2 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let (s0, t0) = clean[0];

    // 1. Check reduplication hypotheses (full, hyphenated full, partial CV/CVC).
    for (idx, (mode, sep, label)) in [
        (ReduplicationMode::Full, "", "REDUP.FULL"),
        (ReduplicationMode::Full, "-", "REDUP.FULL"),
        (ReduplicationMode::PartialCv, "", "REDUP.CV"),
        (ReduplicationMode::PartialCvc, "", "REDUP.CVC"),
    ]
    .into_iter()
    .enumerate()
    {
        let cand = MorphRule::reduplication(format!("induced-redup-{idx}"), mode, sep, label);
        if let Ok(ana) = MorphAnalyzer::compile(std::slice::from_ref(&cand))
            && clean
                .iter()
                .all(|&(s, t)| ana.synthesize(s).iter().any(|out| out.surface == t))
        {
            out.push(cand);
        }
    }

    // 2. Check circumfix hypotheses (`prefix + s0 + suffix == t0` with non-empty prefix and suffix).
    for (stem_byte, _) in t0.match_indices(s0) {
        let pref = &t0[..stem_byte];
        let suf = &t0[stem_byte + s0.len()..];
        if !pref.is_empty()
            && !suf.is_empty()
            && pref.graphemes(true).count() <= 6
            && suf.graphemes(true).count() <= 6
        {
            let cand = MorphRule::circumfix("induced-circumfix", pref, suf, "CIRCUMFIX");
            if let Ok(ana) = MorphAnalyzer::compile(std::slice::from_ref(&cand))
                && clean
                    .iter()
                    .all(|&(s, t)| ana.synthesize(s).iter().any(|out| out.surface == t))
            {
                out.push(cand);
                break;
            }
        }
    }

    // 3. Check infix hypotheses over `AfterInitialOnset`, `AfterFirstConsonant`, `AfterFirstVowel`.
    let t0_gs: Vec<&str> = t0.graphemes(true).collect();
    let s0_gs: Vec<&str> = s0.graphemes(true).collect();
    if t0_gs.len() > s0_gs.len() {
        let infix_len = t0_gs.len() - s0_gs.len();
        if infix_len <= 4 {
            for pos in 0..=s0_gs.len() {
                if pos + infix_len <= t0_gs.len()
                    && t0_gs[..pos] == s0_gs[..pos]
                    && t0_gs[pos + infix_len..] == s0_gs[pos..]
                {
                    let inf: String = t0_gs[pos..pos + infix_len].concat();
                    for (a_idx, anchor) in [
                        InfixAnchor::AfterInitialOnset,
                        InfixAnchor::AfterFirstConsonant,
                        InfixAnchor::AfterFirstVowel,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let cand = MorphRule::infix(
                            format!("induced-infix-{a_idx}"),
                            inf.clone(),
                            anchor,
                            "INFIX",
                        );
                        if let Ok(ana) = MorphAnalyzer::compile(std::slice::from_ref(&cand))
                            && clean
                                .iter()
                                .all(|&(s, t)| ana.synthesize(s).iter().any(|out| out.surface == t))
                        {
                            out.push(cand);
                            break;
                        }
                    }
                }
            }
        }
    }

    out
}

/// Propose up to 6 novel contrastive probe stems not yet in `observed` to falsify compiled rules.
pub fn propose_falsification_stems(rules: &[ExecutableRule], observed: &[&str]) -> Vec<String> {
    let seen: BTreeSet<&str> = observed.iter().copied().collect();
    let mut probes = Vec::new();
    for rule in rules {
        if let Some(cond) = &rule.condition_affix
            && rule.edge == Edge::Prefix
        {
            let probe = format!("{cond}ka");
            if !seen.contains(probe.as_str()) && !probes.contains(&probe) {
                probes.push(probe);
            }
        } else if !rule.remove.is_empty() {
            let probe = match rule.edge {
                Edge::Prefix => format!("{}tu", rule.remove),
                Edge::Suffix => format!("ta{}", rule.remove),
            };
            if !seen.contains(probe.as_str()) && !probes.contains(&probe) {
                probes.push(probe);
            }
        }
        if probes.len() >= 6 {
            break;
        }
    }
    probes
}

#[derive(Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub examples_sha256: String,
    pub queries_sha256: String,
    pub distinct: usize,
    pub copies: Vec<usize>,
    pub unreadable: Vec<usize>,
    pub conflicts: Vec<usize>,
    pub general: Option<Group>,
    pub splits: Vec<Split>,
    pub learned: Option<Learned>,
    pub predictions: Vec<Prediction>,
    pub matched: usize,
    pub wrong: usize,
    pub abstained: usize,
    pub advice: &'static str,
}

const MAX_ROWS: usize = 256;
fn usage(msg: impl Into<String>) -> UtError {
    UtError::Usage(msg.into())
}

pub fn read_text(path: &Path) -> UtResult<String> {
    let limit = 1_048_576;
    if !plain(path)?.is_file() {
        return Err(usage("Choose a UTF-8 file."));
    }
    let mut raw = String::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut raw)?;
    if raw.len() as u64 > limit {
        return Err(usage("Choose a file up to 1 MiB."));
    }
    Ok(raw.trim_start_matches('\u{feff}').to_owned())
}

fn rows<'a, const N: usize>(text: &'a str, label: &str) -> UtResult<Vec<(usize, [&'a str; N])>> {
    if text.len() > 256 * 1024 {
        return Err(usage(format!("{label} exceeds 256 KiB.")));
    }
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let num = index + 1;
        let mut forms = line.split_whitespace();
        let fields: [&str; N] = std::array::from_fn(|_| forms.next().unwrap_or_default());
        if out.len() >= MAX_ROWS
            || forms.next().is_some()
            || fields.iter().any(|s| {
                s.is_empty()
                    || s.len() > 512
                    || s.chars().any(char::is_control)
                    || s.graphemes(true).count() > 64
            })
        {
            return Err(usage(format!(
                "{label}, line {num}. Use {N} form(s) per line, up to 64 characters per form and 256 entries."
            )));
        }
        out.push((num, fields));
    }
    Ok(out)
}

fn damaged(s: &str) -> bool {
    s.contains(['?', '�', '□', '…'])
}

impl Edge {
    fn part(self, word: &str, n: usize) -> Option<(&str, &str)> {
        let k = if n == 0 {
            if self == Self::Prefix { 0 } else { word.len() }
        } else if self == Self::Prefix {
            word.grapheme_indices(true).nth(n)?.0
        } else {
            word.grapheme_indices(true).rev().nth(n - 1)?.0
        };
        let (l, r) = word.split_at(k);
        let (affix, stem) = if self == Self::Prefix { (l, r) } else { (r, l) };
        (!stem.is_empty()).then_some((affix, stem))
    }
    fn applies(self, form: &str, edge: &str) -> bool {
        self.part(form, edge.graphemes(true).count())
            .is_some_and(|(e, _)| e == edge)
    }
}

impl Rule {
    fn candidates(a: &str, b: &str) -> BTreeSet<Self> {
        let mut out = BTreeSet::new();
        for edge in [Edge::Prefix, Edge::Suffix] {
            for i in 0..=6 {
                let Some((remove, stem)) = edge.part(a, i) else {
                    break;
                };
                let insert = match edge {
                    Edge::Prefix => b.strip_suffix(stem),
                    Edge::Suffix => b.strip_prefix(stem),
                };
                if let Some(insert) = insert
                    && insert.graphemes(true).count() <= 6
                    && edge.applies(b, insert)
                {
                    out.insert(Self {
                        edge,
                        remove: remove.into(),
                        insert: insert.into(),
                    });
                }
            }
        }
        out
    }
    fn apply(&self, q: &str) -> Option<String> {
        let (affix, stem) = self.edge.part(q, self.remove.graphemes(true).count())?;
        if affix != self.remove {
            return None;
        }
        let output = match self.edge {
            Edge::Prefix => format!("{}{stem}", self.insert),
            Edge::Suffix => format!("{stem}{}", self.insert),
        };
        self.edge.applies(&output, &self.insert).then_some(output)
    }
    pub fn describe(&self) -> String {
        let position = match self.edge {
            Edge::Prefix => "at the start",
            Edge::Suffix => "at the end",
        };
        if self.insert == self.remove {
            "Keep the form unchanged".into()
        } else if self.remove.is_empty() {
            format!("Add {} {position}", self.insert)
        } else if self.insert.is_empty() {
            format!("Remove {} {position}", self.remove)
        } else {
            format!("Replace {} with {} {position}", self.remove, self.insert)
        }
    }
}

struct Observation<'a> {
    line: usize,
    source: &'a str,
    rules: BTreeSet<Rule>,
}

fn group<'a>(items: impl Iterator<Item = &'a Observation<'a>>) -> Option<Group> {
    let mut rules: Option<BTreeSet<Rule>> = None;
    let mut lines = vec![];
    for obs in items {
        lines.push(obs.line);
        if let Some(r) = &mut rules {
            r.retain(|rule| obs.rules.contains(rule))
        } else {
            rules = Some(obs.rules.clone())
        }
        if rules.as_ref().is_none_or(BTreeSet::is_empty) {
            return None;
        }
    }
    (lines.len() >= 2).then_some(Group {
        lines,
        rules: rules?,
    })
}

impl Report {
    fn fit(pairs: &str, adaptive: bool) -> UtResult<(Self, BTreeSet<&str>)> {
        let mut report = Self {
            schema_version: 1,
            examples_sha256: sha256_str(pairs).0,
            queries_sha256: String::new(),
            distinct: 0,
            copies: vec![],
            unreadable: vec![],
            conflicts: vec![],
            general: None,
            splits: vec![],
            learned: None,
            predictions: vec![],
            matched: 0,
            wrong: 0,
            abstained: 0,
            advice: "",
        };
        let mut unique = BTreeMap::new();
        let mut obs = Vec::new();
        for (line, [source, target]) in rows::<2>(pairs, "Evidence")? {
            if damaged(source) || damaged(target) {
                report.unreadable.push(line);
                continue;
            }
            if let Some(&(previous, old)) = unique.get(source) {
                if old == target {
                    report.copies.push(line)
                } else {
                    report.conflicts.extend([previous, line])
                }
                continue;
            }
            unique.insert(source, (line, target));
            obs.push(Observation {
                line,
                source,
                rules: Rule::candidates(source, target),
            });
        }
        report.distinct = obs.len();
        report.conflicts.sort_unstable();
        report.conflicts.dedup();
        if adaptive && report.conflicts.is_empty() {
            report.learned = Some(Learned::fit(&obs));
            report.advice = if obs.len() < 4 {
                "Allowing exceptions needs at least four distinct pairs."
            } else {
                "Experimental suggestions can be wrong. Check each change against new examples."
            };
            return Ok((report, unique.into_keys().collect()));
        }
        if report.conflicts.is_empty() {
            report.general = group(obs.iter());
            if report.general.is_none() && obs.len() >= 4 {
                for edge in [Edge::Prefix, Edge::Suffix] {
                    for k in 1..=2 {
                        let mut sets = BTreeMap::<&str, BTreeSet<usize>>::new();
                        for (i, x) in obs.iter().enumerate() {
                            if let Some((part, _)) = edge.part(x.source, k) {
                                sets.entry(part).or_default().insert(i);
                            }
                        }
                        for (part, idx) in sets {
                            if idx.len() < 2 || idx.len() > obs.len() - 2 {
                                continue;
                            }
                            let Some(mut yes) = group(idx.iter().map(|i| &obs[*i])) else {
                                continue;
                            };
                            let Some(mut no) = group(
                                obs.iter()
                                    .enumerate()
                                    .filter(|(i, _)| !idx.contains(i))
                                    .map(|(_, x)| x),
                            ) else {
                                continue;
                            };
                            yes.rules.retain(|r| r.edge == edge);
                            no.rules.retain(|r| r.edge == edge);
                            if !yes.rules.is_empty() && !no.rules.is_empty() {
                                report.splits.push(Split {
                                    condition: part.into(),
                                    edge,
                                    matches: yes,
                                    otherwise: no,
                                });
                            }
                        }
                    }
                }
            }
        }
        report.advice = if !report.conflicts.is_empty() {
            "Check the competing lines. The same input has different outcomes."
        } else if obs.len() < 2 {
            "Add a different example of the same relation. Copies do not count."
        } else if let Some(g) = &report.general {
            if g.rules.len() == 1 {
                "Test an independent form with a different neighboring sound."
            } else {
                "Several changes fit. Test forms with different beginnings and endings."
            }
        } else if report.splits.is_empty() {
            "No shared rule fits. Add another example from the group that behaved differently."
        } else {
            "The split is provisional. Test a fresh word from each group."
        };
        Ok((report, unique.into_keys().collect()))
    }

    fn predict(&self, q: &str, known: bool) -> Prediction {
        let mut lines = BTreeSet::<usize>::new();
        let mut proposed = None;
        let status = if damaged(q) {
            "unreadable"
        } else if known {
            "in_evidence"
        } else if !self.conflicts.is_empty() {
            lines.extend(&self.conflicts);
            "conflict"
        } else {
            let groups = self.general.iter().chain(self.splits.iter().map(|split| {
                if split.edge.applies(q, &split.condition) {
                    &split.matches
                } else {
                    &split.otherwise
                }
            }));
            let mut proposals = BTreeSet::new();
            for g in groups {
                lines.extend(&g.lines);
                proposals.extend(g.rules.iter().map(|r| r.apply(q)));
            }
            if proposals.is_empty() {
                "insufficient"
            } else if proposals.len() > 1 {
                "ambiguous"
            } else if let Some(Some(form)) = proposals.pop_first() {
                proposed = Some(form);
                "provisional"
            } else {
                "outside_rule"
            }
        };
        let mut prediction = Prediction {
            hypotheses: vec![],
            form: q.into(),
            proposed,
            status,
            lines: lines.into_iter().collect(),
            expected: None,
            check: "unchecked",
        };
        if prediction.status == "insufficient"
            && let Some(learned) = &self.learned
        {
            learned.predict(&mut prediction)
        }
        prediction
    }
}

impl Study {
    pub fn example(stage: u8) -> Self {
        let mut examples = "mtoto watoto\nmgeni wageni".to_owned();
        if stage >= 1 {
            examples.push_str("\nmwalimu walimu")
        }
        if stage >= 2 {
            examples.push_str("\nmwanafunzi wanafunzi")
        }
        Self {
            schema_version: 1,
            adaptive: false,
            examples,
            queries: "mtu\nmkulima\nmwalimu\nmwananchi".into(),
            references: "mtu watu\nmkulima wakulima\nmwalimu walimu\nmwananchi wananchi".into(),
        }
    }
    pub fn evaluate(&self) -> UtResult<Report> {
        if self.schema_version != 1 {
            return Err(usage("Unsupported pattern study version."));
        }
        let (mut report, known) = Report::fit(&self.examples, self.adaptive)?;
        report.queries_sha256 = sha256_str(&self.queries).0;
        let mut tested = BTreeSet::new();
        for (_, [query]) in rows::<1>(&self.queries, "Queries")? {
            if tested.insert(query) {
                report
                    .predictions
                    .push(report.predict(query, known.contains(query)))
            }
        }
        // References are interpreted only after every prediction is frozen.
        let mut refs = BTreeMap::new();
        for (line, [q, answer]) in rows::<2>(&self.references, "References")? {
            if damaged(answer) || damaged(q) || refs.insert(q, answer).is_some() {
                return Err(usage(format!(
                    "Use one clear answer per form. Recheck reference line {line}."
                )));
            }
        }
        for p in &mut report.predictions {
            if p.status == "in_evidence" || p.status == "unreadable" {
                p.check = "excluded";
                continue;
            }
            if let Some(&answer) = refs.get(p.form.as_str()) {
                p.expected = Some(answer.into());
                p.check = match p.proposed.as_deref() {
                    None => {
                        report.abstained += 1;
                        "withheld"
                    }
                    Some(x) if x == answer => {
                        report.matched += 1;
                        "match"
                    }
                    _ => {
                        report.wrong += 1;
                        "incorrect"
                    }
                }
            }
        }
        Ok(report)
    }
}

impl Study {
    pub fn open(path: &Path) -> UtResult<Self> {
        let study: Self = serde_json::from_str(&read_text(path)?)?;
        study.evaluate()?;
        Ok(study)
    }
    pub fn save(&self, path: &Path) -> UtResult<()> {
        self.evaluate()?;
        let data = serde_json::to_vec_pretty(self)?;
        if data.len() > 1_048_576 {
            return Err(usage("This study exceeds 1 MiB."));
        }
        let stage = ut_store::StagedOutput::write_bytes(path, &ut_core::JobId::new(), &data)?;
        ut_store::commit_staged_file(&stage.staged_path, path, ut_core::CollisionPolicy::Fail)?;
        Ok(())
    }
}

fn line_numbers(lines: &[usize]) -> String {
    let mut text = lines
        .iter()
        .take(8)
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    if lines.len() > 8 {
        text.push_str(&format!(" and {} more", lines.len() - 8))
    }
    text
}

impl Group {
    fn summary(&self) -> String {
        let mut s = self.rules.iter().map(Rule::describe).collect::<Vec<_>>();
        s.sort();
        s.dedup();
        if s.len() > 1 {
            format!(
                "{} (one of {} possible changes, lines {})",
                s[0],
                s.len(),
                line_numbers(&self.lines)
            )
        } else {
            format!("{} (lines {})", s[0], line_numbers(&self.lines))
        }
    }
}

impl Report {
    pub fn score(&self) -> String {
        if self.matched + self.wrong + self.abstained == 0 {
            let predicted = self
                .predictions
                .iter()
                .filter(|p| p.proposed.is_some())
                .count();
            format!(
                "{predicted} predictions   /   {} distinct pairs",
                self.distinct
            )
        } else {
            format!(
                "{} correct   /   {} wrong   /   {} withheld",
                self.matched, self.wrong, self.abstained
            )
        }
    }
    pub fn display(&self) -> String {
        let mut parts = vec![];
        for (lines, label) in [
            (&self.conflicts, "Conflicting"),
            (&self.copies, "Repeated"),
            (&self.unreadable, "Damaged"),
        ] {
            if !lines.is_empty() {
                parts.push(format!("{label} lines {}", line_numbers(lines)))
            }
        }
        if let Some(g) = &self.general {
            parts.push(g.summary())
        }
        for split in &self.splits {
            let when = match split.edge {
                Edge::Prefix => "Starts with",
                Edge::Suffix => "Ends in",
            };
            parts.push(format!(
                "{when} {}    {}\nOtherwise    {}",
                split.condition,
                split.matches.summary(),
                split.otherwise.summary()
            ))
        }
        if let Some(learned) = &self.learned {
            let signs = learned
                .grouped_signs
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            let more = if learned.grouped_signs.len() > 20 {
                " …"
            } else {
                ""
            };
            parts.push(format!("{} possible rules from {} pairs. Signs grouped by neighboring characters    {signs}{more}",learned.hypotheses.len(),self.distinct));
        }
        parts.push(self.advice.to_owned());
        for p in &self.predictions {
            let reason = match p.status {
                "in_evidence" => "already in examples",
                "unreadable" => "damaged form",
                "conflict" => "conflicting examples",
                "insufficient" => "more evidence needed",
                "outside_rule" => "outside the rule",
                "local_exception" => "closer examples contradict the general rule",
                "ambiguous" => "possible rules disagree",
                _ => match p.check {
                    "match" => "correct",
                    "incorrect" => "wrong",
                    _ => "unverified",
                },
            };
            let mut row = format!(
                "{}  →  {}     {}",
                p.form,
                p.proposed.as_deref().unwrap_or(if p.check == "excluded" {
                    "Excluded"
                } else {
                    "Withheld"
                }),
                reason
            );
            if let Some(answer) = &p.expected
                && p.check != "match"
            {
                row.push_str(&format!(", expected {answer}"))
            }
            if let Some(learned) = &self.learned {
                for id in &p.hypotheses {
                    let h = &learned.hypotheses[*id - 1];
                    row.push_str(&format!(
                        "\n{} · {} · lines {}",
                        h.context.label(),
                        h.rule.describe(),
                        line_numbers(&h.support)
                    ));
                    if !h.exceptions.is_empty() {
                        row.push_str(&format!(
                            "\nExceptions on lines {}",
                            line_numbers(&h.exceptions)
                        ))
                    }
                }
            } else if !p.lines.is_empty() {
                row.push_str(&format!("\nEvidence on lines {}", line_numbers(&p.lines)))
            }
            parts.push(row)
        }
        parts.join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn assess(e: &str, q: &str, a: &str) -> Report {
        Study {
            schema_version: 1,
            adaptive: false,
            examples: e.into(),
            queries: q.into(),
            references: a.into(),
        }
        .evaluate()
        .expect("valid test study")
    }
    #[test]
    fn feedback_changes_the_learner_only_when_added_to_examples() {
        let mut s = Study::example(0);
        let first = s.evaluate().expect("valid test study");
        assert_eq!((first.matched, first.wrong, first.abstained), (2, 2, 0));
        assert!(first.display().contains("wawalimu"));
        s.references.clear();
        let no_refs = s.evaluate().expect("valid test study");
        assert_eq!(no_refs.wrong, 0);
        assert_eq!(first.queries_sha256, no_refs.queries_sha256);
        for (a, b) in first.predictions.iter().zip(&no_refs.predictions) {
            assert_eq!(a.proposed, b.proposed);
            assert_eq!(a.lines, b.lines);
        }
        let correction = Study::example(1).evaluate().expect("valid test study");
        assert_eq!(correction.abstained, 3);
        assert_eq!(correction.predictions[2].check, "excluded");
        let split = Study::example(2).evaluate().expect("valid test study");
        assert_eq!((split.matched, split.wrong, split.abstained), (3, 0, 0));
        assert_eq!(split.predictions[3].lines, [3, 4]);
        assert!(split.display().contains("Starts with mw"));
        assert!(split.score().contains("3 correct"));
    }

    #[test]
    fn copies_conflicts_damaged_forms_and_seen_inputs_are_not_new_evidence() {
        let r = assess(
            "fo fox\nfo fox\nf? f?x\n\nab abx\nfo bar",
            "fo\nab\nc\nc\n…",
            "c cx",
        );
        assert_eq!(r.copies, [2]);
        assert_eq!(r.unreadable, [3]);
        assert_eq!(r.conflicts, [1, 6]);
        assert_eq!(r.distinct, 2);
        assert_eq!(r.predictions.len(), 4);
        assert_eq!(r.predictions[2].status, "conflict");
        assert_eq!(r.predictions[3].check, "excluded");
        assert_eq!(r.abstained, 1);
        assert!(r.display().contains("Conflicting lines 1, 6"));
        let r = assess("ba bax\nba bax", "foo", "");
        assert!(r.score().contains("0 predictions"));
        assert_eq!(r.predictions[0].status, "insufficient");
    }

    #[test]
    fn compare_complete_graphemes_and_withhold_ambiguous_edits() {
        let r = assess("a\u{301}k uk\na\u{301}p up", "a\u{301}w\na\u{303}w", "");
        assert_eq!(r.predictions[0].proposed.as_deref(), Some("uw"));
        assert_eq!(r.predictions[1].status, "outside_rule");
        let r = assess("pá páx\nká káx", "fá\nfi", "fá fáx\nfi fix");
        assert_eq!(r.predictions[0].check, "match");
        assert_eq!(r.predictions[1].status, "ambiguous");
        assert!(r.display().contains("possible changes"));
        assert!(
            assess("𐀴p 𐀴\n𐀪p 𐀪", "qp", "q qp")
                .display()
                .contains("Remove p")
        );
        assert!(assess("a ax\nb bx", "k", "").display().contains("Add x"));
        assert!(assess("a a\nb b", "k", "").display().contains("unchanged"));
    }

    #[test]
    fn invalid_rows_or_answer_keys_never_silently_change_scores() {
        for (examples, queries, references) in [
            ("missing", "", ""),
            ("a b c", "", ""),
            ("", "a b", ""),
            ("", "a", "a x\na y"),
            ("", "a", "a ?"),
            ("a b", "a", "a"),
            ("x \u{0}", "", ""),
        ] {
            assert!(
                Study {
                    schema_version: 1,
                    adaptive: false,
                    examples: examples.into(),
                    queries: queries.into(),
                    references: references.into()
                }
                .evaluate()
                .is_err()
            )
        }
        assert!(Study::default().evaluate().is_err());
        assert!(rows::<1>(&"a\n".repeat(257), "Test").is_err());
        assert!(rows::<1>(&"a".repeat(65), "Test").is_err());
        assert!(rows::<1>(&" ".repeat(256 * 1024 + 1), "Test").is_err());
        assert!(read_text(Path::new(".")).is_err());
    }

    #[test]
    fn compiles_verifies_and_proposes_falsification_for_executable_rules() {
        let rep = assess("a ax\nb bx", "k", "");
        let rules = compile_executable_rules(&rep);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].apply("tu").as_deref(), Some("tux"));
        let check = verify_rules(&rules, &[("tu", "tux"), ("no", "noy")]);
        assert_eq!(check.matched, 1);
        assert_eq!(check.counterexamples.len(), 1);
        assert_eq!(check.counterexamples[0].2.as_deref(), Some("nox"));

        let split = Study::example(2).evaluate().expect("split study");
        let split_rules = compile_executable_rules(&split);
        assert!(!split_rules.is_empty());
        let probes = propose_falsification_stems(&split_rules, &["mwalimu"]);
        assert!(!probes.is_empty());
    }

    #[test]
    fn compiles_pattern_report_to_fst_and_discovers_nonconcatenative_rules() {
        let split = Study::example(2).evaluate().expect("split study");
        let fst = compile_fst_transducer(&split).expect("compile split to fst");
        assert!(fst.stats().state_count >= 4);
        assert!(fst.synthesize("mtu").iter().any(|s| s.surface == "watu"));
        assert!(fst.analyze("watu").iter().any(|a| a.stem_or_root == "mtu"));
        assert_eq!(
            fst.synthesize("mwalimu")
                .first()
                .map(|s| s.surface.as_str()),
            Some("walimu")
        );

        let circumfix_rules =
            discover_nonconcatenative_rules(&[("mach", "gemacht"), ("kauf", "gekauft")]);
        assert!(circumfix_rules.iter().any(|r| {
            matches!(
                &r.spec,
                crate::morphology_fst::MorphRuleKind::Circumfix { prefix, suffix, .. }
                    if prefix == "ge" && suffix == "t"
            )
        }));

        let infix_rules =
            discover_nonconcatenative_rules(&[("sulat", "sumulat"), ("basa", "bumasa")]);
        assert!(infix_rules.iter().any(|r| {
            matches!(
                &r.spec,
                crate::morphology_fst::MorphRuleKind::Infix { infix, .. } if infix == "um"
            )
        }));

        let redup_rules =
            discover_nonconcatenative_rules(&[("basa", "babasa"), ("sulat", "susulat")]);
        assert!(redup_rules.iter().any(|r| {
            matches!(
                &r.spec,
                crate::morphology_fst::MorphRuleKind::Reduplication {
                    mode: crate::morphology_fst::ReduplicationMode::PartialCv,
                    ..
                }
            )
        }));
    }

    #[test]
    fn non_finnish_circumfix_and_agglutinative_holdouts_abstain_on_conflicts_and_damage() {
        // Family A (synthetic agglutinative suffix): unseen held-out stems generalize, damaged/conflict abstain
        let agg = assess(
            "kalo kaloru\nmepi mepiru\nsana sanaru",
            "tano\nkal?\nsana",
            "tano tanoru",
        );
        assert_eq!(agg.predictions[0].proposed.as_deref(), Some("tanoru"));
        assert_eq!(agg.predictions[0].check, "match");
        assert_eq!(agg.predictions[1].status, "unreadable");
        assert_eq!(agg.predictions[1].proposed, None);
        assert_eq!(agg.predictions[2].check, "excluded");
        assert_eq!(agg.wrong, 0);

        // Contradictory alignment stops guessing (0 wrong confident predictions)
        let conflicted = assess(
            "kalo kaloru\nmepi mepiru\nkalo kalota",
            "tano\nsana",
            "tano tanoru\nsana sanaru",
        );
        assert_eq!(conflicted.wrong, 0);
        assert_eq!(conflicted.abstained, 2);

        // Family B (synthetic circumfix even when stem overlaps prefix substring): ma-...-it
        let circ_rules =
            discover_nonconcatenative_rules(&[("maba", "mamabait"), ("zafar", "mazafarit")]);
        let ana = crate::morphology_fst::MorphAnalyzer::compile(&circ_rules).expect("compile");
        assert!(
            ana.synthesize("badag")
                .iter()
                .any(|s| s.surface == "mabadagit")
        );
        assert!(
            ana.analyze("mamabait")
                .iter()
                .any(|a| a.stem_or_root == "maba")
        );
    }
}

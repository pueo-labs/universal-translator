//! Optional local hypotheses for heterogeneous paradigms. No alphabet, language
//! label, reference answer or query participates in fitting.
use super::*;

/// A greedy cut of the weighted adjacency graph (Sukhotin's heuristic).
/// Frequent neighbors of selected signs become less likely to join them.
/// The resulting class may be useful without labeling it as vowels.
fn partition<'a>(words: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut links = BTreeMap::<&str, BTreeMap<&str, i32>>::new();
    for word in words {
        let mut prev = None;
        for b in word.graphemes(true) {
            if let Some(a) = prev
                && a != b
            {
                *links.entry(a).or_default().entry(b).or_default() += 1;
                *links.entry(b).or_default().entry(a).or_default() += 1;
            }
            prev = Some(b);
        }
    }
    let mut scores: BTreeMap<_, i32> = links
        .iter()
        .map(|(&a, neighbors)| (a, neighbors.values().sum()))
        .collect();
    let mut queue: BTreeSet<_> = scores.iter().map(|(&a, &n)| (n, a)).collect();
    let mut selected = BTreeSet::new();
    while let Some((n, a)) = queue.pop_last() {
        if n <= 0 {
            break;
        }
        selected.insert(a.to_owned());
        scores.remove(a);
        for (&b, w) in &links[a] {
            if let Some(old) = scores.get_mut(b) {
                queue.remove(&(*old, b));
                *old -= 2 * w;
                queue.insert((*old, b));
            }
        }
    }
    selected
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Context {
    All,
    Literal { edge: Edge, fragment: String },
    Nearest { edge: Edge, sign: String },
}

impl Context {
    fn matches_edge(&self, direction: Edge) -> bool {
        match self {
            Context::All => true,
            Context::Literal { edge, .. } | Context::Nearest { edge, .. } => *edge == direction,
        }
    }
    pub(super) fn label(&self) -> String {
        match self {
            Self::All => "Across examples".into(),
            Self::Literal {
                edge: Edge::Prefix,
                fragment,
            } => format!("Starts with {fragment}"),
            Self::Literal {
                edge: Edge::Suffix,
                fragment,
            } => format!("Ends in {fragment}"),
            Self::Nearest {
                edge: Edge::Prefix,
                sign,
            } => format!("First grouped sign is {sign}"),
            Self::Nearest {
                edge: Edge::Suffix,
                sign,
            } => format!("Last grouped sign is {sign}"),
        }
    }
}

#[derive(Serialize)]
pub struct Hypothesis {
    pub id: usize,
    pub context: Context,
    pub rule: Rule,
    pub support: Vec<usize>,
    pub exceptions: Vec<usize>,
}

type Samples = Vec<(usize, Option<Rule>)>;

#[derive(Serialize)]
pub struct Learned {
    pub grouped_signs: BTreeSet<String>,
    pub hypotheses: Vec<Hypothesis>,
    #[serde(skip)]
    samples: BTreeMap<Context, Samples>,
}

fn contexts(form: &str, signs: &BTreeSet<String>) -> Vec<Context> {
    let mut keys = vec![Context::All];
    for edge in [Edge::Prefix, Edge::Suffix] {
        for k in 1..=3 {
            if let Some((fragment, _)) = edge.part(form, k) {
                keys.push(Context::Literal {
                    edge,
                    fragment: fragment.to_owned(),
                })
            }
        }
        let mut it = form.graphemes(true);
        let in_set = |s: &&str| signs.contains(*s);
        let at = match edge {
            Edge::Prefix => it.find(in_set),
            Edge::Suffix => it.rfind(in_set),
        };
        if let Some(sign) = at {
            keys.push(Context::Nearest {
                edge,
                sign: sign.to_owned(),
            });
        }
    }
    keys
}

fn shortest(obs: &Observation<'_>) -> Option<Rule> {
    obs.rules
        .iter()
        .min_by_key(|r| {
            // Prefer the longest shared stem. Resolve identity consistently.
            let len = r.remove.graphemes(true).count();
            (
                len,
                if r.insert == r.remove {
                    r.edge == Edge::Prefix
                } else {
                    r.edge == Edge::Suffix
                },
            )
        })
        .cloned()
}

impl Learned {
    pub(super) fn fit(obs: &[Observation<'_>]) -> Self {
        let grouped_signs = partition(obs.iter().map(|o| o.source));
        let mut samples = BTreeMap::<Context, Samples>::new();
        for item in obs {
            let edit = shortest(item);
            for key in contexts(item.source, &grouped_signs) {
                samples
                    .entry(key)
                    .or_default()
                    .push((item.line, edit.clone()));
            }
        }
        let mut hypotheses = vec![];
        for (context, items) in &samples {
            if items.len() < 4 || (*context == Context::All && items.len() < 12) {
                continue;
            }
            let mut votes = BTreeMap::<&Rule, usize>::new();
            for (_, candidate) in items {
                if let Some(r) = candidate {
                    *votes.entry(r).or_default() += 1;
                }
            }
            for (rule, hits) in votes {
                // A non-transformable example stays in the denominator.
                if !context.matches_edge(rule.edge)
                    || (hits != items.len() && (hits < 12 || 100 * hits < 92 * items.len()))
                {
                    continue;
                }
                let mut support = vec![];
                let mut exceptions = vec![];
                for (line, change) in items {
                    if change.as_ref() == Some(rule) {
                        support.push(*line)
                    } else {
                        exceptions.push(*line)
                    }
                }
                hypotheses.push(Hypothesis {
                    id: hypotheses.len() + 1,
                    context: context.clone(),
                    rule: rule.clone(),
                    support,
                    exceptions,
                });
            }
        }
        Self {
            grouped_signs,
            hypotheses,
            samples,
        }
    }

    // A common change cannot override contrary evidence for a closer match.
    fn vetoed(&self, keys: &[Context], rule: &Rule) -> bool {
        let closest = keys
            .iter()
            .rev()
            .filter(|k| matches!(k,Context::Literal{edge,..} if *edge==rule.edge))
            .find_map(|k| self.samples.get(k));
        closest.is_some_and(|items| {
            items
                .iter()
                .filter(|(_, r)| r.as_ref() == Some(rule))
                .count()
                * 2
                <= items.len()
        })
    }

    pub(super) fn predict(&self, p: &mut Prediction) {
        let keys = contexts(&p.form, &self.grouped_signs);
        let mut proposals = BTreeSet::new();
        let mut lines = BTreeSet::<usize>::new();
        let mut veto = false;
        for h in &self.hypotheses {
            if !keys.contains(&h.context) {
                continue;
            }
            let Some(output) = h.rule.apply(&p.form) else {
                continue;
            };
            if h.context == Context::All && self.vetoed(&keys, &h.rule) {
                veto = true;
                continue;
            }
            proposals.insert(output);
            p.hypotheses.push(h.id);
            lines.extend(&h.support);
        }
        p.lines = lines.into_iter().collect();
        p.status = match proposals.len() {
            0 if veto => "local_exception",
            0 => "insufficient",
            1 => {
                p.proposed = proposals.pop_first();
                "experimental"
            }
            _ => "ambiguous",
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trial(pairs: &str, queries: &str) -> Report {
        Study {
            schema_version: 1,
            adaptive: true,
            examples: pairs.into(),
            queries: queries.into(),
            references: String::new(),
        }
        .evaluate()
        .expect("valid pairs")
    }

    #[test]
    fn local_rules_retain_their_own_evidence_and_ignore_duplicate_votes() {
        let pairs = "bi bix\nki kix\nsi six\nmi mix\nto toz\nno noz\npo poz\nfo foz";
        let scored = trial(pairs, "zi\nlo\nbi\n?");
        assert_eq!(scored.predictions[0].proposed.as_deref(), Some("zix"));
        assert_eq!(scored.predictions[1].proposed.as_deref(), Some("loz"));
        assert_eq!(scored.predictions[0].lines, [1, 2, 3, 4]);
        assert_eq!(scored.predictions[1].lines, [5, 6, 7, 8]);
        assert_eq!(scored.predictions[2].check, "excluded");
        assert_eq!(scored.predictions[3].check, "excluded");
        assert!(scored.display().contains("Ends in i"));
        let unchanged = trial("bi bix\nki kix\nsi six\nbi bix\nni ?", "zi");
        assert!(unchanged.predictions[0].proposed.is_none());
        let blocked = trial(&format!("{pairs}\nmi miz"), "zi");
        assert_eq!(blocked.predictions[0].status, "conflict");
    }

    #[test]
    fn dominant_rule_reports_exceptions_and_yields_to_local_evidence() {
        let pairs = "ba bas\nkc kcs\nbd bds\nfe fes\nbf bfs\ngh ghs\nli lis\njk jks\nal als\nam ams\nan ans\nap aps\nxy xies";
        let r = trial(pairs, "xy\nky\nho");
        assert_eq!(r.predictions[1].status, "local_exception");
        assert_eq!(r.predictions[2].proposed.as_deref(), Some("hos"));
        assert!(r.display().contains("Exceptions on lines 13"));
        let more = trial(&format!("{pairs}\nus ut"), "ho");
        assert!(more.predictions[0].proposed.is_none());
    }

    #[test]
    fn learned_character_groups_do_not_split_combining_marks() {
        let group = partition(["ba\u{301}k", "ca\u{301}d", "fa\u{301}p", "sa\u{301}"].into_iter());
        assert_eq!(group, ["a\u{301}".to_string()].into_iter().collect());
        let prefix = trial("xa wxa\nxb wxb\nxc wxc\nxd wxd", "xe");
        assert_eq!(prefix.predictions[0].proposed.as_deref(), Some("wxe"));
        assert!(prefix.display().contains("Starts with x"));
        let tiny = trial("ab ba", "xy");
        assert!(tiny.advice.contains("four"));
    }
}

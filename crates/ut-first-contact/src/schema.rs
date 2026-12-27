use serde::{Deserialize, Serialize};
use ut_core::ContentHash;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentManifest {
    pub participants: Vec<String>,
    pub local_only: bool,
    pub allow_export: bool,
    pub notes: String,
}

impl Default for ConsentManifest {
    fn default() -> Self {
        Self {
            participants: vec!["local_user".into()],
            local_only: true,
            allow_export: true,
            notes: "Explicit local-only session; no redistribution without participant consent."
                .into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Inbound,
    OutboundExperimental,
    SharedDemo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "modality", rename_all = "snake_case")]
pub enum SignalAnchor {
    Glyphs {
        tokens: Vec<String>,
    },
    AudioRange {
        /// A manual time annotation may have no recording. A transcription
        /// digest is not evidence of the bytes in a recording.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset_sha256: Option<ContentHash>,
        start_ms: u64,
        end_ms: u64,
        /// Human-marked discrete tone/tap cluster labels for the time range.
        tokens: Vec<String>,
    },
    ImageRegion {
        asset_sha256: ContentHash,
        bbox: [u32; 4],
        tokens: Vec<String>,
    },
}

impl SignalAnchor {
    pub fn tokens(&self) -> &[String] {
        match self {
            Self::Glyphs { tokens }
            | Self::AudioRange { tokens, .. }
            | Self::ImageRegion { tokens, .. } => tokens,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    HumanManual,
    PartnerMarked,
    AutoAdapter(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroundedContext {
    pub candidate_actions: Vec<String>,
    pub candidate_objects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demonstrated_pair: Option<(String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_succeeded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PartnerFeedback {
    Accepted,
    Rejected,
    Corrected {
        replaces_event_id: u64,
        corrected_action: String,
        corrected_object: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeEvent {
    pub event_id: u64,
    pub direction: Direction,
    pub signal: SignalAnchor,
    pub segmentation_source: Provenance,
    pub world_context: GroundedContext,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partner_feedback: Option<PartnerFeedback>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartnerCommitment {
    pub commitment_id: String,
    pub signal_token: String,
    pub meaning: String,
    pub confirmed_by_event_id: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicStatus {
    UnconfirmedModelGuess,
    SupportedNotUnique,
    PartnerConfirmed,
    Contradicted,
    Reopened,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hypothesis {
    pub id: String,
    pub description: String,
    pub status: EpistemicStatus,
    pub posterior_prob: f64,
    pub log_likelihood: f64,
    pub supporting_event_ids: Vec<u64>,
    pub counterexample_event_ids: Vec<u64>,
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbstentionReason {
    SymmetricUnobservedFactors,
    InsufficientContrast,
    ConfoundedCooccurrence,
    BelowConfidenceThreshold,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExperimentProposal {
    pub action: String,
    pub object: String,
    pub expected_information_gain: f64,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EquivalenceClass {
    pub class_id: String,
    pub competing_interpretations: Vec<String>,
    pub combined_posterior: f64,
    pub reason: AbstentionReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distinguishing_experiment: Option<ExperimentProposal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contradiction {
    pub event_id: u64,
    pub prior_event_id: u64,
    pub description: String,
    pub reopened_tokens: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceState {
    pub adapter_id: String,
    pub computed_at_event: u64,
    pub hypotheses: Vec<Hypothesis>,
    pub equivalence_classes: Vec<EquivalenceClass>,
    pub contradictions: Vec<Contradiction>,
    pub next_proposals: Vec<ExperimentProposal>,
}

/// Model-independent, portable event-sourced First Contact session bundle.
/// Deleting `inference_snapshot` and running a different `InferenceAdapter` reproduces beliefs
/// strictly from `events` + `commitments` — model guesses can NEVER silently become facts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionBundle {
    pub schema_version: String,
    pub session_id: String,
    pub consent: ConsentManifest,
    pub events: Vec<ExchangeEvent>,
    pub commitments: Vec<PartnerCommitment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inference_snapshot: Option<InferenceState>,
}

impl SessionBundle {
    pub fn new(session_id: impl Into<String>, consent: ConsentManifest) -> Self {
        Self {
            schema_version: "first-contact.v1".into(),
            session_id: session_id.into(),
            consent,
            events: Vec::new(),
            commitments: Vec::new(),
            inference_snapshot: None,
        }
    }

    pub fn push_event(&mut self, mut ev: ExchangeEvent) -> u64 {
        let id = (self.events.len() as u64) + 1;
        ev.event_id = id;
        if let Some(PartnerFeedback::Corrected {
            replaces_event_id, ..
        }) = &ev.partner_feedback
        {
            let target_id = *replaces_event_id;
            if let Some(old) = self.events.iter_mut().find(|e| e.event_id == target_id) {
                old.superseded_by = Some(id);
            }
            // Selectively mark only commitments tied to the superseded event inactive
            for c in &mut self.commitments {
                if c.confirmed_by_event_id == target_id {
                    c.active = false;
                }
            }
        }
        self.events.push(ev);
        id
    }

    /// Export grounded session evidence to standard CLDF (Cross-Linguistic Data Formats) CSV + JSON-LD descriptor.
    pub fn export_cldf_examples_csv(&self) -> (String, String) {
        let mut csv = String::from(
            "ID,Direction,Tokens,CandidateActions,CandidateObjects,DemonstratedPair,Provenance,SupersededBy,Language_ID,Feedback,AudioStart_ms,AudioEnd_ms,Asset_SHA256\n",
        );
        for ev in &self.events {
            let toks = ev.signal.tokens().join(" ");
            let acts = ev.world_context.candidate_actions.join(";");
            let objs = ev.world_context.candidate_objects.join(";");
            let pair = ev
                .world_context
                .demonstrated_pair
                .as_ref()
                .map(|(a, o)| format!("{a}:{o}"))
                .unwrap_or_default();
            let sup = ev
                .superseded_by
                .map(|id| id.to_string())
                .unwrap_or_default();
            let prov = format!("{:?}", ev.segmentation_source);
            let feedback = match ev.partner_feedback {
                Some(PartnerFeedback::Accepted) => "accepted",
                Some(PartnerFeedback::Rejected) => "rejected",
                Some(PartnerFeedback::Corrected { .. }) => "corrected",
                None => "unconfirmed",
            };
            let (start, end, digest) = match &ev.signal {
                SignalAnchor::AudioRange {
                    asset_sha256,
                    start_ms,
                    end_ms,
                    ..
                } => (
                    start_ms.to_string(),
                    end_ms.to_string(),
                    asset_sha256
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                ),
                SignalAnchor::ImageRegion { asset_sha256, .. } => {
                    (String::new(), String::new(), asset_sha256.to_string())
                }
                SignalAnchor::Glyphs { .. } => Default::default(),
            };
            csv.push_str(&format!(
                "{},{:?},{},{},{},{},{},{},und,{feedback},{start},{end},{}\n",
                ev.event_id,
                ev.direction,
                ut_core::glossary::csv_escape_safe(&toks),
                ut_core::glossary::csv_escape_safe(&acts),
                ut_core::glossary::csv_escape_safe(&objs),
                ut_core::glossary::csv_escape_safe(&pair),
                ut_core::glossary::csv_escape_safe(&prov),
                sup,
                ut_core::glossary::csv_escape_safe(&digest)
            ));
        }

        let columns: Vec<_> = csv
            .lines()
            .next()
            .unwrap_or_default()
            .split(',')
            .map(|name| {
                let mut column = serde_json::json!({"name":name});
                let property = match name {
                    "ID" => Some("id"),
                    "Language_ID" => Some("languageReference"),
                    "Tokens" => Some("primaryText"),
                    _ => None,
                };
                if let Some(term) = property {
                    column["propertyUrl"] =
                        serde_json::json!(format!("http://cldf.clld.org/v1.0/terms.rdf#{term}"));
                    column["required"] = serde_json::json!(true);
                }
                column
            })
            .collect();
        let metadata = serde_json::json!({
            "@context": ["http://www.w3.org/ns/csvw", {"@language": "en"}],
            "dc:conformsTo": "http://cldf.clld.org/v1.0/terms.rdf#Generic",
            "dc:title": format!("First Contact Session {}", self.session_id),
            "tables": [{
                "url": "examples.csv",
                "tableSchema": {"columns": columns, "primaryKey": "ID"},
                "dc:conformsTo": "http://cldf.clld.org/v1.0/terms.rdf#ExampleTable"
            }]
        })
        .to_string();
        (csv, metadata)
    }

    /// Export audio-anchored events to ELAN EAF (`TIME_SLOT` + `ALIGNABLE_ANNOTATION`) XML.
    pub fn export_elan_eaf(&self) -> String {
        use std::collections::BTreeMap;
        use std::fmt::Write;

        // ELAN requires time slots in chronological order. Shared boundaries must
        // keep the same ID even when observations arrived out of order.
        let mut times = BTreeMap::new();
        let mut ranges = Vec::new();
        for ev in &self.events {
            if let SignalAnchor::AudioRange {
                start_ms,
                end_ms,
                tokens,
                ..
            } = &ev.signal
            {
                times.insert(*start_ms, 0);
                times.insert(*end_ms, 0);
                ranges.push((*start_ms, *end_ms, ev, tokens));
            }
        }
        let mut slots = String::new();
        for (i, (time, id)) in times.iter_mut().enumerate() {
            *id = i + 1;
            let _ = writeln!(
                slots,
                "    <TIME_SLOT TIME_SLOT_ID=\"ts{id}\" TIME_VALUE=\"{time}\"/>"
            );
        }
        ranges.sort_by_key(|&(start, end, ev, _)| (start, end, ev.event_id));
        // Split overlapping annotations across tiers. A rejected or superseded
        // observation must never be indistinguishable from an active example.
        let mut tiers: BTreeMap<&str, Vec<(u64, String)>> = BTreeMap::new();
        for (start, end, ev, tokens) in ranges {
            let status = if ev.superseded_by.is_some() {
                "superseded"
            } else if matches!(ev.partner_feedback, Some(PartnerFeedback::Rejected)) {
                "rejected"
            } else if ev.world_context.task_succeeded != Some(true) {
                "unconfirmed"
            } else {
                "signals"
            };
            let lanes = tiers.entry(status).or_default();
            let index = lanes
                .iter()
                .position(|(until, _)| *until <= start)
                .unwrap_or(lanes.len());
            if index == lanes.len() {
                lanes.push((end, String::new()));
            }
            let (until, annotations) = &mut lanes[index];
            *until = end;
            let text = tokens
                .join(" ")
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let _ = writeln!(
                annotations,
                "    <ANNOTATION><ALIGNABLE_ANNOTATION ANNOTATION_ID=\"a{}\" TIME_SLOT_REF1=\"ts{}\" TIME_SLOT_REF2=\"ts{}\"><ANNOTATION_VALUE>{text}</ANNOTATION_VALUE></ALIGNABLE_ANNOTATION></ANNOTATION>",
                ev.event_id, times[&start], times[&end]
            );
        }
        let mut xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ANNOTATION_DOCUMENT xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"https://www.mpi.nl/tools/elan/EAFv3.0.xsd\" AUTHOR=\"UniversalTranslator\" DATE=\"1970-01-01T00:00:00Z\" FORMAT=\"3.0\" VERSION=\"3.0\">\n  <HEADER MEDIA_FILE=\"\" TIME_UNITS=\"milliseconds\"/>\n  <TIME_ORDER>\n{slots}  </TIME_ORDER>\n"
        );
        for (label, lanes) in tiers {
            for (index, (_, annotations)) in lanes.into_iter().enumerate() {
                let id = if index == 0 {
                    label.to_owned()
                } else {
                    format!("{label}-{}", index + 1)
                };
                let _ = writeln!(
                    xml,
                    "  <TIER TIER_ID=\"{id}\" LINGUISTIC_TYPE_REF=\"default-lt\">\n{annotations}  </TIER>"
                );
            }
        }
        xml.push_str("  <LINGUISTIC_TYPE LINGUISTIC_TYPE_ID=\"default-lt\" TIME_ALIGNABLE=\"true\" GRAPHIC_REFERENCES=\"false\"/>\n</ANNOTATION_DOCUMENT>\n");
        xml
    }
}

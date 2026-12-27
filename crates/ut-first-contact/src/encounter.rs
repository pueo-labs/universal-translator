use crate::*;
use std::{collections::HashSet, fs, io::Read};
use ut_core::{UtError, UtResult};
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct FirstContactSessionFile {
    pub ontology: WorldOntology,
    pub bundle: SessionBundle,
}

impl FirstContactSessionFile {
    pub fn validate(&self) -> UtResult<()> {
        let b = &self.bundle;
        let valid_labels = |labels: &[String]| {
            !labels.is_empty()
                && labels.len() <= 32
                && labels
                    .iter()
                    .all(|s| !s.trim().is_empty() && s.len() <= 128)
                && labels.iter().collect::<HashSet<_>>().len() == labels.len()
        };
        if b.schema_version != "first-contact.v1"
            || !valid_labels(&self.ontology.actions)
            || !valid_labels(&self.ontology.objects)
            || b.events.len() > 4096
            || b.commitments.len() > 4096
            || b.events.iter().enumerate().any(|(i, e)| {
                e.event_id != i as u64 + 1
                    || e.signal.tokens().len() != 2
                    || e.signal.tokens().iter().any(|s| {
                        s.is_empty()
                            || s.len() > 128
                            || s.chars()
                                .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
                    })
            })
        {
            return Err(UtError::Usage("Invalid session. Use 1 to 32 distinct labels per inventory and two tokens per observation.".into()));
        }
        let mut confirmed = HashSet::new();
        for c in b.commitments.iter().filter(|c| c.active) {
            if !confirmed.insert(&c.signal_token)
                || !self.supports(c.confirmed_by_event_id, &c.signal_token, &c.meaning)
            {
                return Err(UtError::Usage(
                    "Unverified or duplicate agreement. Check the cited observation.".into(),
                ));
            }
        }
        for e in &b.events {
            if e.world_context
                .demonstrated_pair
                .as_ref()
                .is_some_and(|(a, o)| {
                    !self.ontology.actions.contains(a) || !self.ontology.objects.contains(o)
                })
                || e.superseded_by
                    .is_some_and(|id| id <= e.event_id || id > b.events.len() as u64)
                || matches!(&e.signal, SignalAnchor::AudioRange{start_ms,end_ms,..} if end_ms <= start_ms)
            {
                return Err(UtError::Usage(
                    "An observation has an invalid context or correction.".into(),
                ));
            }
            if let Some(id) = e.superseded_by
                && !matches!(&b.events[id as usize - 1].partner_feedback,
                    Some(PartnerFeedback::Corrected { replaces_event_id, .. }) if *replaces_event_id == e.event_id)
            {
                return Err(UtError::Usage(
                    "Observation lacks a matching correction.".into(),
                ));
            }
            if let Some(PartnerFeedback::Corrected {
                replaces_event_id,
                corrected_action,
                corrected_object,
            }) = &e.partner_feedback
                && (*replaces_event_id == 0
                    || *replaces_event_id >= e.event_id
                    || b.events[*replaces_event_id as usize - 1].superseded_by != Some(e.event_id)
                    || !e.world_context.demonstrated_pair.as_ref().is_some_and(
                        |(action, object)| action == corrected_action && object == corrected_object,
                    ))
            {
                return Err(UtError::Usage(
                    "Correction does not reference the original observation.".into(),
                ));
            }
        }
        Ok(())
    }
}

pub fn load_fc_file(path: impl AsRef<std::path::Path>) -> UtResult<FirstContactSessionFile> {
    let mut raw = Vec::new();
    fs::File::open(path)?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)?;
    if raw.len() > 8 * 1024 * 1024 {
        return Err(UtError::Usage("Session exceeds 8 MiB.".into()));
    }
    let session: FirstContactSessionFile = serde_json::from_slice(&raw)?;
    session.validate()?;
    Ok(session)
}

impl FirstContactSessionFile {
    fn supports(&self, id: u64, token: &str, meaning: &str) -> bool {
        self.bundle.events.iter().any(|e| {
            e.event_id == id
                && e.superseded_by.is_none()
                && e.signal.tokens().iter().any(|s| s == token)
                && e.world_context.task_succeeded == Some(true)
                && !matches!(e.partner_feedback, Some(PartnerFeedback::Rejected))
                && e.world_context
                    .demonstrated_pair
                    .as_ref()
                    .is_some_and(|(a, o)| meaning == a || meaning == o)
        })
    }
    pub fn confirm(&mut self, id: u64, token: String, meaning: String) -> UtResult<()> {
        if !self.supports(id, &token, &meaning) || self.bundle.commitments.len() >= 4096 {
            return Err(UtError::Usage(
                "The selected observation does not support this agreement.".into(),
            ));
        }
        for c in &mut self.bundle.commitments {
            if c.signal_token == token {
                c.active = false;
            }
        }
        self.bundle.commitments.push(PartnerCommitment {
            commitment_id: ut_core::JobId::new().0,
            signal_token: token,
            meaning,
            confirmed_by_event_id: id,
            active: true,
        });
        self.bundle.inference_snapshot = None;
        Ok(())
    }
    pub fn retract(&mut self, token: &str) -> UtResult<()> {
        let agreement = self
            .bundle
            .commitments
            .iter_mut()
            .find(|c| c.active && c.signal_token == token)
            .ok_or_else(|| UtError::Usage("Choose one agreed token in this encounter.".into()))?;
        agreement.active = false;
        self.bundle.inference_snapshot = None;
        Ok(())
    }
    pub fn describe(&self) -> String {
        use std::fmt::Write;
        let state = ExactBoedAdapter::default().infer(&self.bundle, &self.ontology);
        let mut msg = format!(
            "Participants    {}\nActions    {}\nObjects    {}\n\nObservations\n",
            self.bundle.consent.participants.join(", "),
            self.ontology.actions.join(", "),
            self.ontology.objects.join(", ")
        );
        for e in &self.bundle.events {
            if let Some((a, o)) = &e.world_context.demonstrated_pair {
                let _ = writeln!(
                    msg,
                    "{}   {}    /    {a} {o}    {}",
                    e.event_id,
                    e.signal.tokens().join(" "),
                    if let Some(id) = e.superseded_by {
                        format!("corrected by {id}")
                    } else if e.world_context.task_succeeded == Some(true) {
                        String::new()
                    } else {
                        "unconfirmed".into()
                    }
                );
            }
        }
        msg.push_str("\nPossible meanings\n");
        for h in state.hypotheses.iter().take(8) {
            let _ = writeln!(msg, "{}", h.description);
        }
        if self.bundle.events.is_empty() || !state.equivalence_classes.is_empty() {
            msg.push_str("Not enough evidence to decide.\n");
        }
        msg.push_str("\nWe agreed\n");
        let active = self
            .bundle
            .commitments
            .iter()
            .filter(|c| c.active)
            .collect::<Vec<_>>();
        if active.is_empty() {
            msg.push_str("No agreements in this encounter.\n");
        }
        for c in active {
            let _ = writeln!(
                msg,
                "{} means {}    (observation {})",
                c.signal_token, c.meaning, c.confirmed_by_event_id
            );
        }
        if let Some(p) = state.next_proposals.first() {
            let _ = writeln!(
                msg,
                "\nTry next    {} {}\n{}",
                p.action, p.object, p.rationale
            );
        }
        msg
    }
}

//! Bitemporal SQLite Temporal Knowledge Graph (TKG) and companion profile storage.
//!
//! Every learned term, speaker preference, comedy cultural note, or user rule lives inside an
//! explicit isolation `scope` (`profile`, `project:<id>`, `comedy:<audience>`, `encounter:<partner>`)
//! and tracks both valid time (`valid_from`..`valid_to`) and transaction time (`tx_from`..`tx_to`).
//! Updates write a new edge and close out the superseded row (`tx_to`, `superseded_by`) instead of
//! overwriting history.

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use ut_core::{JobId, UtError, UtResult};

use crate::db::UtStore;

pub const DEFAULT_ALLOWLIST: [&str; 4] = [
    "en.wiktionary.org",
    "jisho.org",
    "en.wikipedia.org",
    "ja.wikipedia.org",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    #[default]
    Standard,
    /// Paranoid zero-logging mode: in-memory only, no disk session/TKG writes, online blocked.
    Ephemeral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnlineTier {
    #[default]
    Offline,
    Ask,
    Allowlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvatarStyle {
    Ink,
    #[default]
    Ocean,
    Amber,
    Jade,
    Custom,
    Off,
}

impl AvatarStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ink => "ink",
            Self::Ocean => "ocean",
            Self::Amber => "amber",
            Self::Jade => "jade",
            Self::Custom => "custom",
            Self::Off => "off",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ink" => Some(Self::Ink),
            "ocean" => Some(Self::Ocean),
            "amber" => Some(Self::Amber),
            "jade" => Some(Self::Jade),
            "custom" => Some(Self::Custom),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionProfile {
    /// Optional companion name; empty displays neutral `"Translator"`.
    pub display_name: String,
    pub avatar_style: AvatarStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_image_path: Option<String>,
    pub reduced_motion: bool,
    pub privacy_mode: PrivacyMode,
    pub online_tier: OnlineTier,
    pub allowlist: Vec<String>,
}

impl Default for CompanionProfile {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            avatar_style: AvatarStyle::Ocean,
            avatar_image_path: None,
            reduced_motion: false,
            privacy_mode: PrivacyMode::Standard,
            online_tier: OnlineTier::Offline,
            allowlist: DEFAULT_ALLOWLIST
                .into_iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

impl CompanionProfile {
    pub fn effective_name(&self) -> &str {
        let trimmed = self.display_name.trim();
        if trimmed.is_empty() {
            "Translator"
        } else {
            trimmed
        }
    }

    pub fn validate(&mut self) -> UtResult<()> {
        self.display_name = self.display_name.trim().to_string();
        if self.display_name.chars().count() > 64 || self.display_name.chars().any(char::is_control)
        {
            return Err(UtError::Usage(
                "Companion name must be up to 64 printable characters.".into(),
            ));
        }
        if let Some(path) = &self.avatar_image_path {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                self.avatar_image_path = None;
            } else if trimmed.len() > 512 || trimmed.chars().any(char::is_control) {
                return Err(UtError::Usage("Avatar path is invalid or too long.".into()));
            } else {
                self.avatar_image_path = Some(trimmed.to_string());
            }
        }
        if self.allowlist.len() > 64 {
            return Err(UtError::Usage(
                "Online allowlist holds up to 64 hostnames.".into(),
            ));
        }
        let mut clean_hosts = Vec::with_capacity(self.allowlist.len());
        for entry in &self.allowlist {
            let host = normalized_host(entry).ok_or_else(|| {
                UtError::Usage(format!(
                    "Invalid allowlist domain `{entry}`. Use a public ASCII hostname such as en.wiktionary.org."
                ))
            })?;
            if !clean_hosts.contains(&host) {
                clean_hosts.push(host);
            }
        }
        self.allowlist = clean_hosts;
        Ok(())
    }
}

/// Normalize a hostname or `https://host/...` string into a valid public lowercase ASCII domain.
pub fn normalized_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 253 || trimmed.chars().any(char::is_control) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let without_scheme = if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else if lower.contains("://") {
        return None;
    } else {
        lower.as_str()
    };
    let host = without_scheme
        .split(['/', '?', '#'])
        .next()?
        .split(':')
        .next()?
        .trim_end_matches('.');
    if !host.contains('.')
        || host.ends_with(".local")
        || host.ends_with(".localhost")
        || host == "localhost"
        || host.split('.').any(|seg| {
            seg.is_empty()
                || seg.len() > 63
                || seg.starts_with('-')
                || seg.ends_with('-')
                || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    // Reject bare dotted-quad IP literals as domain entries.
    if host
        .split('.')
        .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(host.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TkgEntity {
    pub entity_id: String,
    pub scope: String,
    pub entity_type: String,
    pub canonical_name: String,
    pub aliases: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TkgEdge {
    pub edge_id: String,
    pub scope: String,
    pub subject_id: String,
    pub subject_name: String,
    pub predicate: String,
    pub object_text: String,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    pub tx_from: i64,
    pub tx_to: Option<i64>,
    pub superseded_by: Option<String>,
    pub provenance: String,
    pub approval_state: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TkgAssertion {
    pub scope: String,
    pub entity_type: String,
    pub subject_name: String,
    pub predicate: String,
    pub object_text: String,
    #[serde(default)]
    pub valid_from: Option<i64>,
    pub provenance: String,
    pub approval_state: String,
    pub confidence: f64,
    pub supersede_existing: bool,
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn next_tx_ms(tx: &rusqlite::Transaction<'_>) -> UtResult<i64> {
    let wall = unix_now_ms();
    let max_seen: Option<i64> = tx
        .query_row(
            "SELECT MAX(v) FROM (
                SELECT COALESCE(MAX(tx_from), 0) AS v FROM tkg_edges
                UNION ALL
                SELECT COALESCE(MAX(tx_to), 0) AS v FROM tkg_edges
            )",
            [],
            |r| r.get(0),
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
    Ok(max_seen.map_or(wall, |m| wall.max(m + 1)))
}

fn clean_field(name: &str, raw: &str, max_chars: usize) -> UtResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
    {
        return Err(UtError::Usage(format!(
            "Field `{name}` must be 1..={max_chars} printable characters."
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn init_tkg_schema(conn: &Connection) -> UtResult<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS tkg_entities (
            entity_id TEXT PRIMARY KEY,
            scope TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            canonical_name TEXT NOT NULL,
            aliases_json TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tkg_entities_lookup
            ON tkg_entities(scope, canonical_name COLLATE NOCASE);

        CREATE TABLE IF NOT EXISTS tkg_edges (
            edge_id TEXT PRIMARY KEY,
            scope TEXT NOT NULL,
            subject_id TEXT NOT NULL REFERENCES tkg_entities(entity_id) ON DELETE CASCADE,
            subject_name TEXT NOT NULL,
            predicate TEXT NOT NULL,
            object_text TEXT NOT NULL,
            valid_from INTEGER NOT NULL,
            valid_to INTEGER,
            tx_from INTEGER NOT NULL,
            tx_to INTEGER,
            superseded_by TEXT,
            provenance TEXT NOT NULL,
            approval_state TEXT NOT NULL,
            confidence REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tkg_edges_bitemporal
            ON tkg_edges(scope, valid_from, valid_to, tx_from, tx_to);
        CREATE INDEX IF NOT EXISTS idx_tkg_edges_subject
            ON tkg_edges(scope, subject_id, predicate);

        CREATE TABLE IF NOT EXISTS tkg_profile (
            profile_key TEXT PRIMARY KEY,
            profile_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        ",
    )
    .map_err(|e| UtError::Storage(e.to_string()))?;
    Ok(())
}

fn read_edge_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TkgEdge> {
    Ok(TkgEdge {
        edge_id: r.get(0)?,
        scope: r.get(1)?,
        subject_id: r.get(2)?,
        subject_name: r.get(3)?,
        predicate: r.get(4)?,
        object_text: r.get(5)?,
        valid_from: r.get(6)?,
        valid_to: r.get(7)?,
        tx_from: r.get(8)?,
        tx_to: r.get(9)?,
        superseded_by: r.get(10)?,
        provenance: r.get(11)?,
        approval_state: r.get(12)?,
        confidence: r.get(13)?,
    })
}

fn tokenize_query(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_alphanumeric())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl UtStore {
    pub fn load_companion_profile(&self) -> UtResult<CompanionProfile> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT profile_json FROM tkg_profile WHERE profile_key = 'default'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;
        match json {
            Some(raw) => Ok(serde_json::from_str(&raw)?),
            None => Ok(CompanionProfile::default()),
        }
    }

    pub fn save_companion_profile(&mut self, profile: &CompanionProfile) -> UtResult<()> {
        let mut clean = profile.clone();
        clean.validate()?;
        let json = serde_json::to_string(&clean)?;
        let now = unix_now_ms();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.execute(
            "INSERT INTO tkg_profile (profile_key, profile_json, updated_at)
             VALUES ('default', ?1, ?2)
             ON CONFLICT(profile_key) DO UPDATE SET
               profile_json = excluded.profile_json,
               updated_at = excluded.updated_at",
            params![json, now],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(())
    }

    /// Assert a scoped bitemporal fact. When `supersede_existing` is true, any currently
    /// active (`tx_to IS NULL`) edge for the same `(scope, subject, predicate)` has its
    /// `tx_to`, `valid_to`, and `superseded_by` closed atomically without deleting history.
    pub fn assert_tkg_edge(&mut self, input: &TkgAssertion) -> UtResult<TkgEdge> {
        let scope = clean_field("scope", &input.scope, 128)?;
        let entity_type = clean_field("entity_type", &input.entity_type, 64)?;
        let subject_name = clean_field("subject_name", &input.subject_name, 160)?;
        let predicate = clean_field("predicate", &input.predicate, 96)?;
        let object_text = clean_field("object_text", &input.object_text, 2048)?;
        let provenance = clean_field("provenance", &input.provenance, 160)?;
        let approval_state = clean_field("approval_state", &input.approval_state, 64)?;
        if !input.confidence.is_finite() || !(0.0..=1.0).contains(&input.confidence) {
            return Err(UtError::Usage(
                "TKG edge confidence must lie between 0.0 and 1.0.".into(),
            ));
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let tx_now = next_tx_ms(&tx)?;
        let valid_from = input.valid_from.unwrap_or(tx_now);

        let existing_entity: Option<String> = tx
            .query_row(
                "SELECT entity_id FROM tkg_entities WHERE scope = ?1 AND canonical_name = ?2 COLLATE NOCASE LIMIT 1",
                params![scope, subject_name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| UtError::Storage(e.to_string()))?;

        let subject_id = match existing_entity {
            Some(id) => id,
            None => {
                let id = format!("ent-{}", JobId::new());
                tx.execute(
                    "INSERT INTO tkg_entities (entity_id, scope, entity_type, canonical_name, aliases_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, '[]', ?5)",
                    params![id, scope, entity_type, subject_name, tx_now],
                )
                .map_err(|e| UtError::Storage(e.to_string()))?;
                id
            }
        };

        let edge_id = format!("edge-{}", JobId::new());
        if input.supersede_existing {
            tx.execute(
                "UPDATE tkg_edges
                 SET tx_to = ?1,
                     valid_to = COALESCE(valid_to, ?2),
                     superseded_by = ?3
                 WHERE scope = ?4
                   AND subject_id = ?5
                   AND predicate = ?6 COLLATE NOCASE
                   AND tx_to IS NULL",
                params![tx_now, valid_from, edge_id, scope, subject_id, predicate],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        }

        tx.execute(
            "INSERT INTO tkg_edges (
                edge_id, scope, subject_id, subject_name, predicate, object_text,
                valid_from, valid_to, tx_from, tx_to, superseded_by,
                provenance, approval_state, confidence
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, NULL, NULL, ?9, ?10, ?11)",
            params![
                edge_id,
                scope,
                subject_id,
                subject_name,
                predicate,
                object_text,
                valid_from,
                tx_now,
                provenance,
                approval_state,
                input.confidence,
            ],
        )
        .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;

        Ok(TkgEdge {
            edge_id,
            scope,
            subject_id,
            subject_name,
            predicate,
            object_text,
            valid_from,
            valid_to: None,
            tx_from: tx_now,
            tx_to: None,
            superseded_by: None,
            provenance,
            approval_state,
            confidence: input.confidence,
        })
    }

    /// Soft-retract an active TKG edge while preserving its immutable audit record.
    pub fn retract_tkg_edge(&mut self, edge_id: &str) -> UtResult<bool> {
        let id = clean_field("edge_id", edge_id, 128)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let tx_now = next_tx_ms(&tx)?;
        let changed = tx
            .execute(
                "UPDATE tkg_edges
                 SET tx_to = ?1,
                     valid_to = COALESCE(valid_to, ?1)
                 WHERE edge_id = ?2 AND tx_to IS NULL",
                params![tx_now, id],
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        tx.commit().map_err(|e| UtError::Storage(e.to_string()))?;
        Ok(changed > 0)
    }

    /// Query active (or bitemporally sliced) TKG edges strictly inside `scope`.
    /// Temporal + scope filtering runs BEFORE token relevance ranking.
    pub fn query_tkg_active(
        &self,
        scope: &str,
        query: &str,
        as_of_valid: Option<i64>,
        as_of_tx: Option<i64>,
        limit: usize,
    ) -> UtResult<Vec<TkgEdge>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT e.edge_id, e.scope, e.subject_id, e.subject_name, e.predicate,
                        e.object_text, e.valid_from, e.valid_to, e.tx_from, e.tx_to,
                        e.superseded_by, e.provenance, e.approval_state, e.confidence,
                        ent.aliases_json
                 FROM tkg_edges e
                 JOIN tkg_entities ent ON ent.entity_id = e.subject_id
                 WHERE e.scope = ?1
                   AND ((?2 IS NULL AND e.valid_to IS NULL)
                        OR (?2 IS NOT NULL AND e.valid_from <= ?2 AND (e.valid_to IS NULL OR e.valid_to > ?2)))
                   AND ((?3 IS NULL AND e.tx_to IS NULL)
                        OR (?3 IS NOT NULL AND e.tx_from <= ?3 AND (e.tx_to IS NULL OR e.tx_to > ?3)))
                 ORDER BY e.tx_from DESC",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![scope, as_of_valid, as_of_tx], |r| {
                Ok((read_edge_row(r)?, r.get::<_, String>(14)?))
            })
            .map_err(|e| UtError::Storage(e.to_string()))?;
        rank_tkg_rows(rows, query, limit)
    }

    /// Return the full bitemporal timeline (active, superseded, and retracted) for a subject in `scope`.
    pub fn tkg_history(&self, scope: &str, subject_name: &str) -> UtResult<Vec<TkgEdge>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT edge_id, scope, subject_id, subject_name, predicate, object_text,
                        valid_from, valid_to, tx_from, tx_to, superseded_by,
                        provenance, approval_state, confidence
                 FROM tkg_edges
                 WHERE scope = ?1 AND subject_name = ?2 COLLATE NOCASE
                 ORDER BY tx_from ASC",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map(params![scope, subject_name.trim()], read_edge_row)
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| UtError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    /// List scopes that currently have active (`tx_to IS NULL`) TKG edges.
    pub fn list_tkg_scopes(&self) -> UtResult<Vec<(String, usize)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT scope, COUNT(*) FROM tkg_edges
                 WHERE tx_to IS NULL
                 GROUP BY scope
                 ORDER BY scope ASC",
            )
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| UtError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let (scope, count) = row.map_err(|e| UtError::Storage(e.to_string()))?;
            out.push((scope, count.max(0) as usize));
        }
        Ok(out)
    }
}

fn rank_tkg_rows<I>(rows: I, query: &str, limit: usize) -> UtResult<Vec<TkgEdge>>
where
    I: Iterator<Item = rusqlite::Result<(TkgEdge, String)>>,
{
    let q_tokens: BTreeSet<String> = tokenize_query(query).into_iter().collect();
    let mut candidates = Vec::new();
    for item in rows {
        let (edge, aliases_json) = item.map_err(|e| UtError::Storage(e.to_string()))?;
        if q_tokens.is_empty() {
            candidates.push((0usize, edge));
            continue;
        }
        let aliases: Vec<String> = serde_json::from_str(&aliases_json).unwrap_or_default();
        let hay_tokens: BTreeSet<String> = tokenize_query(&edge.subject_name)
            .into_iter()
            .chain(tokenize_query(&edge.predicate))
            .chain(tokenize_query(&edge.object_text))
            .chain(aliases.iter().flat_map(|a| tokenize_query(a)))
            .collect();
        let mut hits = 0usize;
        for qt in &q_tokens {
            if hay_tokens.contains(qt)
                || hay_tokens
                    .iter()
                    .any(|ht| ht.contains(qt.as_str()) || qt.contains(ht.as_str()))
            {
                hits += 1;
            }
        }
        if hits > 0 {
            candidates.push((hits, edge));
        }
    }
    if !q_tokens.is_empty() {
        candidates.sort_by(|(ha, ea), (hb, eb)| {
            hb.cmp(ha)
                .then_with(|| eb.confidence.total_cmp(&ea.confidence))
                .then_with(|| eb.tx_from.cmp(&ea.tx_from))
        });
    }
    Ok(candidates.into_iter().take(limit).map(|(_, e)| e).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assertion(
        scope: &str,
        subject: &str,
        predicate: &str,
        object: &str,
        valid_from: Option<i64>,
    ) -> TkgAssertion {
        TkgAssertion {
            scope: scope.into(),
            entity_type: "term".into(),
            subject_name: subject.into(),
            predicate: predicate.into(),
            object_text: object.into(),
            valid_from,
            provenance: "user_approved".into(),
            approval_state: "approved".into(),
            confidence: 0.95,
            supersede_existing: true,
        }
    }

    #[test]
    fn bitemporal_supersession_time_travel_and_retraction_preserve_history() {
        let mut store = UtStore::open_in_memory().expect("db");
        let e1 = store
            .assert_tkg_edge(&assertion(
                "project:rail",
                "Platform",
                "preferred_de",
                "Plattform",
                Some(1_000),
            ))
            .expect("e1");
        let e2 = store
            .assert_tkg_edge(&assertion(
                "project:rail",
                "Platform",
                "preferred_de",
                "Gleis",
                Some(2_000),
            ))
            .expect("e2");
        assert!(e2.tx_from > e1.tx_from);

        // Current active frontier returns only Gleis.
        let now = store
            .query_tkg_active("project:rail", "Platform", None, None, 10)
            .expect("now");
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].object_text, "Gleis");

        // Bitemporal time-travel back to valid_time=1500, tx_time=e1.tx_from recovers Plattform.
        let past = store
            .query_tkg_active(
                "project:rail",
                "Platform",
                Some(1_500),
                Some(e1.tx_from),
                10,
            )
            .expect("past");
        assert_eq!(past.len(), 1);
        assert_eq!(past[0].object_text, "Plattform");

        // Timeline preserves both edges with superseded_by linkage.
        let hist = store.tkg_history("project:rail", "platform").expect("hist");
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].superseded_by.as_deref(), Some(e2.edge_id.as_str()));
        assert_eq!(hist[0].valid_to, Some(2_000));
        assert_eq!(hist[1].tx_to, None);

        // Retracting leaves zero active rows but preserves audit trail.
        assert!(store.retract_tkg_edge(&e2.edge_id).expect("retract"));
        assert!(!store.retract_tkg_edge(&e2.edge_id).expect("double retract"));
        assert!(
            store
                .query_tkg_active("project:rail", "Platform", None, None, 10)
                .expect("after retract")
                .is_empty()
        );
        assert_eq!(
            store
                .tkg_history("project:rail", "Platform")
                .expect("hist2")
                .len(),
            2
        );
    }

    #[test]
    fn strict_scope_isolation_prevents_cross_project_and_comedy_bleed() {
        let mut store = UtStore::open_in_memory().expect("db");
        store
            .assert_tkg_edge(&assertion(
                "project:alpha",
                "CANARY_ALPHA",
                "note",
                "Secret client term",
                None,
            ))
            .expect("alpha");
        store
            .assert_tkg_edge(&assertion(
                "comedy:tokyo",
                "boke",
                "cadence",
                "Fast manzai setup with pause before punchline",
                None,
            ))
            .expect("tokyo");

        assert_eq!(
            store
                .query_tkg_active("project:alpha", "CANARY", None, None, 10)
                .expect("alpha q")
                .len(),
            1
        );
        assert!(
            store
                .query_tkg_active("project:beta", "CANARY", None, None, 10)
                .expect("beta q")
                .is_empty()
        );
        assert!(
            store
                .query_tkg_active("comedy:berlin", "", None, None, 10)
                .expect("berlin")
                .is_empty()
        );
        assert_eq!(
            store.list_tkg_scopes().expect("scopes"),
            vec![("comedy:tokyo".into(), 1), ("project:alpha".into(), 1)]
        );
    }

    #[test]
    fn companion_profile_persists_validates_and_purges_project_tkg() {
        let mut store = UtStore::open_in_memory().expect("db");
        assert_eq!(
            store.load_companion_profile().expect("default"),
            CompanionProfile::default()
        );
        let mut profile = CompanionProfile {
            display_name: "Kana".into(),
            avatar_style: AvatarStyle::Jade,
            avatar_image_path: None,
            reduced_motion: true,
            privacy_mode: PrivacyMode::Ephemeral,
            online_tier: OnlineTier::Ask,
            allowlist: vec!["HTTPS://EN.WIKTIONARY.ORG/wiki/test".into()],
        };
        store.save_companion_profile(&profile).expect("save");
        let loaded = store.load_companion_profile().expect("load");
        assert_eq!(loaded.display_name, "Kana");
        assert_eq!(loaded.avatar_style, AvatarStyle::Jade);
        assert_eq!(loaded.privacy_mode, PrivacyMode::Ephemeral);
        assert_eq!(loaded.allowlist, vec!["en.wiktionary.org"]);

        profile.allowlist = vec!["http://localhost:8080".into()];
        assert!(store.save_companion_profile(&profile).is_err());

        // Project purge deletes project:<id> TKG facts too.
        let style = ut_core::StyleProfile::default_for("de");
        store
            .ensure_project("p1", "P1", "en", "de", &style)
            .expect("proj");
        store
            .assert_tkg_edge(&assertion("project:p1", "Gate", "note", "Steig", None))
            .expect("edge");
        store.purge_project("p1").expect("purge");
        assert!(
            store
                .query_tkg_active("project:p1", "", None, None, 10)
                .expect("after purge")
                .is_empty()
        );
    }
}

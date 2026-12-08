use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryClass {
    Stable,
    Project,
    Episodic,
    Task,
    Procedural,
    Ambient,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeMaturity {
    Transient,
    Hypothesis,
    UserStated,
    Verified,
    Durable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySensitivity {
    Public,
    Internal,
    Private,
    Secret,
    Credential,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRetention {
    Ephemeral,
    Session,
    ProjectLifetime,
    Indefinite,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryRecord {
    pub id: String,
    pub class: MemoryClass,
    pub content: String,
    pub source_reference: String,
    pub recorded_at_unix_ms: u64,
    pub workspace_id: Option<String>,
    pub confidence_milli: u16,
    pub maturity: KnowledgeMaturity,
    pub retention: MemoryRetention,
    pub sensitivity: MemorySensitivity,
    pub verification_reference: Option<String>,
    pub superseded_by: Option<String>,
}

impl MemoryRecord {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.id)?;
        if self.content.trim().is_empty() || self.content.len() > 32_000 {
            return Err("Memory content must be 1-32000 characters".into());
        }
        if self.source_reference.trim().is_empty() || self.confidence_milli > 1_000 {
            return Err("Memory requires a source and confidence from 0-1000".into());
        }
        if self.sensitivity == MemorySensitivity::Credential {
            return Err("Raw credentials must never enter memory".into());
        }
        if matches!(
            self.maturity,
            KnowledgeMaturity::Verified | KnowledgeMaturity::Durable
        ) && self.verification_reference.is_none()
            && self.maturity != KnowledgeMaturity::Durable
        {
            return Err("Verified memory requires a verification reference".into());
        }
        if self.class == MemoryClass::Ambient
            && !matches!(
                self.retention,
                MemoryRetention::Ephemeral | MemoryRetention::Session
            )
        {
            return Err("Ambient memory cannot receive durable retention".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    Unresolved,
    OldClaimRetained,
    NewClaimAccepted,
    BothContextual,
    Superseded,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryConflict {
    pub id: String,
    pub old_memory_id: String,
    pub new_memory_id: String,
    pub old_source: String,
    pub new_source: String,
    pub old_confidence_milli: u16,
    pub new_confidence_milli: u16,
    pub resolution: ConflictResolution,
    pub resolution_evidence: Option<String>,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeWriteProposal {
    pub id: String,
    pub memory_id: String,
    pub target_note_path: String,
    pub proposed_content: String,
    pub approved_at_unix_ms: Option<u64>,
    pub applied_digest: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryRepository {
    #[serde(default)]
    pub records: BTreeMap<String, MemoryRecord>,
    #[serde(default)]
    pub conflicts: BTreeMap<String, MemoryConflict>,
    #[serde(default)]
    pub write_proposals: BTreeMap<String, KnowledgeWriteProposal>,
    pub updated_at_unix_ms: u64,
}

impl MemoryRepository {
    pub fn add(&mut self, record: MemoryRecord) -> Result<(), String> {
        record.validate()?;
        if self.records.insert(record.id.clone(), record).is_some() {
            return Err("Memory record already exists".into());
        }
        Ok(())
    }

    pub fn record_conflict(
        &mut self,
        id: String,
        old_memory_id: String,
        new_memory_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        validate_id(&id)?;
        let old = self
            .records
            .get(&old_memory_id)
            .ok_or_else(|| "Old memory does not exist".to_string())?;
        let new = self
            .records
            .get(&new_memory_id)
            .ok_or_else(|| "New memory does not exist".to_string())?;
        self.conflicts.insert(
            id.clone(),
            MemoryConflict {
                id,
                old_memory_id,
                new_memory_id,
                old_source: old.source_reference.clone(),
                new_source: new.source_reference.clone(),
                old_confidence_milli: old.confidence_milli,
                new_confidence_milli: new.confidence_milli,
                resolution: ConflictResolution::Unresolved,
                resolution_evidence: None,
                recorded_at_unix_ms: now_unix_ms,
            },
        );
        Ok(())
    }

    pub fn propose_writeback(
        &mut self,
        id: String,
        memory_id: &str,
        target_note_path: String,
        proposed_content: String,
    ) -> Result<(), String> {
        validate_id(&id)?;
        let memory = self
            .records
            .get(memory_id)
            .ok_or_else(|| "Writeback memory does not exist".to_string())?;
        if matches!(
            memory.maturity,
            KnowledgeMaturity::Transient | KnowledgeMaturity::Hypothesis
        ) {
            return Err(
                "Transient or hypothetical knowledge cannot be proposed for writeback".into(),
            );
        }
        if memory.sensitivity >= MemorySensitivity::Secret {
            return Err("Secret or credential material cannot be written to Obsidian".into());
        }
        if target_note_path.trim().is_empty() || proposed_content.trim().is_empty() {
            return Err("Writeback proposal requires a target and content".into());
        }
        self.write_proposals.insert(
            id.clone(),
            KnowledgeWriteProposal {
                id,
                memory_id: memory_id.into(),
                target_note_path,
                proposed_content,
                approved_at_unix_ms: None,
                applied_digest: None,
            },
        );
        Ok(())
    }

    pub fn approve_writeback(&mut self, id: &str, now_unix_ms: u64) -> Result<(), String> {
        let proposal = self
            .write_proposals
            .get_mut(id)
            .ok_or_else(|| "Unknown knowledge writeback proposal".to_string())?;
        let memory = self
            .records
            .get(&proposal.memory_id)
            .expect("proposal memory exists");
        if !matches!(
            memory.maturity,
            KnowledgeMaturity::UserStated
                | KnowledgeMaturity::Verified
                | KnowledgeMaturity::Durable
        ) {
            return Err("Knowledge maturity is not eligible for durable writeback".into());
        }
        proposal.approved_at_unix_ms = Some(now_unix_ms);
        proposal.applied_digest = Some(digest(proposal.proposed_content.as_bytes()));
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        for record in self.records.values() {
            record.validate()?;
        }
        for conflict in self.conflicts.values() {
            if !self.records.contains_key(&conflict.old_memory_id)
                || !self.records.contains_key(&conflict.new_memory_id)
            {
                return Err("Memory conflict has a broken reference".into());
            }
        }
        for proposal in self.write_proposals.values() {
            if !self.records.contains_key(&proposal.memory_id) {
                return Err("Memory writeback has a broken reference".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObsidianChunk {
    pub id: String,
    pub heading_path: Vec<String>,
    pub text: String,
    pub ordinal: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObsidianNote {
    pub path: String,
    pub content_digest: String,
    pub title: String,
    #[serde(default)]
    pub frontmatter: BTreeMap<String, String>,
    #[serde(default)]
    pub headings: Vec<String>,
    #[serde(default)]
    pub outbound_links: BTreeSet<String>,
    #[serde(default)]
    pub backlinks: BTreeSet<String>,
    #[serde(default)]
    pub tags: BTreeSet<String>,
    #[serde(default)]
    pub project_references: BTreeSet<String>,
    #[serde(default)]
    pub dates: BTreeSet<String>,
    #[serde(default)]
    pub chunks: Vec<ObsidianChunk>,
    pub modified_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VaultEvent {
    Appeared {
        path: String,
        markdown: String,
        modified_at_unix_ms: u64,
    },
    Changed {
        path: String,
        markdown: String,
        modified_at_unix_ms: u64,
    },
    Moved {
        old_path: String,
        new_path: String,
        markdown: String,
        modified_at_unix_ms: u64,
    },
    Deleted {
        path: String,
        observed_at_unix_ms: u64,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObsidianIndex {
    #[serde(default)]
    pub notes: BTreeMap<String, ObsidianNote>,
    pub revision: u64,
    pub updated_at_unix_ms: u64,
}

impl ObsidianIndex {
    pub fn apply(&mut self, event: VaultEvent) -> Result<(), String> {
        match event {
            VaultEvent::Appeared {
                path,
                markdown,
                modified_at_unix_ms,
            }
            | VaultEvent::Changed {
                path,
                markdown,
                modified_at_unix_ms,
            } => {
                validate_note_path(&path)?;
                let note = parse_note(path.clone(), &markdown, modified_at_unix_ms)?;
                self.notes.insert(path, note);
                self.updated_at_unix_ms = self.updated_at_unix_ms.max(modified_at_unix_ms);
            }
            VaultEvent::Moved {
                old_path,
                new_path,
                markdown,
                modified_at_unix_ms,
            } => {
                validate_note_path(&old_path)?;
                validate_note_path(&new_path)?;
                self.notes.remove(&old_path);
                let note = parse_note(new_path.clone(), &markdown, modified_at_unix_ms)?;
                self.notes.insert(new_path, note);
                self.updated_at_unix_ms = self.updated_at_unix_ms.max(modified_at_unix_ms);
            }
            VaultEvent::Deleted {
                path,
                observed_at_unix_ms,
            } => {
                validate_note_path(&path)?;
                self.notes.remove(&path);
                self.updated_at_unix_ms = self.updated_at_unix_ms.max(observed_at_unix_ms);
            }
        }
        self.revision = self.revision.saturating_add(1);
        self.rebuild_backlinks();
        Ok(())
    }

    pub fn retrieve(
        &self,
        workspace: Option<&str>,
        objective: &str,
        limit: usize,
    ) -> Vec<ObsidianChunk> {
        let terms: BTreeSet<String> = objective
            .to_lowercase()
            .split(|character: char| !character.is_alphanumeric())
            .filter(|term| term.len() >= 3)
            .map(str::to_string)
            .collect();
        let mut ranked: Vec<(u64, &ObsidianChunk)> = self
            .notes
            .values()
            .filter(|note| {
                workspace.is_none_or(|workspace| {
                    note.project_references
                        .iter()
                        .any(|project| project.eq_ignore_ascii_case(workspace))
                        || note.path.to_lowercase().contains(&workspace.to_lowercase())
                })
            })
            .flat_map(|note| note.chunks.iter().map(move |chunk| (note, chunk)))
            .map(|(note, chunk)| {
                let haystack = format!(
                    "{} {} {}",
                    note.title,
                    chunk.heading_path.join(" "),
                    chunk.text
                )
                .to_lowercase();
                let relevance = terms
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count() as u64;
                let authority =
                    note.frontmatter
                        .get("authority")
                        .map_or(0, |value| match value.as_str() {
                            "verified" => 3,
                            "user_stated" => 2,
                            _ => 0,
                        });
                (
                    relevance * 1_000_000 + authority * 100_000 + note.modified_at_unix_ms,
                    chunk,
                )
            })
            .filter(|(score, _)| *score > 0)
            .collect();
        ranked.sort_by_key(|(score, chunk)| (Reverse(*score), chunk.id.clone()));
        ranked
            .into_iter()
            .take(limit)
            .map(|(_, chunk)| chunk.clone())
            .collect()
    }

    fn rebuild_backlinks(&mut self) {
        for note in self.notes.values_mut() {
            note.backlinks.clear();
        }
        let titles: BTreeMap<String, String> = self
            .notes
            .iter()
            .map(|(path, note)| (note.title.to_lowercase(), path.clone()))
            .collect();
        let links: Vec<(String, Vec<String>)> = self
            .notes
            .iter()
            .map(|(path, note)| (path.clone(), note.outbound_links.iter().cloned().collect()))
            .collect();
        for (source, outbound) in links {
            for link in outbound {
                if let Some(target) = titles.get(&link.to_lowercase())
                    && let Some(note) = self.notes.get_mut(target)
                {
                    note.backlinks.insert(source.clone());
                }
            }
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        for (path, note) in &self.notes {
            if path != &note.path {
                return Err("Obsidian note key does not match path".into());
            }
            validate_note_path(path)?;
        }
        Ok(())
    }
}

fn parse_note(
    path: String,
    markdown: &str,
    modified_at_unix_ms: u64,
) -> Result<ObsidianNote, String> {
    if markdown.len() > 4_000_000 {
        return Err("Obsidian note exceeds the index size limit".into());
    }
    let mut frontmatter = BTreeMap::new();
    let mut headings = Vec::new();
    let mut heading_path = Vec::new();
    let mut outbound_links = BTreeSet::new();
    let mut tags = BTreeSet::new();
    let mut dates = BTreeSet::new();
    let mut chunks = Vec::new();
    let lines: Vec<&str> = markdown.lines().collect();
    let mut cursor = 0;
    if lines.first().is_some_and(|line| line.trim() == "---") {
        cursor = 1;
        while cursor < lines.len() && lines[cursor].trim() != "---" {
            if let Some((key, value)) = lines[cursor].split_once(':') {
                frontmatter.insert(
                    key.trim().to_string(),
                    value.trim().trim_matches('"').to_string(),
                );
            }
            cursor += 1;
        }
        cursor = cursor.saturating_add(1);
    }
    let mut body = Vec::new();
    let flush = |chunks: &mut Vec<ObsidianChunk>, body: &mut Vec<&str>, heading_path: &[String]| {
        let text = body.join("\n").trim().to_string();
        if !text.is_empty() {
            let ordinal = chunks.len() as u32;
            chunks.push(ObsidianChunk {
                id: format!("chunk:{:x}:{}", Sha256::digest(path.as_bytes()), ordinal),
                heading_path: heading_path.to_vec(),
                text,
                ordinal,
            });
        }
        body.clear();
    };
    for line in lines.into_iter().skip(cursor) {
        if let Some(raw) = line.strip_prefix('#') {
            flush(&mut chunks, &mut body, &heading_path);
            let level = 1 + raw.bytes().take_while(|byte| *byte == b'#').count();
            let heading = raw.trim_start_matches('#').trim().to_string();
            if !heading.is_empty() {
                heading_path.truncate(level.saturating_sub(1));
                heading_path.push(heading.clone());
                headings.push(heading);
            }
        } else {
            body.push(line);
        }
        for link in extract_between(line, "[[", "]]") {
            outbound_links.insert(link.split('|').next().unwrap_or(&link).trim().to_string());
        }
        for word in line.split_whitespace() {
            let clean = word.trim_matches(|character: char| {
                !character.is_alphanumeric()
                    && character != '#'
                    && character != '-'
                    && character != '_'
            });
            if clean.starts_with('#') && clean.len() > 1 {
                tags.insert(clean[1..].to_string());
            }
            if clean.len() == 10
                && clean.as_bytes().get(4) == Some(&b'-')
                && clean.as_bytes().get(7) == Some(&b'-')
                && clean.chars().filter(char::is_ascii_digit).count() == 8
            {
                dates.insert(clean.to_string());
            }
        }
    }
    flush(&mut chunks, &mut body, &heading_path);
    let title = frontmatter
        .get("title")
        .cloned()
        .or_else(|| headings.first().cloned())
        .unwrap_or_else(|| {
            path.rsplit('/')
                .next()
                .unwrap_or(&path)
                .trim_end_matches(".md")
                .to_string()
        });
    let project_references = frontmatter
        .get("project")
        .into_iter()
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    Ok(ObsidianNote {
        path,
        content_digest: digest(markdown.as_bytes()),
        title,
        frontmatter,
        headings,
        outbound_links,
        backlinks: BTreeSet::new(),
        tags,
        project_references,
        dates,
        chunks,
        modified_at_unix_ms,
    })
}

fn extract_between(value: &str, start: &str, end: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = value;
    while let Some(begin) = rest.find(start) {
        let after = &rest[begin + start.len()..];
        let Some(finish) = after.find(end) else { break };
        values.push(after[..finish].to_string());
        rest = &after[finish + end.len()..];
    }
    values
}

fn validate_note_path(path: &str) -> Result<(), String> {
    let candidate = Path::new(path);
    if path.trim().is_empty()
        || path.len() > 1_024
        || !path.ends_with(".md")
        || path.contains('\0')
        || path.contains('\\')
        || candidate.is_absolute()
        || candidate
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("Obsidian note path must name a markdown file".into());
    }
    Ok(())
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Memory id must be a 1-180 character identifier".into());
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(id: &str, maturity: KnowledgeMaturity) -> MemoryRecord {
        MemoryRecord {
            id: id.into(),
            class: MemoryClass::Project,
            content: format!("memory {id}"),
            source_reference: "source".into(),
            recorded_at_unix_ms: 1,
            workspace_id: Some("Meridian".into()),
            confidence_milli: 700,
            maturity,
            retention: MemoryRetention::ProjectLifetime,
            sensitivity: MemorySensitivity::Internal,
            verification_reference: (maturity == KnowledgeMaturity::Verified)
                .then(|| "verify-1".into()),
            superseded_by: None,
        }
    }

    #[test]
    fn vault_events_update_only_affected_note_and_rebuild_backlinks() {
        let mut index = ObsidianIndex::default();
        index.apply(VaultEvent::Appeared {
            path: "Projects/Meridian.md".into(),
            markdown: "---\nproject: Meridian\nauthority: verified\n---\n# Meridian\nSee [[Decision]]. #commerce".into(),
            modified_at_unix_ms: 1,
        }).unwrap();
        index
            .apply(VaultEvent::Appeared {
                path: "Projects/Decision.md".into(),
                markdown: "# Decision\nRefunds were subtracted twice on 2026-08-14.".into(),
                modified_at_unix_ms: 2,
            })
            .unwrap();
        assert!(
            index.notes["Projects/Decision.md"]
                .backlinks
                .contains("Projects/Meridian.md")
        );
        let revision = index.revision;
        index
            .apply(VaultEvent::Moved {
                old_path: "Projects/Decision.md".into(),
                new_path: "Projects/Verified Decision.md".into(),
                markdown: "# Decision\nVerified.".into(),
                modified_at_unix_ms: 3,
            })
            .unwrap();
        assert_eq!(index.revision, revision + 1);
        assert!(!index.notes.contains_key("Projects/Decision.md"));
        assert!(index.notes.contains_key("Projects/Verified Decision.md"));
    }

    #[test]
    fn retrieval_is_bounded_and_workspace_scoped() {
        let mut index = ObsidianIndex::default();
        index.apply(VaultEvent::Appeared {
            path: "Meridian/profit.md".into(),
            markdown: "---\nproject: Meridian\nauthority: verified\n---\n# Profit\nRefund calculation evidence.".into(),
            modified_at_unix_ms: 2,
        }).unwrap();
        index
            .apply(VaultEvent::Appeared {
                path: "RankForge/video.md".into(),
                markdown: "---\nproject: RankForge\n---\n# Video\nRetention.".into(),
                modified_at_unix_ms: 3,
            })
            .unwrap();
        let result = index.retrieve(Some("Meridian"), "profit calculation", 1);
        assert_eq!(result.len(), 1);
        assert!(result[0].text.contains("Refund"));
    }

    #[test]
    fn conflicts_are_preserved_and_hypotheses_cannot_write_back() {
        let mut repository = MemoryRepository::default();
        repository
            .add(memory("old", KnowledgeMaturity::UserStated))
            .unwrap();
        repository
            .add(memory("new", KnowledgeMaturity::Hypothesis))
            .unwrap();
        repository
            .record_conflict("conflict-1".into(), "old".into(), "new".into(), 2)
            .unwrap();
        assert_eq!(
            repository.conflicts["conflict-1"].resolution,
            ConflictResolution::Unresolved
        );
        assert!(
            repository
                .propose_writeback(
                    "proposal-1".into(),
                    "new",
                    "Projects/Meridian.md".into(),
                    "This might be true".into(),
                )
                .is_err()
        );
    }
}

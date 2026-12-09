use std::collections::{BTreeSet, HashMap};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

const DIMENSIONS: usize = 256;
const MAX_TEXTS: usize = 2048;
const MIN_COSINE: f64 = 0.93;
const MIN_CLAUSE_COSINE: f64 = 0.91;
const MIN_FOCUSED_ACTION_COSINE: f64 = 0.90;

type Vector = [f32; DIMENSIONS];
type EncodedClauses = (Vec<f32>, Vec<f32>, Option<Vec<f32>>);
type EncodedEmbedding = (Vec<f32>, Option<EncodedClauses>);

#[derive(Debug)]
struct ClauseEmbeddings {
    condition: Vector,
    action: Vector,
    focused_action: Option<Vector>,
}

#[derive(Debug)]
pub struct RuriEmbedding {
    full: Vector,
    clauses: Option<ClauseEmbeddings>,
}

/// Embeddings for differing Japanese text in one file comparison.
#[derive(Debug, Default)]
pub struct Ruri30m {
    embeddings: HashMap<String, RuriEmbedding>,
}

impl Ruri30m {
    /// Embed eligible texts unique to either side, using a local Python process.
    pub fn load(
        old: impl IntoIterator<Item = String>,
        new: impl IntoIterator<Item = String>,
    ) -> Result<Self> {
        let old: BTreeSet<_> = old.into_iter().filter(|text| eligible(text)).collect();
        let new: BTreeSet<_> = new.into_iter().filter(|text| eligible(text)).collect();
        let old_only = old.difference(&new);
        let new_only = new.difference(&old);
        if old_only.clone().next().is_none() || new_only.clone().next().is_none() {
            return Ok(Self::default());
        }
        let texts: Vec<_> = old_only.chain(new_only).take(MAX_TEXTS + 1).collect();
        ensure!(
            texts.len() <= MAX_TEXTS,
            "ruri-30m supports at most {MAX_TEXTS} distinct changed texts per comparison"
        );

        let python = std::env::var_os("JADE_RURI_PYTHON").unwrap_or_else(|| "python3".into());
        let mut child = Command::new(python)
            .arg("-c")
            .arg(include_str!("ruri.py"))
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("TOKENIZERS_PARALLELISM", "false")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("could not start ruri-30m Python; check JADE_RURI_PYTHON")?;
        let input = serde_json::to_writer(child.stdin.take().expect("piped stdin"), &texts);
        let output = child
            .wait_with_output()
            .context("could not wait for ruri-30m Python")?;
        ensure!(
            output.status.success(),
            "ruri-30m Python failed ({}); check the model cache and Python dependencies",
            output.status
        );
        input.context("could not send text to ruri-30m Python")?;
        let vectors: Vec<EncodedEmbedding> =
            serde_json::from_slice(&output.stdout).context("invalid ruri-30m embeddings")?;
        ensure!(
            texts.len() == vectors.len(),
            "wrong number of ruri-30m embeddings"
        );
        let embeddings = texts
            .into_iter()
            .zip(vectors)
            .map(|(text, (full, clauses))| {
                let full = validate_vector(full)?;
                let clauses = clauses
                    .map(|(condition, action, focused_action)| -> Result<_> {
                        Ok(ClauseEmbeddings {
                            condition: validate_vector(condition)?,
                            action: validate_vector(action)?,
                            focused_action: focused_action.map(validate_vector).transpose()?,
                        })
                    })
                    .transpose()?;
                Ok((text.clone(), RuriEmbedding { full, clauses }))
            })
            .collect::<Result<_>>()?;
        Ok(Self { embeddings })
    }

    pub fn is_empty(&self) -> bool {
        self.embeddings.is_empty()
    }

    pub fn get(&self, text: &str) -> Option<&RuriEmbedding> {
        self.embeddings.get(text)
    }

    pub fn score(&self, old: &str, new: &str) -> f64 {
        ruri_score(self.get(old), self.get(new))
    }
}

/// A conservative score on the alignment scale. Exact and strong lexical
/// matches retain priority over embedding-only pairs.
pub fn ruri_score(old: Option<&RuriEmbedding>, new: Option<&RuriEmbedding>) -> f64 {
    let (Some(old), Some(new)) = (old, new) else {
        return 0.0;
    };
    let full = cosine(&old.full, &new.full);
    if full < MIN_CLAUSE_COSINE {
        return 0.0;
    }
    let clause_score = match (&old.clauses, &new.clauses) {
        (Some(old), Some(new)) => {
            let score =
                (cosine(&old.condition, &new.condition) + cosine(&old.action, &new.action)) / 2.0;
            if score < MIN_CLAUSE_COSINE {
                return 0.0;
            }
            if let (Some(old), Some(new)) = (&old.focused_action, &new.focused_action)
                && cosine(old, new) < MIN_FOCUSED_ACTION_COSINE
            {
                return 0.0;
            }
            score
        }
        (Some(old), None) => cosine(&old.action, &new.full),
        (None, Some(new)) => cosine(&old.full, &new.action),
        (None, None) => 0.0,
    };
    if full < MIN_COSINE && clause_score < MIN_CLAUSE_COSINE {
        return 0.0;
    }
    0.45 + 0.13 * ((full - MIN_COSINE) / (1.0 - MIN_COSINE)).clamp(0.0, 1.0)
}

fn validate_vector(vector: Vec<f32>) -> Result<Vector> {
    let norm: f32 = vector.iter().map(|value| value * value).sum();
    ensure!(
        (0.99..=1.01).contains(&norm),
        "invalid ruri-30m embedding norm"
    );
    vector
        .try_into()
        .map_err(|_: Vec<f32>| anyhow::anyhow!("wrong ruri-30m embedding dimension"))
}

fn cosine(old: &Vector, new: &Vector) -> f64 {
    old.iter().zip(new).map(|(a, b)| f64::from(a * b)).sum()
}

fn eligible(text: &str) -> bool {
    let length = text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .take(385)
        .count();
    (12..=384).contains(&length)
        && text
            .chars()
            .any(|ch| matches!(ch, '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vector_at_cosine(cosine: f32) -> Vector {
        let mut vector = [0.0; DIMENSIONS];
        vector[0] = cosine;
        vector[1] = (1.0 - cosine * cosine).sqrt();
        vector
    }

    fn score_with_clauses(
        full: f32,
        condition: f32,
        action: f32,
        focused_action: Option<f32>,
    ) -> f64 {
        let old = RuriEmbedding {
            full: vector_at_cosine(1.0),
            clauses: Some(ClauseEmbeddings {
                condition: vector_at_cosine(1.0),
                action: vector_at_cosine(1.0),
                focused_action: Some(vector_at_cosine(1.0)),
            }),
        };
        let new = RuriEmbedding {
            full: vector_at_cosine(full),
            clauses: Some(ClauseEmbeddings {
                condition: vector_at_cosine(condition),
                action: vector_at_cosine(action),
                focused_action: focused_action.map(vector_at_cosine),
            }),
        };
        ruri_score(Some(&old), Some(&new))
    }

    #[test]
    fn related_sentences_with_divergent_clauses_get_no_semantic_score() {
        assert_eq!(score_with_clauses(0.95, 0.87, 0.90, None), 0.0);
        assert_eq!(score_with_clauses(0.96, 0.89, 0.92, None), 0.0);
        assert_eq!(score_with_clauses(0.94, 0.95, 0.93, Some(0.888)), 0.0);
        assert_eq!(score_with_clauses(0.916, 0.927, 0.925, Some(0.892)), 0.0);
    }

    #[test]
    fn similar_clauses_can_support_a_rewritten_sentence() {
        assert!(score_with_clauses(0.92, 0.94, 0.92, None) > 0.0);
        assert!(score_with_clauses(0.95, 0.93, 0.908, None) > 0.0);
        assert!(score_with_clauses(0.94, 0.91, 0.93, Some(0.937)) > 0.0);
    }
}

use std::collections::{BTreeSet, HashMap};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

const DIMENSIONS: usize = 256;
const MAX_TEXTS: usize = 2048;
const MIN_COSINE: f64 = 0.93;
const MIN_CLAUSE_COSINE: f64 = 0.91;
const MIN_ACTION_COSINE: f64 = 0.89;
const MIN_REPHRASED_CONDITION_COSINE: f64 = 0.89;
const MIN_CONDITION_COSINE_WITH_SAME_MOVEMENT: f64 = 0.85;
const MIN_ACTION_OBJECT_COSINE: f64 = 0.87;
const MIN_CONDITIONAL_ACTION_OBJECT_COSINE: f64 = 0.89;
const MIN_DISTINCT_PREDICATE_OBJECT_COSINE: f64 = 0.95;
const MIN_CONDITION_PREDICATE_COSINE: f64 = 0.925;
const MIN_FOCUSED_ACTION_COSINE: f64 = 0.90;
const MIN_SHARED_STANDALONE_CONTEXT_VERB_COSINE: f64 = 0.925;
const MIN_CONDITION_COSINE_WITH_CHANGED_VERB: f64 = 0.94;
const MIN_CONDITIONAL_ACTION_VERB_COSINE: f64 = 0.925;
const STRONG_CONDITION_COSINE: f64 = 0.96;
const STRONG_PARAGRAPH_LEXICAL_SCORE: f64 = 0.75;

type Vector = [f32; DIMENSIONS];
type EncodedFocus = (String, Vec<f32>);
type EncodedClauses = (
    Vec<f32>,
    Vec<f32>,
    Option<Vec<f32>>,
    Option<EncodedFocus>,
    String,
);
type EncodedEmbedding = (
    Vec<f32>,
    Option<EncodedClauses>,
    Option<EncodedFocus>,
    Option<String>,
);

#[derive(Debug)]
struct ClauseEmbeddings {
    condition: Vector,
    action: Vector,
    action_object: Option<Vector>,
    condition_predicate: Option<FocusedPhrase>,
    movement: Option<ConditionMovement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConditionMovement {
    Enter,
    Leave,
}

impl ConditionMovement {
    fn from_predicate(condition: &str) -> Option<Self> {
        let suru = condition
            .strip_suffix("する")
            .or_else(|| condition.strip_suffix("した"))
            .unwrap_or("");
        if ["入館", "入室", "入場"]
            .iter()
            .any(|verb| suru.ends_with(verb))
            || ["に入る", "へ入る", "に入った", "へ入った"]
                .iter()
                .any(|verb| condition.ends_with(verb))
        {
            Some(Self::Enter)
        } else if ["退館", "退出", "退室", "退場"]
            .iter()
            .any(|verb| suru.ends_with(verb))
            || ["を出る", "から出る", "を出た", "から出た"]
                .iter()
                .any(|verb| condition.ends_with(verb))
        {
            Some(Self::Leave)
        } else {
            None
        }
    }
}

impl ClauseEmbeddings {
    fn action_similarity(&self, other: &Self) -> f64 {
        cosine(&self.action, &other.action)
    }

    fn shares_condition_prefix_with_distinct_predicate(&self, other: &Self) -> bool {
        matches!(
            (&self.condition_predicate, &other.condition_predicate),
            (Some(old), Some(new)) if old.prefix == new.prefix
                && cosine(&old.phrase, &new.phrase) < MIN_CONDITION_PREDICATE_COSINE
        )
    }

    fn action_object_disagrees(&self, other: &Self, minimum: f64) -> bool {
        matches!(
            (&self.action_object, &other.action_object),
            (Some(old), Some(new)) if cosine(old, new) < minimum
        )
    }
}

#[derive(Debug)]
struct FocusedPhrase {
    prefix: String,
    phrase: Vector,
}

impl FocusedPhrase {
    fn decode(encoded: EncodedFocus) -> Result<Self> {
        let (prefix, phrase) = encoded;
        Ok(Self {
            prefix,
            phrase: validate_vector(phrase)?,
        })
    }

    fn has_multiple_object_markers(&self) -> bool {
        self.prefix.matches('を').nth(1).is_some()
    }

    fn shares_location_after_object(&self, other: &Self) -> bool {
        matches!(
            (self.prefix.split_once('を'), other.prefix.split_once('を')),
            (Some((_, old_location)), Some((_, new_location)))
                if old_location == new_location && old_location.ends_with('で')
        )
    }
}

#[derive(Debug)]
pub struct RuriEmbedding {
    full: Vector,
    clauses: Option<ClauseEmbeddings>,
    focused_action: Option<FocusedPhrase>,
    source_prefix: Option<String>,
}

impl RuriEmbedding {
    fn same_final_verb_with_reworded_prefix(&self, other: &Self) -> bool {
        matches!(
            (&self.focused_action, &other.focused_action),
            (Some(old), Some(new)) if old.phrase == new.phrase && old.prefix != new.prefix
        )
    }

    fn has_same_condition_and_matching_object(&self, other: &Self) -> bool {
        let (Some(old), Some(new)) = (&self.clauses, &other.clauses) else {
            return false;
        };
        if old.condition != new.condition {
            return false;
        }
        let (Some(old_object), Some(new_object)) = (&old.action_object, &new.action_object) else {
            return false;
        };
        old_object == new_object
            || (cosine(old_object, new_object) >= MIN_CLAUSE_COSINE
                && old.action_similarity(new) >= MIN_COSINE
                && matches!(
                    (&self.focused_action, &other.focused_action),
                    (Some(old), Some(new)) if old.shares_location_after_object(new)
                ))
    }

    fn has_strong_multi_object_action_match(&self, other: &Self) -> bool {
        let (Some(old), Some(new)) = (&self.clauses, &other.clauses) else {
            return false;
        };
        [&self.focused_action, &other.focused_action]
            .into_iter()
            .flatten()
            .any(FocusedPhrase::has_multiple_object_markers)
            && cosine(&old.condition, &new.condition) >= MIN_COSINE
            && old.action_similarity(new) >= MIN_COSINE
            && !old.shares_condition_prefix_with_distinct_predicate(new)
    }

    fn focused_action_disagrees(&self, other: &Self) -> bool {
        matches!(
            (&self.focused_action, &other.focused_action),
            (Some(old), Some(new))
                if (self.clauses.is_some() || other.clauses.is_some() || old.prefix != new.prefix)
                    && cosine(&old.phrase, &new.phrase) < MIN_FOCUSED_ACTION_COSINE
        )
    }

    fn standalone_action_conflict(&self, other: &Self) -> bool {
        if self.clauses.is_some() || other.clauses.is_some() {
            return false;
        }
        let (Some(old), Some(new)) = (&self.focused_action, &other.focused_action) else {
            return false;
        };
        if old.phrase == new.phrase {
            return false;
        }
        if old.prefix == new.prefix
            && old.prefix.split_once('を').is_some_and(|(object, role)| {
                !object.is_empty()
                    && role
                        .strip_suffix(['に', 'で', 'へ'])
                        .is_some_and(|argument| !argument.is_empty())
            })
        {
            return cosine(&old.phrase, &new.phrase) < MIN_SHARED_STANDALONE_CONTEXT_VERB_COSINE;
        }
        [
            (old, new, other.source_prefix.as_deref()),
            (new, old, self.source_prefix.as_deref()),
        ]
        .into_iter()
        .any(|(destination, other, source_prefix)| {
            let changes_source_to_destination = source_prefix.is_some_and(|prefix| {
                prefix.match_indices("から").any(|(index, particle)| {
                    let context = &prefix[..index];
                    let remainder = &prefix[index + particle.len()..];
                    !context.is_empty()
                        && destination
                            .prefix
                            .strip_prefix(context)
                            .and_then(|suffix| suffix.strip_prefix(['に', 'へ']))
                            == Some(remainder)
                })
            });
            let changes_destination_to_location = destination
                .prefix
                .strip_suffix(['に', 'へ'])
                .is_some_and(|context| {
                    !context.is_empty() && other.prefix.strip_suffix('で') == Some(context)
                });
            changes_source_to_destination
                || (changes_destination_to_location
                    && cosine(&old.phrase, &new.phrase) < MIN_FOCUSED_ACTION_COSINE)
        })
    }

    fn conditional_conflict(&self, other: &Self) -> bool {
        let (Some(old), Some(new)) = (&self.clauses, &other.clauses) else {
            return false;
        };
        if self.same_final_verb_with_reworded_prefix(other)
            && old
                .movement
                .zip(new.movement)
                .is_some_and(|(old, new)| old != new)
        {
            return true;
        }
        let (Some(old_focus), Some(new_focus)) = (&self.focused_action, &other.focused_action)
        else {
            return false;
        };
        if old.condition == new.condition {
            return old.action_object_disagrees(new, MIN_ACTION_OBJECT_COSINE)
                && cosine(&old_focus.phrase, &new_focus.phrase)
                    < MIN_CONDITIONAL_ACTION_VERB_COSINE
                && old_focus.shares_location_after_object(new_focus);
        }
        let condition = cosine(&old.condition, &new.condition);
        if old_focus.phrase != new_focus.phrase {
            let shares_action_prefix =
                !old_focus.prefix.is_empty() && old_focus.prefix == new_focus.prefix;
            if shares_action_prefix
                && condition < STRONG_CONDITION_COSINE
                && old_focus.has_multiple_object_markers()
            {
                return true;
            }
            let condition_disagrees = condition < MIN_CONDITION_COSINE_WITH_CHANGED_VERB
                && (shares_action_prefix
                    || old.shares_condition_prefix_with_distinct_predicate(new));
            return cosine(&old_focus.phrase, &new_focus.phrase)
                < MIN_CONDITIONAL_ACTION_VERB_COSINE
                && (condition_disagrees
                    || old.action_object_disagrees(new, MIN_CONDITIONAL_ACTION_OBJECT_COSINE));
        }

        let minimum = if condition < STRONG_CONDITION_COSINE
            && old.shares_condition_prefix_with_distinct_predicate(new)
        {
            MIN_DISTINCT_PREDICATE_OBJECT_COSINE
        } else {
            MIN_CONDITIONAL_ACTION_OBJECT_COSINE
        };
        old.action_object_disagrees(new, minimum)
    }

    fn rejects_weak_paragraph_match(&self, other: &Self) -> bool {
        let focused_disagreement = self.focused_action_disagrees(other);
        match (&self.clauses, &other.clauses) {
            (Some(old), Some(new)) if old.condition == new.condition => {
                focused_disagreement && old.action_object_disagrees(new, MIN_ACTION_OBJECT_COSINE)
            }
            (Some(old), Some(new)) => {
                old.action_similarity(new) < MIN_ACTION_COSINE
                    || old.action_object_disagrees(new, MIN_ACTION_OBJECT_COSINE)
                    || (focused_disagreement
                        && cosine(&old.condition, &new.condition) < STRONG_CONDITION_COSINE)
            }
            _ => focused_disagreement,
        }
    }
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
            .map(|(text, (full, clauses, focused_action, source_prefix))| {
                let full = validate_vector(full)?;
                let clauses = clauses
                    .map(
                        |(
                            condition,
                            action,
                            action_object,
                            condition_predicate,
                            condition_text,
                        )|
                         -> Result<_> {
                            Ok(ClauseEmbeddings {
                                condition: validate_vector(condition)?,
                                action: validate_vector(action)?,
                                action_object: action_object.map(validate_vector).transpose()?,
                                condition_predicate: condition_predicate
                                    .map(FocusedPhrase::decode)
                                    .transpose()?,
                                movement: ConditionMovement::from_predicate(&condition_text),
                            })
                        },
                    )
                    .transpose()?;
                let focused_action = focused_action.map(FocusedPhrase::decode).transpose()?;
                Ok((
                    text.clone(),
                    RuriEmbedding {
                        full,
                        clauses,
                        focused_action,
                        source_prefix,
                    },
                ))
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
    if old.conditional_conflict(new) || old.standalone_action_conflict(new) {
        return 0.0;
    }
    semantic_score(old, new)
}

fn semantic_score(old: &RuriEmbedding, new: &RuriEmbedding) -> f64 {
    let full = cosine(&old.full, &new.full);
    if full < MIN_CLAUSE_COSINE {
        return 0.0;
    }
    if old.focused_action_disagrees(new)
        && !(full >= MIN_COSINE
            && (old.has_same_condition_and_matching_object(new)
                || old.has_strong_multi_object_action_match(new)))
    {
        return 0.0;
    }
    let clause_score = match (&old.clauses, &new.clauses) {
        (Some(old_clauses), Some(new_clauses)) => {
            let action = old_clauses.action_similarity(new_clauses);
            let condition = cosine(&old_clauses.condition, &new_clauses.condition);
            let score = (condition + action) / 2.0;
            let clauses_match = score >= MIN_CLAUSE_COSINE
                || (full >= MIN_COSINE
                    && old.same_final_verb_with_reworded_prefix(new)
                    && !old_clauses.shares_condition_prefix_with_distinct_predicate(new_clauses)
                    && old_clauses
                        .action_object
                        .as_ref()
                        .zip(new_clauses.action_object.as_ref())
                        .is_some_and(|(old, new)| {
                            let object = cosine(old, new);
                            let close_object = object >= MIN_COSINE
                                && condition >= MIN_REPHRASED_CONDITION_COSINE
                                && action >= MIN_CLAUSE_COSINE;
                            let same_movement = old_clauses.movement.is_some()
                                && old_clauses.movement == new_clauses.movement;
                            let close_movement = same_movement
                                && action >= MIN_COSINE
                                && condition >= MIN_CONDITION_COSINE_WITH_SAME_MOVEMENT
                                && object >= MIN_CONDITIONAL_ACTION_OBJECT_COSINE
                                && (full + condition + action) / 3.0 >= MIN_CLAUSE_COSINE;
                            close_object || close_movement
                        }));
            if action < MIN_ACTION_COSINE
                || !clauses_match
                || (old_clauses.condition != new_clauses.condition
                    && old_clauses.action_object_disagrees(new_clauses, MIN_ACTION_OBJECT_COSINE))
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

/// Use lexical evidence to preserve edits under the same condition. When the
/// condition also changes, compare the complete action, its final phrase, and its object.
pub fn ruri_paragraph_score(
    old: Option<&RuriEmbedding>,
    new: Option<&RuriEmbedding>,
    lexical: f64,
) -> f64 {
    let (Some(old), Some(new)) = (old, new) else {
        return lexical;
    };
    if old.conditional_conflict(new) || old.standalone_action_conflict(new) {
        return 0.0;
    }

    let semantic = semantic_score(old, new);
    if lexical == 0.0 || lexical >= STRONG_PARAGRAPH_LEXICAL_SCORE || semantic > 0.0 {
        return lexical.max(semantic);
    }
    if old.rejects_weak_paragraph_match(new) {
        return 0.0;
    }
    lexical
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

    fn embeddings_with_clauses(
        full: f32,
        condition: f32,
        action: f32,
        focused_action: Option<f32>,
    ) -> (RuriEmbedding, RuriEmbedding) {
        let focus = |cosine| FocusedPhrase {
            prefix: String::new(),
            phrase: vector_at_cosine(cosine),
        };
        let old = RuriEmbedding {
            full: vector_at_cosine(1.0),
            source_prefix: None,
            focused_action: Some(focus(1.0)),
            clauses: Some(ClauseEmbeddings {
                condition: vector_at_cosine(1.0),
                action: vector_at_cosine(1.0),
                action_object: None,
                condition_predicate: None,
                movement: None,
            }),
        };
        let new = RuriEmbedding {
            full: vector_at_cosine(full),
            source_prefix: None,
            focused_action: focused_action.map(focus),
            clauses: Some(ClauseEmbeddings {
                condition: vector_at_cosine(condition),
                action: vector_at_cosine(action),
                action_object: None,
                condition_predicate: None,
                movement: None,
            }),
        };
        (old, new)
    }

    fn score_with_clauses(
        full: f32,
        condition: f32,
        action: f32,
        focused_action: Option<f32>,
    ) -> f64 {
        let (old, new) = embeddings_with_clauses(full, condition, action, focused_action);
        ruri_score(Some(&old), Some(&new))
    }

    #[test]
    fn matches_reworded_condition_with_corroborated_action() {
        let (mut old, mut new) = embeddings_with_clauses(0.933, 0.895, 0.923, Some(1.0));
        old.focused_action.as_mut().unwrap().prefix = "管理画面で伝票番号を".into();
        new.focused_action.as_mut().unwrap().prefix = "システムで送り状番号を".into();
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.934));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert!(ruri_score(Some(&new), Some(&old)) > 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.905));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.action_object = Some(vector_at_cosine(0.934));
        new_clauses.condition = vector_at_cosine(0.885);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.condition = vector_at_cosine(0.895);
        new_clauses.condition_predicate = Some(FocusedPhrase {
            prefix: "発送準備".into(),
            phrase: vector_at_cosine(0.88),
        });
        old.clauses.as_mut().unwrap().condition_predicate = Some(FocusedPhrase {
            prefix: "発送準備".into(),
            phrase: vector_at_cosine(1.0),
        });
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
    }

    #[test]
    fn matching_return_instruction_supports_a_reworded_condition() {
        let (mut old, mut new) = embeddings_with_clauses(0.933, 0.860, 0.947, Some(1.0));
        old.focused_action.as_mut().unwrap().prefix = "受付で入館証を".into();
        new.focused_action.as_mut().unwrap().prefix = "窓口で通行証を".into();
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.905));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        old.clauses.as_mut().unwrap().movement = ConditionMovement::from_predicate("退館する");
        new.clauses.as_mut().unwrap().movement = ConditionMovement::from_predicate("建物を出る");
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert!(ruri_paragraph_score(Some(&old), Some(&new), 0.0) > 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.88));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.905));
        let clauses = new.clauses.as_mut().unwrap();
        clauses.condition = vector_at_cosine(0.84);
        clauses.action = vector_at_cosine(0.98);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
    }

    #[test]
    fn rejects_a_reworded_return_instruction_with_opposite_movement() {
        let (mut old, mut new) = embeddings_with_clauses(0.931, 0.874, 0.947, Some(1.0));
        old.focused_action.as_mut().unwrap().prefix = "受付で入館証を".into();
        new.focused_action.as_mut().unwrap().prefix = "窓口で通行証を".into();
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.905));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);

        old.clauses.as_mut().unwrap().movement = ConditionMovement::from_predicate("退館する");
        new.clauses.as_mut().unwrap().movement =
            ConditionMovement::from_predicate("別の建物へ入る");
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.8), 0.0);

        new.clauses.as_mut().unwrap().movement =
            ConditionMovement::from_predicate("別の建物へ入らない");
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn conflicting_paragraphs_require_strong_lexical_evidence() {
        let (old, new) = embeddings_with_clauses(0.94, 0.95, 0.93, Some(0.888));
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.57), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);
        assert_eq!(ruri_paragraph_score(Some(&old), None, 0.57), 0.57);
    }

    #[test]
    fn paragraph_matching_preserves_an_action_edit_under_the_same_condition() {
        let (old, new) = embeddings_with_clauses(0.94, 1.0, 0.86, Some(0.85));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.57), 0.57);
    }

    #[test]
    fn a_shared_condition_cannot_rescue_an_unrelated_action_and_object() {
        let (mut old, mut new) = embeddings_with_clauses(0.94, 1.0, 0.892, Some(0.876));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.85));

        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.68), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.90));
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.68), 0.68);
    }

    #[test]
    fn related_conditions_cannot_compensate_for_different_actions() {
        let (old, new) = embeddings_with_clauses(0.95, 0.974, 0.885, Some(0.909));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.57), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);
    }

    #[test]
    fn a_shared_condition_and_location_still_require_action_evidence() {
        let (mut old, mut new) = embeddings_with_clauses(0.968, 1.0, 0.929, Some(0.914));
        old.focused_action.as_mut().unwrap().prefix = "変更届を窓口で".into();
        new.focused_action.as_mut().unwrap().prefix = "本人確認書類を窓口で".into();
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.867));

        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.929));
        new.clauses.as_mut().unwrap().action = vector_at_cosine(0.96);
        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.89);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);
    }

    #[test]
    fn different_action_objects_reject_weak_paragraph_matches() {
        let (mut old, mut new) = embeddings_with_clauses(0.95, 0.96, 0.93, Some(0.99));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.84));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.60), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);

        new.clauses.as_mut().unwrap().condition = vector_at_cosine(1.0);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn repeated_action_cannot_pair_distinct_objects_under_different_conditions() {
        let (mut old, mut new) = embeddings_with_clauses(0.97, 0.97, 0.94, Some(1.0));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.88));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.91));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.action_object = Some(vector_at_cosine(0.88));
        new_clauses.condition = vector_at_cosine(1.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);
    }

    #[test]
    fn repeated_action_prefix_cannot_pair_different_conditions_and_verbs() {
        let (mut old, mut new) = embeddings_with_clauses(0.968, 0.924, 0.969, Some(0.909));
        for embedding in [&mut old, &mut new] {
            embedding.focused_action.as_mut().unwrap().prefix = "会場の予約を".into();
            embedding.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        }
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        new.clauses.as_mut().unwrap().condition = vector_at_cosine(0.96);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);
    }

    #[test]
    fn similar_objects_cannot_pair_changed_conditional_predicates_and_verbs() {
        let (mut old, mut new) = embeddings_with_clauses(0.916, 0.910, 0.943, Some(0.924));
        for (embedding, prefix, object, predicate) in [
            (&mut old, "受付で入室許可証を", 1.0, 1.0),
            (&mut new, "窓口で入室許可書を", 0.966, 0.867),
        ] {
            embedding.focused_action.as_mut().unwrap().prefix = prefix.into();
            let clauses = embedding.clauses.as_mut().unwrap();
            clauses.action_object = Some(vector_at_cosine(object));
            clauses.condition_predicate = Some(FocusedPhrase {
                prefix: "事業所を".into(),
                phrase: vector_at_cosine(predicate),
            });
        }
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        let predicate = new
            .clauses
            .as_mut()
            .unwrap()
            .condition_predicate
            .as_mut()
            .unwrap();
        predicate.phrase = vector_at_cosine(0.96);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);
    }

    #[test]
    fn repeated_multi_action_prefix_requires_a_matching_condition_when_the_verb_changes() {
        let (mut old, mut new) = embeddings_with_clauses(0.969, 0.947, 0.980, Some(0.927));
        for embedding in [&mut old, &mut new] {
            embedding.focused_action.as_mut().unwrap().prefix = "伝票を確認して搬入口を".into();
        }
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        new.clauses.as_mut().unwrap().condition = vector_at_cosine(0.98);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);
    }

    #[test]
    fn changed_conditions_require_agreement_on_the_verb_or_object() {
        let (mut old, mut new) = embeddings_with_clauses(0.962, 0.956, 0.926, Some(0.902));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.876));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.95);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);

        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.902);
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.92));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.876));
        new.clauses.as_mut().unwrap().condition = vector_at_cosine(1.0);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn distinct_predicates_for_the_same_subject_require_closer_object_agreement() {
        let (mut old, mut new) = embeddings_with_clauses(0.95, 0.95, 0.95, Some(1.0));
        let old_clauses = old.clauses.as_mut().unwrap();
        old_clauses.action_object = Some(vector_at_cosine(1.0));
        old_clauses.condition_predicate = Some(FocusedPhrase {
            prefix: "銀行の窓口".into(),
            phrase: vector_at_cosine(1.0),
        });
        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.action_object = Some(vector_at_cosine(0.92));
        new_clauses.condition_predicate = Some(FocusedPhrase {
            prefix: "銀行の窓口".into(),
            phrase: vector_at_cosine(0.91),
        });

        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.condition = vector_at_cosine(0.97);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.77);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.condition = vector_at_cosine(0.95);
        new_clauses.condition_predicate.as_mut().unwrap().phrase = vector_at_cosine(0.96);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn repeated_final_verb_cannot_hide_a_changed_condition_and_object() {
        let (mut old, mut new) = embeddings_with_clauses(0.95, 0.918, 0.952, Some(1.0));
        for (embedding, object, predicate) in [(&mut old, 1.0, 1.0), (&mut new, 0.94, 0.87)] {
            let clauses = embedding.clauses.as_mut().unwrap();
            clauses.action_object = Some(vector_at_cosine(object));
            clauses.condition_predicate = Some(FocusedPhrase {
                prefix: "営業を".into(),
                phrase: vector_at_cosine(predicate),
            });
        }

        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        new.clauses.as_mut().unwrap().condition = vector_at_cosine(0.948);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.77), 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.condition_predicate.as_mut().unwrap().phrase = vector_at_cosine(0.96);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn similar_request_verbs_require_agreement_on_the_object_when_conditions_change() {
        let (mut old, mut new) = embeddings_with_clauses(0.92, 0.92, 0.92, Some(0.99));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.866));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.60), 0.0);

        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(0.875));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.60), 0.60);
    }

    #[test]
    fn matching_condition_and_object_preserve_a_direct_action_edit() {
        let (mut old, mut new) = embeddings_with_clauses(0.97, 1.0, 0.92, Some(0.88));
        old.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        new.clauses.as_mut().unwrap().action_object = Some(vector_at_cosine(1.0));
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.action_object = Some(vector_at_cosine(0.98));
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        let new_clauses = new.clauses.as_mut().unwrap();
        new_clauses.action_object = Some(vector_at_cosine(1.0));
        new_clauses.condition = vector_at_cosine(0.98);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        new.clauses.as_mut().unwrap().condition = vector_at_cosine(1.0);
        new.full = vector_at_cosine(0.92);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        new.full = vector_at_cosine(0.97);
        old.clauses.as_mut().unwrap().action_object = None;
        new.clauses.as_mut().unwrap().action_object = None;
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
    }

    #[test]
    fn comparing_a_conditional_sentence_uses_the_other_sentences_action() {
        let (old, mut new) = embeddings_with_clauses(0.94, 0.95, 0.93, Some(0.88));
        new.clauses = None;
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.57), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);

        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.94);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.57), 0.57);
    }

    #[test]
    fn standalone_action_edits_require_matching_context_or_strong_text_overlap() {
        let (mut old, mut new) = embeddings_with_clauses(0.97, 1.0, 1.0, Some(0.88));
        old.clauses = None;
        new.clauses = None;
        old.focused_action.as_mut().unwrap().prefix = "一覧表に".into();
        new.focused_action.as_mut().unwrap().prefix = "現場で".into();
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.60), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);

        new.focused_action.as_mut().unwrap().prefix = "一覧表に".into();
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn standalone_paragraphs_distinguish_a_destination_from_an_action_location() {
        let (mut old, mut new) = embeddings_with_clauses(0.97, 1.0, 1.0, Some(0.86));
        old.clauses = None;
        new.clauses = None;
        old.focused_action.as_mut().unwrap().prefix = "機材を保管室に".into();
        new.focused_action.as_mut().unwrap().prefix = "機材を保管室で".into();

        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.80), 0.0);

        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.92);
        assert_eq!(ruri_paragraph_score(Some(&old), Some(&new), 0.80), 0.80);
    }

    #[test]
    fn standalone_actions_with_the_same_object_and_location_compare_the_verbs() {
        let (mut old, mut new) = embeddings_with_clauses(0.98, 1.0, 1.0, Some(0.92));
        old.clauses = None;
        new.clauses = None;
        let prefix = "点検記録を各部署で";
        old.focused_action.as_mut().unwrap().prefix = prefix.into();
        new.focused_action.as_mut().unwrap().prefix = prefix.into();

        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.85), 0.0);

        new.focused_action.as_mut().unwrap().phrase = vector_at_cosine(0.95);
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.85), 0.85);
    }

    #[test]
    fn standalone_actions_distinguish_a_source_from_a_destination() {
        let (mut old, mut new) = embeddings_with_clauses(0.98, 1.0, 1.0, Some(0.95));
        old.clauses = None;
        new.clauses = None;
        old.focused_action.as_mut().unwrap().prefix = "報告書を".into();
        old.source_prefix = Some("報告書を会計担当から".into());
        new.focused_action.as_mut().unwrap().prefix = "報告書を会計担当へ".into();

        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
        assert_eq!(ruri_paragraph_score(Some(&new), Some(&old), 0.80), 0.0);

        old.focused_action.as_mut().unwrap().prefix = "会計担当から報告書を".into();
        old.source_prefix = Some("会計担当から報告書を".into());
        new.focused_action.as_mut().unwrap().prefix = "会計担当に報告書を".into();
        assert_eq!(ruri_score(Some(&new), Some(&old)), 0.0);

        old.focused_action.as_mut().unwrap().prefix = "会計担当へ報告書を".into();
        old.source_prefix = None;
        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
    }

    #[test]
    fn related_sentences_with_divergent_clauses_get_no_semantic_score() {
        assert_eq!(score_with_clauses(0.95, 0.87, 0.90, None), 0.0);
        assert_eq!(score_with_clauses(0.96, 0.89, 0.92, None), 0.0);
        assert_eq!(score_with_clauses(0.94, 0.95, 0.93, Some(0.888)), 0.0);
        assert_eq!(score_with_clauses(0.916, 0.927, 0.925, Some(0.892)), 0.0);
    }

    #[test]
    fn a_rewritten_multi_action_instruction_can_pair_when_its_final_verb_changes() {
        let (mut old, mut new) = embeddings_with_clauses(0.947, 0.949, 0.938, Some(0.877));
        old.focused_action.as_mut().unwrap().prefix = "電源を切って係員を".into();
        new.focused_action.as_mut().unwrap().prefix = "装置を停止して担当者に".into();

        assert!(ruri_score(Some(&old), Some(&new)) > 0.0);
        assert!(ruri_paragraph_score(Some(&old), Some(&new), 0.0) > 0.0);

        let action = &mut new.clauses.as_mut().unwrap().action;
        *action = vector_at_cosine(0.912);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);

        let clauses = new.clauses.as_mut().unwrap();
        clauses.action = vector_at_cosine(0.938);
        clauses.condition = vector_at_cosine(0.918);
        assert_eq!(ruri_score(Some(&old), Some(&new)), 0.0);
    }

    #[test]
    fn similar_clauses_can_support_a_rewritten_sentence() {
        assert!(score_with_clauses(0.92, 0.94, 0.92, None) > 0.0);
        assert!(score_with_clauses(0.95, 0.93, 0.908, None) > 0.0);
        assert!(score_with_clauses(0.94, 0.91, 0.93, Some(0.937)) > 0.0);
    }
}

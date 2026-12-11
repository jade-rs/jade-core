import json
import os
import re
import sys

import torch
from sentence_transformers import SentenceTransformer

CLAUSE_BOUNDARY = re.compile(r"(?:場合|とき|時|際)(?:は、?|、)|(?:であれば|ならば|たら|には)、?|は、")
CONDITION_PREDICATE_BOUNDARY = re.compile(r"(?<=[㐀-龯ァ-ヺー])[がを](?=[㐀-龯ぁ-ゖァ-ヺ])")
ACTION_PARTICLE = re.compile(r"を|(?<=[㐀-龯ァ-ヺー])[にでへ](?=[㐀-龯ァ-ヺおご])")
ACTION_OBJECT_PARTICLE = re.compile(
    ACTION_PARTICLE.pattern + r"|(?<=[㐀-龯ァ-ヺー])から(?=[㐀-龯ァ-ヺおご])"
)
HONORIFIC_ACTION = re.compile(r"[おご]([㐀-龯ぁ-ゖァ-ヺー]{2,})")
SURU_ENDING = re.compile(r"(?:する|します)$")


def focus_action(action, particle=ACTION_PARTICLE):
    if action.endswith("ください"):
        phrase = action.removesuffix("ください")
        if not phrase.endswith(("て", "で")):
            ending = particle.split(phrase)[-1]
            honorific = HONORIFIC_ACTION.fullmatch(ending)
            if honorific:
                return phrase.removesuffix(ending), honorific[1] + "して"
            return None
    else:
        phrase = SURU_ENDING.sub("して", action)
        if phrase == action:
            return None

    parts = particle.split(phrase)
    if len(parts) > 1 and len(parts[-1]) >= 3:
        return phrase.removesuffix(parts[-1]), parts[-1]
    return None


def action_object(action):
    if action.count("を") == 1:
        object_phrase = ACTION_OBJECT_PARTICLE.split(action.split("を", 1)[0])[-1].strip()
        if len(object_phrase) >= 2:
            return object_phrase
    return None


def focus_condition(condition):
    boundary = CONDITION_PREDICATE_BOUNDARY.search(condition)
    if boundary and len(condition) - boundary.end() >= 2:
        return condition[:boundary.end()], condition[boundary.end():]
    return None


def parse_sentence(text):
    sentence = text.rstrip("。！？")
    if any(mark in sentence for mark in "。！？\n"):
        return None, None
    parts = CLAUSE_BOUNDARY.split(sentence, maxsplit=1)
    if len(parts) == 2:
        condition, action = (part.strip() for part in parts)
        if len(condition) >= 4 and len(action) >= 8:
            focus = focus_action(action)
            obj = action_object(action) if focus else None
            predicate = focus_condition(condition) if obj else None
            return (condition, action, obj, predicate), focus
    return None, focus_action(sentence)


texts = json.load(sys.stdin)
sentences = [parse_sentence(text) for text in texts]
distinct_texts = list(dict.fromkeys(
    texts
    + [part for clauses, _ in sentences if clauses for part in clauses[:3] if part]
    + [clauses[3][1] for clauses, _ in sentences if clauses and clauses[3]]
    + [focus[1] for _, focus in sentences if focus is not None]
))

torch.set_num_threads(min(4, os.cpu_count() or 1))
model_dir = os.environ.get("JADE_RURI_MODEL_DIR")
model = SentenceTransformer(
    model_dir or "cl-nagoya/ruri-v3-30m",
    revision=None if model_dir else "24899e5de370b56d179604a007c0d727bf144504",
    device="cpu",
    local_files_only=bool(model_dir),
    # The published tokenizer.json already encodes the prefix behavior.
    tokenizer_kwargs={"add_prefix_space": None},
)
model.max_seq_length = 512
vectors = model.encode(
    distinct_texts, prompt="", batch_size=16, normalize_embeddings=True, show_progress_bar=False
)
embeddings = dict(zip(distinct_texts, vectors.tolist()))

def encode_focus(focus):
    if focus:
        prefix, phrase = focus
        return prefix, embeddings[phrase]
    return None


def encode_clauses(clauses):
    if clauses:
        condition, action, obj, predicate = clauses
        return embeddings[condition], embeddings[action], embeddings.get(obj), encode_focus(predicate), condition
    return None


def source_prefix(text, clauses, focus):
    if clauses is None and focus is not None and "から" in text:
        source = focus_action(text.rstrip("。！？"), ACTION_OBJECT_PARTICLE)
        if source and "から" in source[0]:
            return source[0]
    return None


json.dump(
    [
        (
            embeddings[text],
            encode_clauses(clauses),
            encode_focus(focus),
            source_prefix(text, clauses, focus),
        )
        for text, (clauses, focus) in zip(texts, sentences)
    ],
    sys.stdout,
    allow_nan=False,
)

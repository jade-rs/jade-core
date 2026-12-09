import json
import os
import re
import sys

import torch
from sentence_transformers import SentenceTransformer

CLAUSE_BOUNDARY = re.compile(r"(?:場合|とき|時|際)(?:は、?|、)|(?:たら|には)、?|は、")


def split_clauses(text):
    sentence = text.rstrip("。！？")
    if any(mark in sentence for mark in "。！？\n"):
        return None
    parts = CLAUSE_BOUNDARY.split(sentence, maxsplit=1)
    if len(parts) == 2:
        condition, action = (part.strip() for part in parts)
        if len(condition) >= 4 and len(action) >= 8:
            return condition, action
    return None


texts = json.load(sys.stdin)
clauses = [split_clauses(text) for text in texts]
distinct_texts = list(dict.fromkeys(texts + [part for pair in clauses if pair for part in pair]))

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
json.dump(
    [
        (embeddings[text], [embeddings[part] for part in pair] if pair else None)
        for text, pair in zip(texts, clauses)
    ],
    sys.stdout,
    allow_nan=False,
)

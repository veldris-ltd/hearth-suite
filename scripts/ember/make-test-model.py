#!/usr/bin/env python3
"""Build a tiny Phi-3-architecture GGUF with random weights, for tests only.

The output is gibberish by design. It lets the llama backend tests load a real
GGUF, tokenise with the real Phi-3 vocabulary and stream tokens, without the
2.4 GB bundled model. It is never shipped.

Usage: make-test-model.py <ggml-vocab-phi-3.gguf> <out.gguf>
The vocabulary file is llama.cpp's models/ggml-vocab-phi-3.gguf (MIT).
Needs: pip install gguf numpy
"""

import sys

import gguf
import numpy as np

N_EMBD, N_HEAD, N_FF, N_LAYER, CTX = 64, 4, 128, 2, 4096


def field(reader, key):
    f = reader.fields[key]
    if f.types[0] == gguf.GGUFValueType.ARRAY:
        if f.types[-1] == gguf.GGUFValueType.STRING:
            return [bytes(f.parts[i]).decode("utf-8", "replace") for i in f.data]
        return [f.parts[i].tolist()[0] for i in f.data]
    v = f.parts[f.data[0]]
    if f.types[0] == gguf.GGUFValueType.STRING:
        return bytes(v).decode()
    return v.tolist()[0]


def main(vocab_path, out_path):
    src = gguf.GGUFReader(vocab_path)
    tokens = field(src, "tokenizer.ggml.tokens")
    n_vocab = len(tokens)
    rng = np.random.default_rng(13)

    w = gguf.GGUFWriter(out_path, "phi3")
    w.add_name("hearth-test-phi3-tiny")
    w.add_context_length(CTX)
    w.add_embedding_length(N_EMBD)
    w.add_feed_forward_length(N_FF)
    w.add_block_count(N_LAYER)
    w.add_head_count(N_HEAD)
    w.add_head_count_kv(N_HEAD)
    w.add_layer_norm_rms_eps(1e-5)
    w.add_rope_dimension_count(N_EMBD // N_HEAD)
    w.add_rope_freq_base(10000.0)
    w.add_file_type(gguf.LlamaFileType.MOSTLY_F16)
    w.add_tokenizer_model("llama")
    w.add_tokenizer_pre("default")
    w.add_token_list(tokens)
    w.add_token_scores(field(src, "tokenizer.ggml.scores"))
    w.add_token_types(field(src, "tokenizer.ggml.token_type"))
    w.add_bos_token_id(1)
    w.add_eos_token_id(32000)
    w.add_unk_token_id(0)
    w.add_pad_token_id(32000)
    w.add_add_bos_token(True)
    w.add_add_eos_token(False)

    def t(name, *shape):
        w.add_tensor(name, (rng.standard_normal(shape) * 0.02).astype(np.float16))

    def ones(name, n):
        w.add_tensor(name, np.ones(n, dtype=np.float32))

    t("token_embd.weight", n_vocab, N_EMBD)
    ones("output_norm.weight", N_EMBD)
    t("output.weight", n_vocab, N_EMBD)
    for i in range(N_LAYER):
        ones(f"blk.{i}.attn_norm.weight", N_EMBD)
        t(f"blk.{i}.attn_qkv.weight", 3 * N_EMBD, N_EMBD)
        t(f"blk.{i}.attn_output.weight", N_EMBD, N_EMBD)
        ones(f"blk.{i}.ffn_norm.weight", N_EMBD)
        t(f"blk.{i}.ffn_up.weight", 2 * N_FF, N_EMBD)
        t(f"blk.{i}.ffn_down.weight", N_EMBD, N_FF)

    w.write_header_to_file()
    w.write_kv_data_to_file()
    w.write_tensors_to_file()
    w.close()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])

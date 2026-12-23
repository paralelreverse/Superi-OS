import sys, gguf
r = gguf.GGUFReader(sys.argv[1]); arch = "clip"
from collections import Counter
print(Counter(".".join(t.name.split(".")[:2]) for t in r.tensors))
print({k: (f.contents() if len(f.data) < 5 else "...") for k, f in r.fields.items()})
w = gguf.GGUFWriter(sys.argv[2], arch)
for k, f in r.fields.items():
    if k.startswith("GGUF.") or k == "general.architecture" or k.startswith("clip.audio"): continue
    v = f.contents()
    if k == "clip.has_audio_encoder": v = False
    w.add_key_value(k, v, f.types[0], f.types[-1] if f.types[0] == gguf.GGUFValueType.ARRAY else None)
n = 0
for t in r.tensors:
    if t.name.startswith(("a.", "mm.a.")): n += t.n_bytes; continue
    w.add_tensor(t.name, t.data, raw_dtype=t.tensor_type)
w.write_header_to_file(); w.write_kv_data_to_file(); w.write_tensors_to_file(); w.close()
print("left out", n >> 20, "MB")

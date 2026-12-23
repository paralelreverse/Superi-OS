"""Takes the part that hears out of EmbeddingGemma 2's part for pictures and sound: 216 MB instead of 529 MB.

eyes-only.py <mmproj.gguf> <new file>
"""
import sys

import gguf

old = gguf.GGUFReader(sys.argv[1])
new = gguf.GGUFWriter(sys.argv[2], "clip")
for key, field in old.fields.items():
    if key.startswith(("GGUF.", "clip.audio")) or key == "general.architecture":
        continue
    value = False if key == "clip.has_audio_encoder" else field.contents()
    new.add_key_value(key, value, field.types[0], field.types[-1] if field.types[0] == gguf.GGUFValueType.ARRAY else None)
seeing = [t for t in old.tensors if not t.name.startswith(("a.", "mm.a."))]
assert any(t.name.startswith("v.blk") for t in seeing) and len(seeing) < len(old.tensors)
for t in seeing:
    new.add_tensor(t.name, t.data, raw_dtype=t.tensor_type)
new.write_header_to_file()
new.write_kv_data_to_file()
new.write_tensors_to_file()
new.close()

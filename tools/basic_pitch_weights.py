#!/usr/bin/env -S uv run --quiet --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["onnx", "numpy"]
# ///
"""The numbers in src/song/basic_pitch/weights.f32, taken out of Basic Pitch 0.4.0's own nmp.onnx.

basic_pitch_weights.py NMP.ONNX WEIGHTS.F32 : little-endian floats, in the order net.rs reads them."""
import sys

import numpy as np
import onnx
from onnx import numpy_helper

g = onnx.load(sys.argv[1]).graph
w = {i.name: numpy_helper.to_array(i) for i in g.initializer}
convs = [n for n in g.node if n.op_type == "Conv"]
pads = [list(a.ints) for n in convs for a in n.attribute if a.name == "pads"]
bank = [n for n in convs if w[n.input[1]].shape == (36, 1, 1, 256)]
halve = [n for n in convs if w[n.input[1]].shape == (1, 1, 1, 256)]
net = [n for n in convs if n not in bank and n not in halve]
# nine octaves through one pair of filter banks, and one filter between them
first, second = w[bank[0].input[1]], w[bank[1].input[1]]
assert len(bank) == 18 and len(halve) == 8 and len(net) == 6, (len(bank), len(halve), len(net))
for n in bank:
    assert np.array_equal(w[n.input[1]], first) or np.array_equal(w[n.input[1]], second)
    assert not w[n.input[2]].any()
for n in halve:
    assert np.array_equal(w[n.input[1]], w[halve[0].input[1]]) and not w[n.input[2]].any()
scale = [w[i] for n in g.node if n.op_type == "Mul" for i in n.input if i in w and w[i].size == 309]
assert len(scale) == 1
out = [first, second, w[halve[0].input[1]], scale[0]]
for n in net:
    out += [w[n.input[1]], w[n.input[2]]]
    print(w[n.input[1]].shape, [list(a.ints) for a in n.attribute if a.name in ("pads", "strides")], file=sys.stderr)
flat = np.concatenate([a.astype("<f4").ravel() for a in out])
flat.tofile(sys.argv[2])
print(flat.size, "numbers", file=sys.stderr)

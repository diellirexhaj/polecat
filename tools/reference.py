"""Calculates reference values with python-control and SciPy, two independent libraries.

    pip install control scipy
    python tools/reference.py > crates/core/tests/reference.json
"""

import json

import control as ct
import numpy as np
import scipy.linalg
import scipy.signal

SYSTEMS = [
    ([1], [1, 3, 2, 0], 0),
    ([10], [1, 2, 0], 0),
    ([5, 5], [1, 7, 10, 0], 0),
    ([200], [1, 22, 40, 0], 0),
    ([1, 0.4, 100], [1, 6.2, 110, 200, 0], 0),
    ([4, 4], [1, 4, -5], 0),
    ([3], [1, 0.2, 4, 1], 0),
    ([0.02, 2.5, 60], [0.001, 0.13, 3.1, 1, 0], 0),
    ([2], [5, 1], 1.0),
    ([12], [0.4, 1.4, 1, 0], 0.03),
]


def margins(num, den, delay):
    """From a dense grid and refined by root finding, so dead time needs no approximation."""
    from scipy.optimize import brentq

    def loop(w):
        s = 1j * w
        return np.polyval(num, s) / np.polyval(den, s) * np.exp(-s * delay)

    w = np.logspace(-4, 5, 400_001)
    l = loop(w)
    mag = np.abs(l)
    pm = []
    for i in np.nonzero(np.diff(np.sign(mag - 1)))[0]:
        x = brentq(lambda v: abs(loop(v)) - 1, w[i], w[i + 1], xtol=1e-14)
        pm.append(((np.degrees(np.angle(loop(x))) + 360) % 360 - 180, x))
    gm = []
    for i in np.nonzero((np.diff(np.sign(l.imag)) != 0) & (l.real[:-1] < 0))[0]:
        x = brentq(lambda v: loop(v).imag, w[i], w[i + 1], xtol=1e-14)
        gm.append((-20 * np.log10(abs(loop(x))), x))
    up = min((g for g in gm if g[0] > 0), default=None)
    return {
        "pm": min(pm, key=lambda p: abs(p[0])) if pm else None,
        "gm": up,
        "ms": float(np.max(np.abs(1 / (1 + l)))),
    }


out = {"loops": [], "steps": [], "lqr": [], "sampled": []}
for num, den, delay in SYSTEMS:
    m = margins(num, den, delay)
    g = ct.tf(num, den)
    if delay == 0:
        gm, pm, _, wcg, wcp, _ = ct.stability_margins(g)
        assert m["pm"] is None or abs(abs(m["pm"][0]) - abs(pm)) < 1e-3 or abs(m["pm"][0]) < abs(pm), (m, pm)
        m["closed_poles"] = [[p.real, p.imag] for p in ct.feedback(g, 1).poles()]
    m.update(num=num, den=den, delay=delay)
    out["loops"].append(m)
    if delay == 0 and all(p[0] < 0 for p in m["closed_poles"]):
        slow = max(p[0] for p in m["closed_poles"])
        t = np.linspace(0, 5 / -slow, 41)
        _, y = ct.step_response(ct.feedback(g, 1), np.linspace(0, t[-1], 40_001))
        out["steps"].append({"num": num, "den": den, "t": t.tolist(), "y": y[::1000].tolist()})

for a, b, q, r in [
    ([[0, 1], [0, 0]], [0, 1], [[1, 0], [0, 0]], 0.1),
    ([[0, 1], [20, -0.5]], [0, 4], [[10, 0], [0, 1]], 1),
    ([[0, 1, 0], [0, -2, 5], [0, -1, -40]], [0, 0, 100], [[50, 0, 0], [0, 0.1, 0], [0, 0, 0]], 0.02),
]:
    a, b, q = np.array(a, float), np.array(b, float)[:, None], np.array(q, float)
    p = scipy.linalg.solve_continuous_are(a, b, q, np.array([[r]]))
    out["lqr"].append({"a": a.tolist(), "b": b[:, 0].tolist(), "q": q.tolist(), "r": r, "k": (b.T @ p / r)[0].tolist()})

for num, den, ts in [([1, 20], [1, 200], 0.002), ([1, 6, 900], [1, 30, 900], 0.005), ([400], [1, 28, 400], 0.01)]:
    b, a, _ = scipy.signal.cont2discrete((num, den), ts, method="bilinear")
    out["sampled"].append({"num": num, "den": den, "ts": ts, "b": b[0].tolist(), "a": a.tolist()})

print(json.dumps(out, indent=1))

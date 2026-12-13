"""Обучить модели по каталогам серий Arena. Нужны NumPy и cargo build --release --bin predict.

Читает только указанные details/*.json. Печатает TOML в stdout, размеры выборок в stderr.
Признаки рассчитывает сам бот. Не добавляйте проверочные игры в обучающие каталоги.
"""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
DIRECTIONS = [(0, 1), (0, -1), (-1, 0), (1, 0)]
GROUPS = {-1: "shorter", 0: "equal", 1: "longer"}


def samples(folders):
    seen = set()
    for folder in folders:
        details = sorted((Path(folder) / "details").glob("*.json"))
        if not details:
            raise ValueError(f"{folder} не содержит записей")
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run([sys.executable, "-I", "-B", Path(__file__).with_name("details_to_states.py"),
                            "FatTastySnakie", tmp, *details], check=True, stdout=subprocess.DEVNULL)
            features = subprocess.check_output([ROOT / "target/release/predict", "--duel-features",
                                                *sorted(Path(tmp).glob("*.jsonl"))], cwd=ROOT)
        games = {}
        for file in details:
            game = json.loads(file.read_bytes())
            if game["id"] in seen or len(game["frames"][0]["Snakes"]) != 2:
                raise ValueError(f"Повтор или не дуэль {file}")
            seen.add(game["id"])
            games[game["id"]] = game["frames"]
        for line in features.splitlines():
            gid, turn, oid, group, x = json.loads(line)
            frames = games[gid]
            # Не обучаемся на последнем кадре гибели и ходах с ошибкой ответа.
            if turn + 1 >= len(frames) - 1:
                continue
            before, after = frames[turn:turn + 2]
            if any(s["Error"] or s["StatusCode"] != 200 for s in after["Snakes"]):
                continue
            a, b = [next(s["Body"][0] for s in f["Snakes"] if s["ID"] == oid)
                    for f in (before, after)]
            choice = DIRECTIONS.index((b["X"] - a["X"], b["Y"] - a["Y"]))
            if x[choice] is not None and x.count(None) < 3:
                yield group, x, choice


def fit(rows):
    """Условная логистическая регрессия с L2. Нелегальные ходы исключены из softmax."""
    if not rows:
        raise ValueError("Нет выборов для одной из трёх групп")
    dim = len(next(v for v in rows[0][0] if v is not None))
    legal = np.array([[v is not None for v in x] for x, _ in rows])
    x = np.array([[v or [0.] * dim for v in x] for x, _ in rows])
    y = np.eye(4)[[i for _, i in rows]]
    w = np.zeros(dim)
    for _ in range(40):
        logits = np.where(legal, x @ w, -np.inf)
        p = np.exp(logits - logits.max(axis=1, keepdims=True))
        p /= p.sum(axis=1, keepdims=True)
        centered = x - (p[:, :, None] * x).sum(axis=1, keepdims=True)
        h = (centered * np.sqrt(p[:, :, None])).reshape(-1, dim)
        grad = ((p - y)[:, :, None] * x).sum(axis=(0, 1)) + w
        step = np.linalg.solve(h.T @ h + np.eye(dim), grad)
        w -= step
        if np.max(np.abs(step)) < 1e-8:
            return w.round(6).tolist()
    raise ValueError("Модель не сошлась")


if __name__ == "__main__":
    groups = {key: [] for key in GROUPS}
    for group, x, choice in samples(sys.argv[1:]):
        groups[group].append((x, choice))
    print("[predict]")
    for key, name in GROUPS.items():
        print(name, len(groups[key]), file=sys.stderr)
        print(f"duel_{name} = {fit(groups[key])}")

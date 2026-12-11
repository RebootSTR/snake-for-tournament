"""Проверить логит-модель на отложенных играх и обучить итоговые веса на всех данных."""

import argparse
import json
import sys
from pathlib import Path
from tempfile import NamedTemporaryFile

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))  # Явные локальные импорты для python -I.
from build_dataset import DEFAULT_DATASET
from features import DIRS, FEATURES, FI

DEFAULT_MODEL = DEFAULT_DATASET.with_name("global_model.json")
LAM = 0.001


def log_probabilities(scores):
    shifted = scores - scores.max(axis=1, keepdims=True)
    return shifted - np.log(np.exp(shifted).sum(axis=1, keepdims=True))


def fit(positions, moves):
    """Минимизировать -log P(фактический ход) + L2-штраф методом Ньютона."""
    x = positions.astype(np.float64)
    features = x.shape[2]
    chosen = np.arange(len(moves)), moves
    actual = x[chosen]
    flat = x.reshape(-1, features)
    penalty = LAM * len(moves)
    regularizer = 2 * penalty * np.eye(features)
    weights = np.zeros(features)

    def loss(w, logp):
        return -logp[chosen].sum() + penalty * (w @ w)

    logp = log_probabilities(x @ weights)
    current_loss = loss(weights, logp)
    for _ in range(50):
        probs = np.exp(logp)
        means = np.einsum("nk,nkf->nf", probs, x)
        grad = (means - actual).sum(axis=0) + 2 * penalty * weights
        # Сумма ковариаций признаков по 4 ходам каждой позиции.
        hessian = flat.T @ (flat * probs.reshape(-1, 1)) - means.T @ means + regularizer
        step = np.linalg.solve(hessian, grad)

        scale = 1.0
        while scale >= 1e-4:
            candidate = weights - scale * step
            candidate_logp = log_probabilities(x @ candidate)
            candidate_loss = loss(candidate, candidate_logp)
            if candidate_loss <= current_loss:
                break
            scale /= 2
        else:
            break

        improvement = current_loss - candidate_loss
        weights, logp, current_loss = candidate, candidate_logp, candidate_loss
        if improvement < 1e-7 * len(moves):
            break
    return weights


def validate(positions, moves, games, folds, seed):
    """Все ходы одной игры проверяются вместе и не участвуют в её обучении."""
    ids, by_game = np.unique(games, return_inverse=True)
    fold_by_game = np.arange(len(ids)) % folds
    np.random.default_rng(seed).shuffle(ids)
    # Как в исследовании: случайно перемешать игры, разложить по частям по кругу.
    fold = fold_by_game[np.argsort(ids)][by_game]
    scores = np.empty(positions.shape[:2])
    for k in range(folds):
        test = fold == k
        weights = fit(positions[~test], moves[~test])
        scores[test] = positions[test] @ weights
        print(f"Часть {k + 1}/{folds}: {test.sum()} проверочных ходов", flush=True)
    return scores


def best_moves(scores):
    return scores >= scores.max(axis=1, keepdims=True) - 1e-9


def accuracy(best, moves):
    # При равенстве оценок каждый из лучших ходов выбирается с равной вероятностью.
    return (best[np.arange(len(moves)), moves] / best.sum(axis=1)).mean()


def print_accuracy(positions, moves, scores):
    dead = positions[:, :, FI["dead"]]
    safety = -(1000 * dead + positions[:, :, FI["h2h_lose"]] + positions[:, :, FI["h2h_tie"]])
    safe = best_moves(safety)
    log_loss = -log_probabilities(scores)[np.arange(len(moves)), moves].mean()
    print(f"Логит: {accuracy(best_moves(scores), moves):.1%}, log loss {log_loss:.3f}")
    print(f"Случайный не смертельный ход: {accuracy(best_moves(-dead), moves):.1%}")
    for name, feature in [("макс. простор", "space_log"), ("макс. территория", "terr_share")]:
        best = best_moves(np.where(safe, positions[:, :, FI[feature]], -np.inf))
        print(f"Безопасный ход, {name}: {accuracy(best, moves):.1%}")


def save_model(path, weights, positions, games):
    path.parent.mkdir(parents=True, exist_ok=True)
    model = {
        "features": FEATURES,
        "weights": weights.tolist(),
        "lam": LAM,
        "trained_on": f"{len(positions)} ходов соперников из {games} игр Arena, без таймаутов",
    }
    temporary = None
    try:
        with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as stream:
            temporary = Path(stream.name)
            json.dump(model, stream, ensure_ascii=False, indent=1)
            stream.write("\n")
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path, nargs="?", default=DEFAULT_DATASET)
    parser.add_argument("--out", type=Path, default=DEFAULT_MODEL)
    parser.add_argument("--folds", type=int, default=5)
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()

    with np.load(args.dataset, allow_pickle=False) as data:
        if data["features"].tolist() != FEATURES:
            parser.error("признаки датасета не совпадают с features.py; пересоберите датасет")
        positions, moves, games = data["X"], data["y"], data["game"]
    if positions.shape != (len(moves), len(DIRS), len(FEATURES)) or games.shape != moves.shape:
        parser.error("неверный размер датасета")
    total_games = np.unique(games).size
    if not 2 <= args.folds <= total_games:
        parser.error("--folds должен быть не меньше 2 и не больше числа игр")
    if args.seed < 0:
        parser.error("--seed не может быть отрицательным")

    scores = validate(positions, moves, games, args.folds, args.seed)
    print_accuracy(positions, moves, scores)
    save_model(args.out, fit(positions, moves), positions, total_games)
    print(f"Модель: {args.out}")


if __name__ == "__main__":
    main()

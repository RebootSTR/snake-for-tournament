"""Обновить автономный график в docs/arena-history.html по завершённым матчам.

python3 scripts/analysis/arena_history.py games/<серия> --version <SHA> --variant "База"
python3 scripts/analysis/arena_history.py games/<серия>   # повторный импорт после продолжения
python3 scripts/analysis/arena_history.py --refresh       # пересчитать все местные серии

При одинаковых --version и --variant график объединяет запуски в один столбец.
Укажите --expected для серий, рассчитанных на другое число игр (по умолчанию 20), и --note для
подробностей о настройках или проверке публикации. Подробные записи остаются в games/.
"""
import argparse
from datetime import datetime
import fcntl
import json
from pathlib import Path
from tempfile import NamedTemporaryFile
from uuid import UUID


ROOT = Path(__file__).resolve().parents[2]
CHART = ROOT / "docs" / "arena-history.html"
DATA_TAG = '<script type="application/json" id="arena-data">'
OUR_NAMES = {"FatTastySnakie", "FatTastySnakie-Local"}


def outcomes(game):
    """По одному исходу на пройденный этап. При совместной гибели оба проиграли."""
    if (game["status"] != "finished" or game["game_type"].lower() != "standard"
            or game["board"] != "11x11" or not game["frames"]):
        raise ValueError(f"{game['id']} — нужна завершённая игра Standard 11×11")
    first = game["frames"][0]["Snakes"]
    own = [s["ID"] for s in first if s["Name"] in OUR_NAMES]
    alive = {s["ID"] for s in first}
    if len(own) != 1 or len(first) not in (2, 4) or len(alive) != len(first):
        raise ValueError(f"{game['id']} — ожидаются наша змейка и один или три соперника")
    result = {}
    for turn, frame in enumerate(game["frames"]):
        current = {s["ID"] for s in frame["Snakes"] if s["Death"] is None}
        if frame["Turn"] != turn or not current <= alive or (turn == 0 and current != alive):
            raise ValueError(f"{game['id']} — ошибка в кадре {turn}")
        if current != alive and own[0] in alive:
            result[len(alive) - 1] = own[0] in current
        alive = current
    if len(alive) > 1:
        raise ValueError(f"{game['id']} — отсутствует финальный кадр")
    return result, own[0] in alive


def read_series(folder):
    # В details/ могут быть пробные матчи. Состав серии задаёт только results.jsonl.
    games = set()
    start = None
    victories = 0
    stages = {"3": [0, 0], "2": [0, 0], "1": [0, 0]}
    for line in (folder / "results.jsonl").read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        game_id = str(UUID(json.loads(line)["id"]))
        if game_id in games:
            continue
        path = folder / "details" / f"{game_id}.json"
        game = json.loads(path.read_text(encoding="utf-8"))
        if game["id"] != game_id:
            raise ValueError(f"{path} — неверный идентификатор матча")
        phases, won = outcomes(game)
        for opponents, advanced in phases.items():
            stages[str(opponents)][0 if advanced else 1] += 1
        victories += won
        games.add(game_id)
        created = datetime.fromisoformat(game["created_at"].replace("Z", "+00:00"))
        start = min(start, created) if start else created
    if not games:
        raise ValueError(f"{folder} — нет завершённых матчей")
    return {"start": start.isoformat(), "victories": victories, "stages": stages, "ids": sorted(games)}


def update(series, folder, args):
    source = folder.resolve().relative_to(ROOT / "games").as_posix()
    previous = series.get(source, {})
    version = args.version or previous.get("version")
    variant = args.variant or previous.get("variant")
    if not version or not variant:
        raise ValueError("Для новой серии задайте --version и --variant")
    expected = args.expected if args.expected is not None else previous.get("expected", 20)
    stats = read_series(folder)
    games = set(stats["ids"])
    if len(games) > expected:
        raise ValueError(f"{source} — больше {expected} матчей, проверьте --expected")
    if not games.issuperset(previous.get("ids", [])):
        raise ValueError(f"{source} — ранее импортированные матчи исчезли из списка")
    for other, entry in series.items():
        if other != source and not games.isdisjoint(entry["ids"]):
            raise ValueError(f"{source} и {other} — пересекающиеся списки матчей")
    series[source] = {
        "version": version,
        "variant": variant,
        "note": args.note if args.note is not None else previous.get("note", ""),
        "expected": expected,
        **stats,
    }
    print(f"{source} · {len(games)}/{expected} игр · {stats['victories']} побед · {stats['stages']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("folder", nargs="?", type=Path)
    choice.add_argument("--refresh", action="store_true")
    parser.add_argument("--version")
    parser.add_argument("--variant")
    parser.add_argument("--expected", type=int)
    parser.add_argument("--note")
    args = parser.parse_args()
    if args.refresh and any(x is not None for x in (args.version, args.variant, args.expected, args.note)):
        parser.error("--refresh использует сохранённые метки серий")

    # Один писатель даже при параллельном завершении двух серий. Сам HTML заменяется атомарно.
    with Path(__file__).open() as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        original = CHART.read_text(encoding="utf-8")
        head, data = original.split(DATA_TAG)
        payload, tail = data.split("</script>", 1)
        series = json.loads(payload)
        if args.refresh:
            for source in series:
                update(series, ROOT / "games" / source, args)
        else:
            update(series, args.folder, args)
        ordered = sorted(series, key=lambda source: (series[source]["start"], source))
        lines = []
        for source in ordered:
            key = json.dumps(source, ensure_ascii=False)
            row = json.dumps(series[source], ensure_ascii=False, separators=(",", ":"))
            lines.append(f"  {key}: {row}")
        # Метки могут содержать произвольный текст, включая закрывающий тег script.
        encoded = ",\n".join(lines).replace("<", "\\u003c")
        html = head + DATA_TAG + "\n{\n" + encoded + "\n}\n</script>" + tail
        if html != original:
            with NamedTemporaryFile("w", dir=CHART.parent, encoding="utf-8", delete=False) as file:
                file.write(html)
            path = Path(file.name)
            path.chmod(CHART.stat().st_mode)
            path.replace(CHART)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError) as exc:
        raise SystemExit(f"arena_history: {exc}") from exc

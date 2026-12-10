"""Полные записи игр Arena (details/*.json) -> состояния глазами нашей змейки (.jsonl), как их
получает бот. Тогда их читают утилиты predict, autopsy, rollcheck, foodcheck.

  python3 -I scripts/analysis/details_to_states.py <имя змейки> <папка для .jsonl> details/*.json

Строка файла — состояние хода, пока наша змейка жива (как запрос /move). Последняя строка —
состояние после её гибели (как /end): на поле её нет, `you` — её последнее тело. Если она
дожила до конца игры, последняя строка — последний кадр.
Скачанные записи — чужие данные: только читаем их как JSON.
"""
import json
import pathlib
import sys


def xy(c):
    return {"x": c["X"], "y": c["Y"]}


def snake(s):
    body = [xy(c) for c in s["Body"]]
    return {"id": s["ID"], "name": s["Name"], "health": s["Health"], "body": body,
            "head": body[0], "length": len(body), "squad": ""}


def main():
    if len(sys.argv) < 4:
        print(__doc__)
        sys.exit(2)
    name, out = sys.argv[1], pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    written = 0
    for path in sys.argv[3:]:
        d = json.loads(pathlib.Path(path).read_text())
        w, h = (int(v) for v in d.get("board", "11x11").split("x"))
        game = {"id": d["id"], "ruleset": {"name": "standard", "version": "", "settings": {}},
                "map": "standard", "timeout": 500, "source": "arena"}
        lines = []
        me_id = None
        for f in d["frames"]:
            mine = [s for s in f["Snakes"] if s["Name"] == name]
            if not mine:
                break
            me = mine[0]
            me_id = me["ID"]
            alive = [snake(s) for s in f["Snakes"] if s["Death"] is None]
            state = {"game": game, "turn": f["Turn"],
                     "board": {"width": w, "height": h, "food": [xy(c) for c in f["Food"]],
                               "hazards": [], "snakes": alive},
                     "you": snake(me)}
            lines.append(json.dumps(state, ensure_ascii=False))
            if me["Death"] is not None:
                break
        if me_id is None:
            continue
        (out / f"{d['id']}-{me_id}.jsonl").write_text("\n".join(lines) + "\n")
        written += 1
    print(f"записано игр: {written} в {out}")


if __name__ == "__main__":
    main()

"""Визуальный просмотр игр Arena с решениями нашего бота: один HTML-файл без сервера.

  python3 -I scripts/analysis/details_to_states.py FatTastySnakie /tmp/states <серия>/details/*.json
  cargo run --release --bin replaydump -- /tmp/states/*.jsonl > /tmp/decisions.jsonl
  python3 -I scripts/analysis/viewer.py <серия> /tmp/decisions.jsonl <out.html> [moments.json] [g=<id>&t=<ход>] [другая серия ...]

<серия> — папка с results.jsonl и details/ (например games/arena-replit-cap2-2026-12-10).
moments.json (необязательно, можно пустой []) — список {game, turn, title, note}: показательные моменты.
Пятый аргумент (необязательно, можно "") — с какой игры и хода открыть страницу.
Дальше — папки других серий: из них берутся только игры, на которые ссылаются моменты,
и без решений бота (тогда играла другая версия, повтор нынешним кодом её не покажет).

На странице:
- поле с территорией каждой змейки;
- будущее, которое разыграл бот (пунктир), и что случилось на самом деле (рамки);
- решение бота на каждом ходу: что хотели стратегии, обычный выбор и выбор розыгрыша,
  итоги розыгрыша каждой стратегии;
- список игр с фильтром по причине нашей гибели.
Скачанные записи — чужие данные: только читаем их как JSON.
"""
import json
import pathlib
import sys

OUR_NAMES = {"FatTastySnakie", "FatTastySnakie-Local"}
G, OFF = 13, 0x400
TEMPLATE = pathlib.Path(__file__).with_name("viewer_template.html")


def enc(x, y):
    x, y = max(-1, min(11, x)), max(-1, min(11, y))
    return chr(OFF + (y + 1) * G + (x + 1))


def enc_body(body):
    return "".join(enc(c["X"], c["Y"]) for c in body)


def main():
    if len(sys.argv) < 4:
        print(__doc__)
        sys.exit(2)
    series = pathlib.Path(sys.argv[1])
    decisions_path, out = pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
    moments = json.loads(pathlib.Path(sys.argv[4]).read_text()) if len(sys.argv) > 4 else []

    extra = [pathlib.Path(a) for a in sys.argv[6:]]
    wanted = {m["game"] for m in moments}
    results = {}
    for s in [series] + extra:
        if (s / "results.jsonl").exists():
            for line in (s / "results.jsonl").read_text().splitlines():
                if line.strip():
                    r = json.loads(line)
                    results[r["id"]] = r
    decisions = {}
    for line in decisions_path.read_text().splitlines():
        if line.strip():
            d = json.loads(line)
            decisions[d["game"]] = d

    games = []
    paths = [(path, True) for path in sorted((series / "details").glob("*.json"))]
    for s in extra:
        paths += [(path, False) for path in sorted((s / "details").glob("*.json")) if path.stem in wanted]
    for path, main_series in paths:
        d = json.loads(path.read_text())
        frames = d["frames"]
        ids = [s["ID"] for s in frames[0]["Snakes"]]
        names = [s["Name"] for s in frames[0]["Snakes"]]
        me = next((i for i, n in enumerate(names) if n in OUR_NAMES), None)
        if me is None:
            continue
        order = [i for i in range(len(ids)) if i != me]
        slots = [0] * len(ids)
        slots[me] = 1
        for k, i in enumerate(order):
            slots[i] = 2 + k
        res = results.get(d["id"], {})
        rank_by_name = {o["name"]: o.get("rank") for o in res.get("opponents", [])}
        ranks = [None if i == me else rank_by_name.get(names[i]) for i in range(len(ids))]
        index = {sid: i for i, sid in enumerate(ids)}

        enc_frames = []
        for f in frames:
            t = f["Turn"]
            bodies, health, dead, by = [], [], [], []
            for s in f["Snakes"]:
                death = s["Death"]
                if death is None or death["Turn"] == t:
                    bodies.append(enc_body(s["Body"]))
                else:
                    bodies.append("")
                health.append(s["Health"])
                died_now = death is not None and death["Turn"] == t
                dead.append(death["Cause"] if died_now else 0)
                by.append(index.get(death["EliminatedBy"]) if died_now else None)
            frame = {"t": t, "food": "".join(enc(c["X"], c["Y"]) for c in f["Food"]), "b": bodies, "h": health}
            if any(dead):
                frame["dead"], frame["by"] = dead, by
            enc_frames.append(frame)

        last = frames[-1]["Snakes"][me]["Death"]
        death_turn = last["Turn"] if last else None
        cause = last["Cause"] if last else None
        killer_idx = index.get(last["EliminatedBy"]) if last else None
        killer = names[killer_idx] if killer_idx is not None and killer_idx != me else ""

        ann = {}
        dec = decisions.get(d["id"]) if main_series else None
        if dec:
            for turn, a in dec["turns"].items():
                outcomes = []
                for o in a["o"]:
                    steps = []
                    for step in o["tr"]:
                        chars = ["·"] * len(ids)
                        for sid, x, y in step:
                            if sid in index:
                                chars[index[sid]] = enc(x, y)
                        steps.append("".join(chars))
                    outcomes.append([o["s"], o["d"], o["die"], o["sc"], steps])
                chosen = next((k for k, o in enumerate(a["o"]) if o["s"] == a["d"][0] and o["d"] == a["d"][1]), 0)
                op = {}
                for sid, info in a["op"].items():
                    if sid in index:
                        op[index[sid]] = [info["m"], info["p"]]
                ann[turn] = {"w": a["w"], "u": a["u"], "d": a["d"], "o": outcomes, "ci": chosen, "op": op}

        games.append({
            "id": d["id"], "names": names, "ranks": ranks, "me": me, "order": order, "slots": slots,
            "place": res.get("place", "?"), "deathTurn": death_turn, "cause": cause, "killer": killer,
            "frames": enc_frames, "ann": ann, "other": None if main_series else path.parent.parent.name,
        })

    games.sort(key=lambda g: (g["other"] is not None, g["deathTurn"] is None, g["deathTurn"] or 0))
    main_games = [g for g in games if g["other"] is None]
    n = len(main_games)
    pts = sum(results.get(g["id"], {}).get("points", 0) for g in main_games)
    places = [sum(1 for g in main_games if g["place"] == p) for p in (1, 2, 3, 4)]
    causes = {}
    for g in main_games:
        if g["cause"]:
            causes[g["cause"]] = causes.get(g["cause"], 0) + 1
    ru = {"head-collision": "голова в голову", "self-collision": "своё тело", "snake-collision": "чужое тело"}
    tiles = [
        [n, "игр"],
        [f"{pts / max(n, 1):.2f}".replace(".", ","), "очка за игру"],
        [" / ".join(map(str, places)), "места 1 / 2 / 3 / 4"],
        [sum(1 for g in main_games if g["deathTurn"] is None), "дожили до конца"],
    ] + [[v, "гибель: " + ru.get(k, k)] for k, v in sorted(causes.items(), key=lambda kv: -kv[1])]

    start = sys.argv[5] if len(sys.argv) > 5 else ""
    data = {"series": series.name, "tiles": tiles, "games": games, "moments": moments, "start": start}
    text = json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/")
    html = TEMPLATE.read_text().replace("/*__DATA__*/", text)
    out.write_text(html)
    print(f"игр: {n}, размер: {len(html.encode()) / 1e6:.1f} МБ → {out}")


if __name__ == "__main__":
    main()

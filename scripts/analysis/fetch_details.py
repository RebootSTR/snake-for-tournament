"""Скачать полные записи игр серии с Arena: GET /api/games/{id}/details -> games/arena/details/.

  python3 -I scripts/analysis/fetch_details.py <файл с токеном> [results.jsonl] [папка]

Токен читается из файла и никуда не выводится. Уже скачанные игры пропускаются.
Между запросами пауза 1 с, при HTTP 429 соблюдается Retry-After.
"""
import json, sys, time, urllib.request, urllib.error, pathlib
tok = open(sys.argv[1]).read().strip()
root = pathlib.Path(__file__).resolve().parents[2] / "games" / "arena"
results = sys.argv[2] if len(sys.argv) > 2 else root / "results.jsonl"
out = pathlib.Path(sys.argv[3]) if len(sys.argv) > 3 else root / "details"
out.mkdir(parents=True, exist_ok=True)
ids = [json.loads(l)["id"] for l in open(results)]
ok = skip = 0
for gid in ids:
    path = out / f"{gid}.json"
    if path.exists():
        skip += 1; continue
    for attempt in range(5):
        req = urllib.request.Request(f"https://arena.battlesnake.com/api/games/{gid}/details",
            headers={"Authorization": f"Bearer {tok}", "User-Agent": "snake-battle-analysis"})
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                path.write_bytes(r.read()); ok += 1; break
        except urllib.error.HTTPError as e:
            if e.code == 429:
                wait = int(e.headers.get("Retry-After", "30")); print("429, жду", wait, flush=True); time.sleep(wait)
            else:
                print(gid, "HTTP", e.code, flush=True); break
    time.sleep(1)
print(f"скачано {ok}, уже было {skip}, всего файлов {len(list(out.glob('*.json')))}")

"""Доступ к API Arena и настройкам FatTastySnakie через Связку ключей macOS.

python3 -I scripts/arena_access.py check
python3 -I scripts/arena_access.py save arena
python3 -I scripts/arena_access.py save replit

Ни одна команда не печатает секрет. Перед заменой ключа проверяется его назначение.
"""
import argparse
import getpass
import hmac
import json
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.request

ACCOUNT = "FatTastySnakie"
BOT = "https://snake-for-tournament.replit.app"
ARENA = "https://arena.battlesnake.com"
SERVICES = {"arena": "snake-battle.arena", "replit": "snake-battle.replit"}
SECURITY = "/usr/bin/security"


def read(service):
    proc = subprocess.run([SECURITY, "find-generic-password", "-s", SERVICES[service],
                           "-a", ACCOUNT, "-w"], stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    if proc.returncode or not proc.stdout.strip():
        raise RuntimeError(f"{service} — ключ недоступен в Связке ключей ({proc.returncode})")
    return proc.stdout.strip().decode("ascii")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def verify(service, token):
    if not re.fullmatch(r"[a-zA-Z0-9._~+/:=-]+", token):
        raise ValueError(f"{service} — ожидается один токен без префикса Bearer")
    url = ARENA + "/api/snakes" if service == "arena" else BOT + "/admin/settings"
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + token,
                                                 "User-Agent": "snake-battle-series/1.0"})
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=15) as result:
            data = json.load(result)
    except urllib.error.HTTPError as error:
        raise RuntimeError(f"{service} — HTTP {error.code}") from None
    if service == "arena":
        matches = [s for s in data if s["name"] == ACCOUNT and s["retired_at"] is None
                   and (s.get("url") or "").rstrip("/") == BOT]
        if len(matches) != 1:
            raise RuntimeError("Arena — проверьте доступ к змейке и snake.url.read")
        return {"snake": ACCOUNT, "url": BOT}
    cfg = data["settings"]
    return {"revision": data["revision"], "safety": cfg["safety"],
            "duel_pressure": cfg["squeeze"].get("duel_pressure")}


def save(service, token):
    status = verify(service, token)
    # Передаём данные утилите через закрытый канал stdin. В аргументах
    # процесса, истории оболочки и файлах проекта значения не появляются.
    command = (f"add-generic-password -U -a {ACCOUNT} -s {SERVICES[service]} "
               f"-X {token.encode('ascii').hex()}\n")
    subprocess.run([SECURITY, "-i"], input=command.encode("ascii"), check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not hmac.compare_digest(token, read(service)):
        raise RuntimeError(f"{service} — проверка записи в Связку ключей не прошла")
    return status


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check", "save"])
    parser.add_argument("service", nargs="?", choices=SERVICES)
    parser.add_argument("--file", type=Path, help="временный файл защищённого ввода")
    args = parser.parse_args()
    if args.action == "save":
        if not args.service:
            parser.error("укажите arena или replit")
        if not args.file and not sys.stdin.isatty():
            parser.error("нужен терминал или --file")
        raw = args.file.read_text() if args.file else getpass.getpass("Токен: ")
        print("Сохранено и проверено", args.service, save(args.service, raw.strip()))
    else:
        for service in [args.service] if args.service else SERVICES:
            print(service, verify(service, read(service)))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error) if isinstance(error, RuntimeError)
                         else f"Не удалось проверить доступ ({type(error).__name__})") from None

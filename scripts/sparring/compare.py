"""Сравнить A и B против модели в Standard 11×11. Переменные: docs/sparring.md."""

import argparse
import asyncio
import os
import signal
import socket
import sys
import time
from contextlib import suppress
from itertools import product
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))  # Явные локальные импорты для python -I.
from results import GameTrace, print_summary
from sparring_server import DEFAULT_MODEL, load_weights

ROOT = HERE.parents[1]
SIDES = ("A", "B")
FORMATS = {"team": (2, 2), "duel": (1, 1), "four": (1, 3)}


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("games", type=int, nargs="?", default=1500,
                        help="игр на конфигурацию (по умолчанию 1500)")
    args = parser.parse_args()
    args.mode = os.getenv("MODE", "four")
    if args.mode not in FORMATS:
        parser.error("MODE должен быть team, four или duel")
    try:
        args.jobs = int(os.getenv("JOBS", "5"))
        args.seed = int(os.getenv("SEED", "1"))
        args.timeout = int(os.getenv("TIMEOUT", "500"))
        args.bot_ports = {side: int(os.getenv(f"PORT_{side}", str(9400 + i)))
                          for i, side in enumerate(SIDES)}
        first_opponent = int(os.getenv("PORT_OPP", "9410"))
    except ValueError:
        parser.error("JOBS, SEED, TIMEOUT и порты должны быть целыми числами")
    if min(args.games, args.jobs, args.timeout) <= 0:
        parser.error("число игр, JOBS и TIMEOUT должны быть положительными")

    own_count, opponent_count = FORMATS[args.mode]
    args.ours = [f"us-{i + 1}" for i in range(own_count)]
    args.opponents = [f"opp-{i + 1}" for i in range(opponent_count)]
    args.jobs = min(args.jobs, 2 * args.games)
    model_ports = opponent_count if args.mode == "four" else args.jobs
    if not 1 <= first_opponent <= 65536 - model_ports:
        parser.error("порты соперников должны быть в диапазоне 1–65535")
    args.opponent_ports = range(first_opponent, first_opponent + model_ports)
    ports = [*args.bot_ports.values(), *args.opponent_ports]
    if len(set(ports)) != len(ports) or not all(1 <= port <= 65535 for port in ports):
        parser.error("порты A, B и соперников должны быть разными и в диапазоне 1–65535")
    args.bins = {side: Path(os.getenv(f"BIN_{side}") or "target/release/snake-battle").resolve()
                 for side in SIDES}
    for binary in args.bins.values():
        if not binary.is_file() or not os.access(binary, os.X_OK):
            parser.error(f"нет исполняемого файла {binary}")
    args.model = Path(os.getenv("MODEL") or DEFAULT_MODEL).resolve()
    try:
        load_weights(args.model)
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.error(f"не удалось загрузить модель {args.model}: {error}")
    return args


def bot_env(side, port, ours):
    env = dict(os.environ, PORT=str(port), SNAKE_TEAM=",".join(ours) if len(ours) > 1 else "",
               RUST_LOG="warn")
    env.pop("DATABASE_URL", None)
    env.pop("SNAKE_SETTINGS_TOKEN", None)
    for setting in ("SET", "SETTINGS", "STRATEGIES", "FORECAST"):
        env[f"SNAKE_{setting}"] = os.getenv(f"{side}_{setting}", "")
    return env


def check_ports(ports):
    for port in ports:
        with socket.socket() as sock:
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                sock.bind(("127.0.0.1", port))
            except OSError as error:
                raise RuntimeError(f"не удаётся занять порт {port}: {error}") from error


async def wait_ready(port, process):
    async def get_status():
        reader, writer = await asyncio.open_connection("127.0.0.1", port)
        try:
            writer.write(b"GET / HTTP/1.0\r\n\r\n")
            return await reader.readline()
        finally:
            writer.close()

    for _ in range(50):
        if process.returncode is not None:
            raise RuntimeError(f"сервер на порту {port} завершился (код {process.returncode})")
        try:
            if b" 200 " in await asyncio.wait_for(get_status(), timeout=0.2):
                return
        except (OSError, TimeoutError):
            pass
        await asyncio.sleep(0.1)
    raise RuntimeError(f"сервер на порту {port} не отвечает")


async def play(args, side, index, opponent_ports):
    seed = args.seed * 100000 + index
    cmd = [str(ROOT / "bin/battlesnake"), "play", "--verbose", "-W", "11", "-H", "11",
           "-g", "standard", "-m", "standard", "-t", str(args.timeout), "-r", str(seed)]
    snakes = [(name, args.bot_ports[side]) for name in args.ours]
    snakes.extend(zip(args.opponents, opponent_ports, strict=True))
    offset = seed % len(snakes)
    for name, port in snakes[offset:] + snakes[:offset]:
        cmd += ["-n", name, "-u", f"http://127.0.0.1:{port}"]

    async def read_output(process, trace):
        async for line in process.stdout:
            trace.read_line(line)
        return await process.wait()

    for attempt in range(3):
        trace = GameTrace(args.ours)
        process = await asyncio.create_subprocess_exec(
            *cmd, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT
        )
        try:
            status = await asyncio.wait_for(read_output(process, trace), timeout=600)
            if status == 0:
                return trace.result({name for name, _ in snakes}), attempt
        except (TimeoutError, ValueError) as error:
            detail = str(error) or "игра не закончилась за 600 с"
            raise RuntimeError(f"{side}, seed {seed}: {detail}") from error
        finally:
            if process.returncode is None:
                with suppress(ProcessLookupError):
                    process.kill()
                await process.communicate()
        # Повторяем только сбой GET / до старта: сама партия ещё не началась.
        if not trace.metadata_failed or trace.turn >= 0:
            break
    detail = "; ".join(trace.diagnostics) or f"CLI завершился с кодом {status}"
    raise RuntimeError(f"{side}, seed {seed}: {detail}")


async def stop_service(process):
    with suppress(ProcessLookupError):
        process.terminate()
    try:
        await asyncio.wait_for(process.wait(), timeout=5)
    except TimeoutError:
        with suppress(ProcessLookupError):
            process.kill()
        await process.wait()


async def run_series(args):
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, asyncio.current_task().cancel)
    check_ports([*args.bot_ports.values(), *args.opponent_ports])
    services = {}
    workers = []
    try:
        for side, port in args.bot_ports.items():
            services[port] = await asyncio.create_subprocess_exec(
                str(args.bins[side]), env=bot_env(side, port, args.ours)
            )
        for port in args.opponent_ports:
            services[port] = await asyncio.create_subprocess_exec(
                sys.executable, "-I", "-B", str(HERE / "sparring_server.py"),
                "--port", str(port), "--model", str(args.model)
            )
        await asyncio.gather(*(wait_ready(port, proc) for port, proc in services.items()))

        results = {side: [] for side in SIDES}
        tasks = iter(product(range(args.games), SIDES))
        retries = 0

        async def worker(slot):
            nonlocal retries
            # Пул Go сохраняет до двух соединений на адрес. В four третий
            # соперник на том же порту заставил бы CLI часто открывать новые сокеты.
            ports = (args.opponent_ports if args.mode == "four"
                     else [args.opponent_ports[slot]] * len(args.opponents))
            for index, side in tasks:
                result, attempt = await play(args, side, index, ports)
                results[side].append(result)
                retries += attempt

        start = time.monotonic()
        workers = [asyncio.create_task(worker(slot)) for slot in range(args.jobs)]
        await asyncio.gather(*workers)
        print_summary([results[side] for side in SIDES], args.mode)
        print(f"Время двух серий: {time.monotonic() - start:.1f} с. Повторов до старта: {retries}.")
    finally:
        for worker in workers:
            worker.cancel()
        await asyncio.gather(*workers, return_exceptions=True)
        await asyncio.gather(*(stop_service(proc) for proc in services.values()))


def main():
    args = parse_args()
    print(f"Standard 11×11, {args.mode}: по {args.games} игр, SEED={args.seed}, "
          f"JOBS={args.jobs}, таймаут {args.timeout} мс")
    for side in SIDES:
        settings = os.getenv(f"{side}_SETTINGS") or "settings.toml"
        overrides = os.getenv(f"{side}_SET") or "без переопределений SNAKE_SET"
        print(f"{side}: {args.bins[side]} [{settings}; {overrides}]")
    print(f"Соперник: {args.model}", flush=True)
    try:
        asyncio.run(run_series(args))
    except (RuntimeError, OSError) as error:
        sys.exit(f"спарринг: {error}")
    except (KeyboardInterrupt, asyncio.CancelledError):
        sys.exit(130)


if __name__ == "__main__":
    main()

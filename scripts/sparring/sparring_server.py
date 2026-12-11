"""Локальная HTTP-змейка с моделью сильного соперника (docs/sparring.md)."""

import argparse
import json
import math
import sys
from hashlib import blake2s
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import features

DEFAULT_MODEL = HERE / "models/global.json"


def load_weights(path):
    model = json.loads(path.read_text(encoding="utf-8"))
    weights = model["weights"]
    if model["features"] != features.FEATURES or len(weights) != features.NF:
        raise ValueError(f"{path}: признаки модели не совпадают с features.py")
    if not all(math.isfinite(weight) for weight in weights):
        raise ValueError(f"{path}: веса модели должны быть конечными числами")
    return weights


def choose_move(state, weights):
    board = state["board"]
    snakes = [
        {
            "id": snake["id"],
            "body": [(cell["x"], cell["y"]) for cell in snake["body"]],
            "health": snake["health"],
        }
        for snake in board["snakes"]
    ]
    me = next(i for i, snake in enumerate(snakes) if snake["id"] == state["you"]["id"])
    body = snakes[me]["body"]
    previous = features.dir_of(body[1], body[0]) if len(body) > 1 else None
    food = {features.idx((cell["x"], cell["y"])) for cell in board["food"]}
    moves = features.move_features(snakes, food, me, previous)
    scores = [sum(w * value for w, value in zip(weights, move)) for move in moves]
    best = max(scores)
    options = [i for i, score in enumerate(scores) if score >= best - 1e-9]
    key = f'{state["game"]["id"]}:{state["you"]["name"]}:{state["turn"]}'.encode()
    tie_break = int.from_bytes(blake2s(key, digest_size=4).digest(), "big")
    return features.DIR_NAMES[options[tie_break % len(options)]]


class SparringServer(ThreadingHTTPServer):
    request_queue_size = 64

    def handle_error(self, request, client_address):
        # После /end CLI может обрывать открытое keep-alive-соединение.
        if not isinstance(sys.exc_info()[1], (BrokenPipeError, ConnectionResetError)):
            super().handle_error(request, client_address)


def handler_for(weights):
    class Handler(BaseHTTPRequestHandler):
        # Одно соединение на игру: HTTP/1.0 исчерпывает локальные порты на больших сериях.
        protocol_version = "HTTP/1.1"
        # Отправляем заголовки и тело короткого ответа вместе после do_GET/do_POST.
        wbufsize = 4096
        disable_nagle_algorithm = True

        def log_message(self, *_):
            pass

        def reply(self, result):
            body = json.dumps(result).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            self.reply({"apiversion": "1", "author": "opponent-model", "color": "#555555"})

        def do_POST(self):
            size = int(self.headers.get("Content-Length", 0))
            body = self.rfile.read(size)
            result = {"move": choose_move(json.loads(body), weights)} if self.path == "/move" else {}
            self.reply(result)

    return Handler


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--model", type=Path, default=DEFAULT_MODEL)
    args = parser.parse_args()
    with SparringServer(("127.0.0.1", args.port), handler_for(load_weights(args.model))) as server:
        server.serve_forever()


if __name__ == "__main__":
    main()

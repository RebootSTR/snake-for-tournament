"""Места и причины выбывания из журнала локального CLI Battlesnake v1.2.3."""

import json
import re
from collections import Counter, deque
from dataclasses import dataclass

POINTS = (2, 1, 0, 0)
TURN = re.compile(rb"INFO \S+ Turn: (\d+), Snakes Alive: \[(.*?)\],")
ENDPOINT = rb"DEBUG \S+ POST http://127\.0\.0\.1:\d+/"
START_END = re.compile(ENDPOINT + rb"(start|end): ")
MOVE = re.compile(ENDPOINT + rb"move: ")


def outside(head, board):
    return not (0 <= head["x"] < board["width"] and 0 <= head["y"] < board["height"])


def death_cause(snake, others, board):
    """Причина по телам после последнего хода; порядок проверок как в src/sim.rs."""
    head = snake["head"]
    if snake["health"] <= 0:
        return "голод"
    if outside(head, board):
        return "стена"
    if head in snake["body"][1:]:
        return "своё тело"
    # Выбывшие от голода и стены уже не мешают остальным.
    standing = [s for s in others if s["health"] > 0 and not outside(s["head"], board)]
    if any(head in s["body"][1:] for s in standing):
        return "чужое тело"
    if any(head == s["head"] and snake["length"] <= s["length"] for s in standing):
        return "голова в голову"
    return "не определена"


@dataclass(frozen=True)
class Result:
    place: int
    out_turn: int
    game_turn: int
    food: int
    cause: str | None
    won: bool
    draw: bool


class GameTrace:
    def __init__(self, ours):
        self.ours = ours
        self.turn = -1
        self.last_alive = {}
        self.start_lengths = {}
        self.ends = {}
        self.final_board = None
        self.after_death = {}
        self.completed = False
        self.metadata_failed = False
        self.diagnostics = deque(maxlen=3)

    def read_line(self, line):
        if line.startswith(b"INFO "):
            if match := TURN.match(line):
                self.turn = int(match[1])
                names = match[2].decode().split(", ") if match[2] else []
                for name in names:
                    self.last_alive[name] = self.turn
            elif b"Game completed after" in line:
                self.completed = True
        elif line.startswith(b"DEBUG "):
            if match := START_END.match(line):
                state = json.loads(line[match.end():])
                snake = state["you"]
                if match[1] == b"end":
                    self.ends[snake["name"]] = snake
                    self.final_board = state["board"]
                elif snake["name"] in self.ours:
                    self.start_lengths[snake["name"]] = snake["length"]
            # /end присылают всем только в конце игры. Если игра продолжилась без нас,
            # берём поле первого хода после нашей гибели из запроса к живому сопернику.
            elif match := MOVE.match(line):
                just_died = [
                    name for name in self.ours if name not in self.after_death
                    and self.turn == self.last_alive.get(name, -2) + 1
                ]
                if just_died:
                    board = json.loads(line[match.end():])["board"]
                    self.after_death.update(dict.fromkeys(just_died, board))
        elif line.startswith((b"WARN ", b"ERROR ")):
            self.diagnostics.append(line[:400].decode(errors="replace").strip())
            self.metadata_failed |= b"Error getting snake metadata:" in line

    def result(self, names):
        if (not self.completed or self.start_lengths.keys() != set(self.ours) or self.final_board is None
                or set(self.last_alive) != names or set(self.ends) != names):
            raise ValueError("неполный журнал игры CLI")

        alive = {snake["name"] for snake in self.final_board["snakes"]}
        # Число змеек с рангом не хуже нашего — последнее место среди равных.
        ranks = {
            name: (name in alive, last_turn, self.ends[name]["length"])
            for name, last_turn in self.last_alive.items()
        }
        return [self.snake_result(name, alive, ranks) for name in self.ours]

    def snake_result(self, name, alive, ranks):
        own_last_turn = self.last_alive[name]
        own_end = self.ends[name]
        won = name in alive
        place = sum(rank >= ranks[name] for rank in ranks.values())
        out_turn = own_last_turn
        cause = None
        if not won:
            out_turn += 1
            if name not in self.after_death and self.turn != out_turn:
                raise ValueError("нет кадра после нашего выбывания")
            board = self.after_death.get(name, self.final_board)
            simultaneous = [
                self.ends[other] for other, last_turn in self.last_alive.items()
                if other != name and other not in alive and last_turn == own_last_turn
            ]
            cause = death_cause(own_end, board["snakes"] + simultaneous, board)

        return Result(place, out_turn, self.turn, own_end["length"] - self.start_lengths[name],
                      cause, won, not alive)


def number(value):
    return f"{value:.2f}".replace(".", ",")


def percent(count, total):
    if not total:
        return "—"
    return f"{100 * count / total:.1f}".replace(".", ",") + "%"


def four_round_chance(places, total, threshold):
    probs = (1 - (places[1] + places[2]) / total, places[2] / total, places[1] / total)
    scores = {0: 1.0}
    for _ in range(4):
        next_round = Counter()
        for score, chance in scores.items():
            for points, probability in enumerate(probs):
                next_round[score + points] += chance * probability
        scores = next_round
    return sum(chance for score, chance in scores.items() if score >= threshold)


def print_summary(series, mode):
    def row(label, values):
        print(f"{label:<38}" + "".join(f"{value:>12}" for value in values))

    results = [[snake for game in side for snake in game] for side in series]
    totals = [len(side) for side in results]
    places = [Counter(r.place for r in side) for side in results]
    deaths = [Counter(r.cause for r in side if r.cause is not None) for side in results]
    print()
    row("", ("A", "B"))
    row("игр", map(len, series))
    means = [sum(POINTS[r.place - 1] for r in side) / len(side) for side in results]
    row("очков у змейки за игру (из 2)", map(number, means))
    for i in range(1, 3 if mode == "duel" else 5):
        row(f"{i}-е место ({POINTS[i - 1]} очк.)",
            (percent(counts[i], total) for counts, total in zip(places, totals)))
    if mode == "duel":
        wins = [sum(r.won for r in side) for side in results]
        draws = [sum(r.draw for r in side) for side in results]
        decided = [games - count for games, count in zip(totals, draws)]
        row("побед / поражений / ничьих", (f"{w}/{n - w}/{d}" for w, n, d in zip(wins, decided, draws)))
        row("доля побед", (percent(w, n) for w, n in zip(wins, totals)))
        row("шанс пройти дуэль без ничьих", (percent(w, n) for w, n in zip(wins, decided)))
        finals = []
        for win, n in zip(wins, decided):
            if n:
                p = win / n
                q = 1 - p
                finals.append(percent(p**3 * (1 + 3 * q + 6 * q**2), 1))
            else:
                finals.append("—")
        row("шанс выиграть финал до 3 побед", finals)
    else:
        row("очков у змейки за 4 тура", (number(4 * mean) for mean in means))
        for threshold in (4, 5):
            row(f"шанс набрать {threshold}+ за 4 тура",
                (percent(four_round_chance(p, n, threshold), 1) for p, n in zip(places, totals)))

    row("средний ход до выбывания или победы", (
        number(sum(r.out_turn for r in side) / len(side)) for side in results
    ))
    row("средняя длина игры", (number(sum(r.game_turn for r in side) / len(side)) for side in results))
    row("еды на 100 ходов", (
        number(100 * sum(r.food for r in side) / max(1, sum(r.out_turn for r in side)))
        for side in results
    ))
    row("причины гибели (из числа выбываний)", (sum(d.values()) for d in deaths))
    for cause in sorted(deaths[0].keys() | deaths[1].keys()):
        row(f"  {cause}", (percent(d[cause], sum(d.values())) for d in deaths))

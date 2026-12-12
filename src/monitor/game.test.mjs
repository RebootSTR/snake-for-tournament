import assert from "node:assert/strict";
import test from "node:test";
import { boardMoves, chosenRollout, predictions, recordEvent, rolloutPaths, totals } from "./game.mjs";

const game = () => ({ frames: [], own: new Set() });
const snake = (id, x, y) => ({ id, head: { x, y } });
const me = snake("me", 1, 2);
const rival = snake("rival", 3, 5);
const moves = ["up", "down", "left", "right"].map((dir) => ({ dir }));
const expected = { moves, forecasts: { rival: [0.1, 0.1, 0.7, 0.1] } };
const state = (turn, snakes, analysis, you = me) => ({ turn, board: { snakes }, analysis, you });

test("one board per turn retains each bot's latest decision, even with late starts", () => {
  const match = game();
  const other = { moves, forecasts: { me: [0.1, 0.1, 0.1, 0.7] } };
  recordEvent(match, "move", state(5, [me, rival], expected));
  recordEvent(match, "move", state(5, [me, rival], other, rival));
  recordEvent(match, "start", state(5, []));
  recordEvent(match, "move", state(5, [me, rival], expected));
  assert.equal(match.frames.length, 1);
  assert.deepEqual(match.frames[0].analyses, new Map([["me", expected], ["rival", other]]));
  recordEvent(match, "end", state(6, [snake("rival", 2, 5)]));
  assert.deepEqual(match.result, { won: true, turns: 6, hits: 1, checked: 1 });
  assert.equal(match.frames.at(-1).analyses.size, 0);
});

test("only final boards count, duplicate ends and late bot IDs revise one result", () => {
  const a = game(), b = game(), live = game();
  recordEvent(live, "move", state(10, [me, rival], expected));
  recordEvent(a, "end", state(20, [rival]));
  assert.equal(a.result.won, false);
  recordEvent(a, "end", state(20, [rival], undefined, rival));
  recordEvent(b, "end", state(30, []));
  recordEvent(b, "end", state(30, []));
  assert.deepEqual(totals([a, b, live]), {
    finished: 2, wins: 1, losses: 1, turns: 50, hits: 0, checked: 0,
  });
});

test("prediction accuracy uses only adjacent turns and observable steps, including late frames", () => {
  const match = game();
  const left = snake("rival", 2, 5);
  recordEvent(match, "move", state(10, [me, rival], expected));
  recordEvent(match, "move", state(12, [me, rival], expected));
  recordEvent(match, "end", state(13, [me]));
  assert.equal(match.result.checked, 0);
  const late = recordEvent(match, "move", state(11, [me, left], expected));
  assert.deepEqual(late, { isLatest: false, insertedAt: 1 });
  assert.deepEqual(match.frames.map((f) => f.turn), [10, 11, 12, 13]);
  assert.deepEqual(match.result, { won: true, turns: 13, hits: 1, checked: 2 });
  const [first, second] = match.frames;
  assert.equal(predictions(first, expected, second)[0].actual, "left");
  assert.equal(predictions(first, expected, state(11, [rival]))[0].actual, undefined);
  assert.equal(predictions(first, expected, state(11, [snake("rival", 4, 6)]))[0].actual, undefined);
});

test("ties use the first maximum in the server's direction order", () => {
  const uniform = { moves, forecasts: { rival: [0.25, 0.25, 0.25, 0.25] } };
  const [row] = predictions(state(0, [rival]), uniform);
  assert.equal(row.dir, "up");
  assert.equal(row.actual, undefined);
});

test("shared targets retain each snake's approach, probability and observed move", () => {
  const us = { ...me, body: [me.head] };
  const other = { ...snake("rival", 3, 2), body: [{ x: 3, y: 2 }] };
  const board = { width: 5, height: 5, snakes: [us, other] };
  const analysis = { ...expected, decision: { dir: "right" } };
  const next = state(2, [snake("rival", 2, 2)]);
  const rows = predictions({ turn: 1, board }, analysis, next);
  const targets = boardMoves(board, me.id, analysis, rows);
  const shared = targets.find((t) => t.x === 2 && t.y === 2);
  assert.deepEqual(shared.moves, [
    { id: "me", dx: 1, dy: 0, own: true, probability: 1, primary: true, actual: false },
    { id: "rival", dx: -1, dy: 0, own: false, probability: .7, primary: true, actual: true },
  ]);
  assert.equal(targets.length, 4);
});

test("the map omits walls and occupied body cells, preserves ties and a vacating tail", () => {
  const other = { ...snake("rival", 0, 1), body: [
    { x: 0, y: 1 }, { x: 0, y: 0 }, { x: 1, y: 0 }, { x: 1, y: 1 },
  ] };
  const board = { width: 3, height: 3, snakes: [other] };
  const analysis = { moves, forecasts: { rival: [.4, .1, .1, .4] } };
  const rows = predictions({ turn: 1, board }, analysis);
  const targets = boardMoves(board, me.id, analysis, rows);
  assert.deepEqual(targets.map(({ x, y }) => [x, y]), [[0, 2], [1, 1]]);
  assert.ok(targets.every(({ moves: [m] }) => m.primary && !m.actual && m.probability === .4));
  other.body.push({ x: 1, y: 1 });
  assert.equal(boardMoves(board, me.id, analysis, rows).length, 1);
});

test("the selected line matches both strategy and direction, including escape checks", () => {
  const rollouts = [
    { strategy: "survive", first: "up", score: 100 },
    { strategy: "usual", first: "left", score: 80 },
    { strategy: "usual", first: "up", score: 60 },
  ];
  assert.equal(chosenRollout({ rollouts, decision: { strategy: "usual", dir: "up" } }), 2);
  assert.equal(chosenRollout({ rollouts, decision: { strategy: "duel_guard", dir: "up" } }), -1);
  assert.equal(chosenRollout({ rollouts: [] }), -1);
  assert.equal(chosenRollout({}), -1);
});

test("steps stop at elimination, keep shared cells and never extend a short rollout", () => {
  const board = { snakes: [me, rival] };
  const line = {
    paths: {
      me: [[2, 2], [2, 3], [2, 4]],
      rival: [[3, 4], [2, 4]],
    },
    died_at: 3,
  };
  const short = rolloutPaths(board, line, 1);
  assert.deepEqual(short.map((p) => p.points), [[{ x: 2, y: 2 }], [{ x: 3, y: 4 }]]);
  const [ours, theirs] = rolloutPaths(board, line, 5);
  assert.deepEqual(ours.head, me.head);
  assert.deepEqual(ours.points, [{ x: 2, y: 2 }, { x: 2, y: 3 }, { x: 2, y: 4 }]);
  assert.deepEqual(theirs.points, [{ x: 3, y: 4 }, { x: 2, y: 4 }]);
});

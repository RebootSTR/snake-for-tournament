//! Модели поведения: «куда пошла бы змейка, если бы играла так».
//!
//! Пока модели собраны из наших стратегий: змейку ставим на место `you` и спрашиваем наш бот
//! с нужным набором стратегий. У каждой такой модели два варианта: змейка не знает напарника
//! (считает всех соперниками) и знает его (как наш бот со списком команды). Плюс «случайный
//! безопасный ход» — с ним сравниваются остальные, когда змейка ни на одну модель не похожа.
//! Модели должны быть дешёвыми: их считают каждый ход для каждой змейки.

use crate::brain;
use crate::context::Context;
use crate::geometry::Direction;
use crate::strategy::{self, Strategy};

use super::Probs;

pub struct Model {
    pub name: &'static str,
    /// Змейка знает своего напарника: модель смотрит на поле со списком её команды.
    pub team_aware: bool,
    kind: Kind,
}

enum Kind {
    /// Ход нашего бота с этим набором стратегий.
    Strategies(Vec<Box<dyn Strategy>>),
    /// Случайный ход среди не смертельных.
    Random,
}

/// Что предсказала модель.
#[derive(Debug, Clone, PartialEq)]
pub enum Guess {
    /// Один ход. Насколько модель в нём уверена, задаётся при пересчёте в вероятности.
    Move(Direction),
    /// Готовое распределение по ходам.
    Spread(Probs),
}

impl Guess {
    /// Вероятности четырёх ходов. `eps` — вероятность, что змейка сделает не названный ход.
    pub fn probs(&self, eps: f64) -> Probs {
        match self {
            Guess::Move(dir) => {
                Direction::ALL.map(|d| if d == *dir { 1.0 - eps } else { eps / 3.0 })
            }
            Guess::Spread(p) => *p,
        }
    }
}

impl Model {
    /// Куда пошла бы змейка `ctx.me`.
    pub fn guess(&self, ctx: &Context) -> Guess {
        match &self.kind {
            Kind::Strategies(set) => Guess::Move(brain::decide(ctx, set).dir),
            Kind::Random => {
                let n = ctx.legal_moves().count();
                if n == 0 {
                    return Guess::Spread([0.25; 4]);
                }
                let p = 1.0 / n as f64;
                Guess::Spread(ctx.moves.each_ref().map(|m| if m.legal { p } else { 0.0 }))
            }
        }
    }

    /// Модель называет один ход. У «случайной» самого вероятного хода нет.
    pub fn is_deterministic(&self) -> bool {
        matches!(self.kind, Kind::Strategies(_))
    }
}

/// Все модели, **от простой к сложной**. Порядок важен: пока модели предсказывают одно и то же,
/// их веса совпадают точно, и лидером считается первая из них. Так из равных выигрывает
/// самое простое объяснение. Например, `hunt` совпадает с `survive`, пока охота не включилась,
/// а вариант «знает напарника» совпадает с обычным, пока напарник ни на что не влияет.
pub fn library() -> Vec<Model> {
    let sets = [
        ("survive", "survive+team", "survive"),
        ("eat", "eat+team", "eat,survive"),
        ("hunt", "hunt+team", "hunt,survive"),
        ("all", "all+team", "eat,hunt,survive"),
    ];
    let mut models = Vec::new();
    for (name, team_name, strategies) in sets {
        for (name, team_aware) in [(name, false), (team_name, true)] {
            models.push(Model {
                name,
                team_aware,
                kind: Kind::Strategies(
                    strategy::select(Some(strategies))
                        .expect("в библиотеке только известные стратегии"),
                ),
            });
        }
    }
    models.push(Model {
        name: "random",
        team_aware: false,
        kind: Kind::Random,
    });
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn library_builds_and_probabilities_sum_to_one() {
        let gs = state(
            7,
            7,
            snake("me", &[(0, 0), (0, 1), (0, 2)], 90),
            vec![snake("op", &[(5, 5), (5, 6)], 90)],
            &[(3, 3)],
        );
        let ctx = Context::new(&gs, Instant::now());
        let models = library();
        assert_eq!(models.len(), 9);
        assert_eq!(
            models.iter().filter(|m| m.name == "all").count(),
            1,
            "имена уникальны"
        );
        for m in &models {
            let p = m.guess(&ctx).probs(0.15);
            assert!((p.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{}", m.name);
        }
        // Из угла (0,0) с шеей сверху легален только ход вправо.
        let random = models.iter().find(|m| m.name == "random").unwrap();
        assert_eq!(random.guess(&ctx).probs(0.15), [0.0, 0.0, 0.0, 1.0]);
    }
}

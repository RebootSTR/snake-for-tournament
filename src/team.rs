//! Наша команда на групповом этапе турнира (см. `docs/our-tournament.md`).
//!
//! В режиме Standard игра не сообщает, кто напарник: поле `squad` пустое. Поэтому напарника
//! узнаём по имени змейки. Правило игры с напарником («мир») — в `crate::context::Context`:
//! пока на поле есть и враги, и напарники, воюем только с врагами и стараемся не убить своих.
//! Когда враги кончились, мир прекращается, и все оставшиеся становятся соперниками.
//!
//! Сам список имён — `[team] names` в `settings.toml` (заполнить до турнира).
//! Регистр и пробелы по краям не важны. Можно перечислить всю команду, включая нашу змейку:
//! себя бот узнаёт по `id`, а не по имени.

/// Имена змеек нашей команды.
#[derive(Debug, Clone, Default)]
pub struct Team {
    names: Vec<String>,
}

impl Team {
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            names: names
                .into_iter()
                .map(normalize)
                .filter(|n| !n.is_empty())
                .collect(),
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        let name = normalize(name);
        self.names.contains(&name)
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

fn normalize(name: &str) -> String {
    name.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_ignore_case_and_spaces() {
        let team = Team::new([" Viper ", "Кобра", ""]);
        assert_eq!(team.names().len(), 2);
        assert!(team.contains("viper"));
        assert!(team.contains("КОБРА "));
        assert!(!team.contains("python"));
        assert!(!team.contains(""));
    }
}

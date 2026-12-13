# Платформа Arena

## Что это

- **arena.battlesnake.com** — основной сайт Battlesnake с 2026 года. Это полностью переписанная платформа: Rust, Axum, PostgreSQL, встроенный игровой движок. Код открыт: [BattlesnakeOfficial/arena](https://github.com/BattlesnakeOfficial/arena), лицензия MIT.
- Старый **play.battlesnake.com** с 30 ноября 2026 перенаправляет сюда. Аккаунты, змейки и открытые элементы внешнего вида переносятся. Если на play регистрировались по email и паролю, создайте аккаунт с тем же email, и сайт предложит перенос.
- **Кто ведёт проект.** В декабре 2023 Battlesnake «вернули сообществу», с января 2026 инфраструктуру ведёт Corey (coreyja). В футере стоит «© COREYJA LLC». Проект бесплатный, серверы оплачиваются через GitHub Sponsors.
- В октябре 2026 сайт сменил название с «Battlesnake Arena» на просто «Battlesnake», домен остался прежним.
- Правила поведения (Code of Conduct) действуют с июля 2026. Сообщество общается в Discord и GitHub Discussions.

## Разделы сайта

| Раздел | Что там |
|---|---|
| Leaderboards | 4 рейтинговые таблицы, подробнее в [leaderboards.md](leaderboards.md) |
| Tournaments | Список турниров, подробнее в [tournaments.md](tournaments.md) |
| Snakes | Публичные змейки, около 430 штук. После входа любую можно **вызвать на матч** (challenge), это удобно для проверки |
| Players / Rankings | Игроки и общий рейтинг |
| Customizations | Внешний вид змейки (цвет, голова, хвост) |
| Docs | Ссылка на docs.battlesnake.com. Документация местами описывает **старую** платформу |

## Аккаунт и змейка

1. Войдите на сайт (GitHub OAuth, email или passkey). Для турниров **нужен подтверждённый email**.
2. Создайте змейку: имя и URL вашего сервера.
3. Проверьте её вызовом на матч любой публичной змейки.
4. Запишите змейку в рейтинговую таблицу и/или в турнир.

## Значения `game.source` в запросах

`tournament`, `league`, `arena`, `challenge`, `custom`. По этому полю бот может понять, где идёт игра, например чтобы писать подробные логи только в турнире.

## Два разных CLI с одинаковым именем

- **`battlesnake` из BattlesnakeOfficial/rules** (Go) запускает игры локально. Он стоит у нас в `bin/battlesnake`, подробнее в [local-testing.md](local-testing.md).
- **`battlesnake` из BattlesnakeOfficial/arena** (Rust, `cli/`) — клиент REST API Arena с авторизацией по токену: змейки, игры, таблицы. Ставится через `cargo install --locked --path cli`. Мы его не ставили.

## REST API Arena

Передавайте токен в заголовке `Authorization: Bearer <токен>` для запросов к защищённым маршрутам `https://arena.battlesnake.com/api`. `GET /api/me` возвращает профиль при наличии `profile.read`. Для создания игры токену нужно разрешение `games.create`. У аккаунта должен быть связанный GitHub или подтверждённый email. Для защищённых `/api/games/status` и `/api/games/{id}/details` нужно `games.read`. [Исходники API игр](https://github.com/BattlesnakeOfficial/arena/blob/3fc872b36c895e23703470b182b90a95f26cfc28/server/src/routes/api/games.rs), [проверка аккаунта](https://github.com/BattlesnakeOfficial/arena/blob/3fc872b36c895e23703470b182b90a95f26cfc28/server/src/models/user.rs#L283)

| Запрос | Результат |
| --- | --- |
| `GET /api/snakes` | Змейки аккаунта. Для списка нужен `snakes.read`, для поля `url` нужен `snake.url.read` на змейку |
| `POST /api/snakes` | Создаёт змейку из `name` и `url` с разрешением `snakes.create` |
| `PUT /api/snakes/{id}` | Обновляет URL змейки из поля `url` с разрешением `snake.url.write` |
| `GET /api/leaderboards` | Таблицы с UUID, типом игры, размером поля и числом участников |
| `GET /api/leaderboards/{id}/rankings` | До 100 ранжированных участников в `ranked` и участники калибровки в `placement` |
| `POST /api/games` | Создаёт игру и возвращает её UUID и статус |
| `GET /api/games?snake_id={id}` | Список игр змейки |
| `POST /api/games/status` | Статусы для массива `game_ids`, до 500 UUID за запрос |
| `GET /api/games/{id}/details` | Игроки, победитель и кадры. При ничьей за первое место `winner` равен `null` |
| `GET /api/games/{id}/frames?offset=0&limit=100` | Публичные кадры для просмотра матча без токена, до 100 кадров на страницу |
| `GET /api/games/{id}/move-request?turn=&you=` | Публичное восстановление запроса `/move` для хода и ID змейки из кадра |

Для Standard 11×11 передайте в `POST /api/games` JSON с полями `snakes` (массив из 1–4 UUID), `board` со значением `"11x11"` и `game_type` со значением `"standard"`. Чужих публичных змеек можно включать напрямую. Arena проверяет, что каждая змейка доступна аккаунту и активна. В рейтинге могут быть приватные и выведенные из игры змейки. Публичный каталог `/snakes?page=0` позволяет отобрать соперников и исключить помеченных `Retired`. [Проверка состава в исходниках](https://github.com/BattlesnakeOfficial/arena/blob/3fc872b36c895e23703470b182b90a95f26cfc28/server/src/models/battlesnake.rs#L131)

В исходниках лимит создания игр по умолчанию составляет 40 попыток за 10 минут на аккаунт. Веб-форма и REST API используют общий счётчик. При HTTP 429 соблюдайте `Retry-After`. Общие лимиты запросов опубликованы отдельно. [Настройки Arena](https://github.com/BattlesnakeOfficial/arena/blob/3fc872b36c895e23703470b182b90a95f26cfc28/server/src/config.rs#L505), [API & Rate Limits](https://arena.battlesnake.com/rate-limits)

**Сколько игр можно вести сразу.** Ограничение в четыре параллельных матча задавал наш локальный скрипт. 13 декабря 2026 года [снимок статусов](../games/tournament-6f305b3-2026-12-13/six.json) подтвердил шесть одновременных `running` у одной FatTastySnakie на одном URL. Затем [подтвердили 20 одновременных игр](arena-results.md#двадцать-одновременных-дуэлей-на-6f305b3) на той же змейке. Два круга по десять дуэлей можно вести параллельно. При HTTP 429 соблюдаем паузу из `Retry-After`. Верхняя граница сервиса неизвестна. [Создание через API](https://github.com/BattlesnakeOfficial/arena/blob/3fc872b36c895e23703470b182b90a95f26cfc28/server/src/routes/api/games.rs#L181-L203) учитывает аккаунт. Вторая регистрация на том же аккаунте не увеличивает квоту. Две змейки на одном URL используют один сервер.

## Документация docs.battlesnake.com: что устарело

- Раздел про рейтинговые таблицы описывает старую систему: прогон раз в сутки, TrueSkill, шкала 0–10000. На Arena подбор соперников идёт непрерывно, а рейтинг считается по OpenSkill.
- Правила игры, API и формат вебхуков актуальны.

## Источники

- [arena.battlesnake.com](https://arena.battlesnake.com/), [welcome-back](https://arena.battlesnake.com/welcome-back)
- [Battlesnake in 2026 (coreyja)](https://coreyja.com/posts/battlesnake-in-2026), [Stress Testing Arena](https://coreyja.com/posts/arena-stress-testing)
- [README репозитория arena](https://github.com/BattlesnakeOfficial/arena)

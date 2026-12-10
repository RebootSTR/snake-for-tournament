# Хостинг сервера змейки

## Когда что нужно

| Сценарий | Где запускать | Публичный URL |
|---|---|---|
| Тренировки через CLI | Локально, `localhost` | Не нужен |
| Разовые проверки на Arena (вызовы на матч) | Локально + туннель (ngrok и т. п.) или Replit | Нужен |
| Рейтинговые таблицы и **турнир** | Постоянно включённый хостинг (**Replit Reserved VM**) | Нужен |

Предупреждения про «засыпающий» хостинг и задержки касаются **только игр на Arena**: там облачный движок сам обращается по нашему URL. При локальных прогонах всё работает на localhost.

## Наш план

1. Разрабатываем и тренируемся локально через CLI (см. [local-testing.md](local-testing.md)).
2. Для регулярных обновлений заводим приватный GitHub-репозиторий и настраиваем проверки в GitHub Actions.
3. Проверенную версию публикуем на **Replit Reserved VM** между играми.

## Локально + туннель: `scripts/arena.sh` (проверено 2026-12-09)

Для игр на Arena с бота на своём компьютере:

```sh
scripts/arena.sh
```

- Скрипт собирает и запускает бота, открывает туннель **Cloudflare Quick Tunnel** (`cloudflared`, ставится `brew install cloudflared`, регистрация не нужна) и печатает адрес вида `https://xxxx.trycloudflare.com`. Этот адрес указывается как URL змейки на Arena.
- **Адрес новый при каждом запуске**, поэтому после перезапуска его нужно поменять в настройках змейки. Постоянный адрес дают именованный туннель Cloudflare (нужен аккаунт) или бесплатный статический домен ngrok (нужен аккаунт).
- Новый адрес начинает отвечать не сразу: в первый раз прошло больше минуты.
- Туннель подключается через ближайший узел Cloudflare (у нас `dme06`, Москва). Запрос от Arena идёт через Cloudflare до нашего компьютера, и это добавляет задержку. Фактическую задержку Arena пишет в поле `latency` нашей змейки, его видно в записанных играх.
- Игры записываются в `games/arena/`, лог бота — `games/arena/server.log`. Пока скрипт работает, компьютер не должен засыпать. Остановить — Ctrl+C.

## Replit: какой тип публикации выбрать

| Тип | Подходит? | Почему |
|---|---|---|
| **Reserved VM** | ✅ Да | Один постоянно работающий сервер, в том числе между матчами |
| Autoscale | Для пробных игр | При простое может выключить все экземпляры. Холодный старт расходует часть бюджета в 500 мс |
| Dev URL из рабочего пространства (Run) | Для отладки | Привязан к среде разработки |

- На 2026-12-09 базовая Shared Reserved VM (0,5 vCPU, 2 ГБ) указана по $15/мес. Сумму и доступные кредиты рабочего пространства проверяем в Publishing перед запуском. [Тарифы публикации Replit](https://docs.replit.com/billing/deployment-pricing)
- Сервер должен выдерживать **параллельные запросы**: несколько игр могут идти одновременно. Используйте многопоточный или асинхронный сервер.

## Первая публикация на Replit

1. Создаём приватный репозиторий и отправляем исходники, включая `Cargo.toml`, `Cargo.lock`, `settings.toml` и `src/`. Для разовой публикации можно загрузить ZIP с теми же файлами. [Импорт проекта в Replit](https://docs.replit.com/build/import-from-providers)
2. В Replit открываем Import → GitHub и выбираем репозиторий. [`.replit`](../.replit) задаёт Rust 1.100.1 через rustup, release-сборку для Reserved VM и привязку внешнего порта 80 к внутреннему 8000. Бот запускается из корня проекта, где лежит `settings.toml`. [Настройки публикации](https://docs.replit.com/features/project-setup/configuration#deployment-configuration) · [Порты](https://docs.replit.com/features/project-setup/ports#ports-replit-config)
3. В Publishing проверяем режим **Reserved VM** для веб-сервера и выбираем доступ **Public**, затем нажимаем Publish. По адресу `https://<имя>.replit.app/` проверяем, что `GET /` возвращает JSON с полем `"apiversion": "1"`. Указываем этот URL в Arena и проводим пробный матч. [Публикация в Replit](https://docs.replit.com/features/publishing/overview) · [Battlesnake API](https://docs.battlesnake.com/api/webhooks)

## Обновления из GitHub

- На PR и push в `main` [GitHub Actions](../.github/workflows/ci.yml) запускает тесты и Clippy с `--locked` на Rust 1.100.1. [GitHub Actions для Rust](https://docs.github.com/en/actions/tutorials/build-and-test-code/rust)
- После успешных проверок подтягиваем код через Git → Pull в том же проекте Replit и снова нажимаем Publish. URL сохраняется. В документации Replit этот процесс описан как ручной. [Git в Replit](https://docs.replit.com/features/workspace-tools/git-interface) · [Обновление опубликованной версии](https://docs.replit.com/features/publishing/after-you-publish#update-your-app)
- Публикуем между матчами. Прогноз хранит историю в памяти процесса, при замене версии она сбрасывается.
- Replit MCP позволяет публиковать проект по команде из MCP-клиента после авторизации OAuth. [Replit MCP](https://docs.replit.com/platforms/mcp-server)
- Для автодеплоя из GitHub после успешного CI есть Railway с настройкой Wait for CI. Для постоянной работы сервиса оставляем Serverless выключенным. [Автодеплой Railway](https://docs.railway.com/deployments/github-autodeploys#wait-for-ci) · [Serverless](https://docs.railway.com/deployments/serverless)

## Настройки для экспериментов без публикации кода

Один раз опубликуйте версию сервера с этим API. Сгенерируйте ключ командой `openssl rand -hex 32` и добавьте его в Replit **Publishing → Adjust settings → Deployment secrets** под именем `SNAKE_SETTINGS_TOKEN`. Без этого секрета маршрут `/admin/settings` отсутствует. Для следующих экспериментов достаточно HTTPS-запроса.

Сохраните нужные изменения в локальном `experiment.toml`, например:

```toml
[eat]
length_lead = 3
```

Задайте `SNAKE_SETTINGS_TOKEN` в локальной оболочке тем же значением и отправьте файл:

```sh
printf 'Authorization: Bearer %s\n' "$SNAKE_SETTINGS_TOKEN" |
  curl --fail-with-body --silent --show-error --header @- \
    --request PUT --header 'Content-Type: application/toml' \
    --data-binary @experiment.toml \
    https://snake-for-tournament.replit.app/admin/settings
```

- `PUT /admin/settings` применяет TOML поверх настроек, загруженных при старте сервера, включая переопределения `SNAKE_*`. Укажите все параметры текущего эксперимента. Настройку `record.games_dir` задаёт оператор при запуске.
- `GET /admin/settings` показывает действующую ревизию и настройки. `DELETE /admin/settings` возвращает настройки запуска. Для обоих запросов нужен тот же заголовок `Authorization`.
- Новая конфигурация применяется к следующим матчам. Начатый матч использует свою ревизию. Номер ревизии есть в логах `start` и `end`.
- Ошибка проверки даёт HTTP 422 и сохраняет действующую конфигурацию. Повтор той же конфигурации сохраняет номер ревизии. После перезапуска сервера снова действуют настройки запуска, ревизия 0.

## Задержки

- В бюджет `game.timeout` (500 мс) входит **сетевая задержка** в обе стороны.
- Проверить задержку просто: сыграть вызов на матч на Arena и посмотреть поле `latency` нашей змейки в следующем запросе. Это время ответа глазами движка.
- Arena работает в Google Cloud (Cloud Run), регион неизвестен.
- В старой документации у движка было 3 региона: US-WEST (Орегон), US-EAST (Вирджиния), EUROPE (Нидерланды). Есть ли выбор региона на новой Arena, неизвестно.
- Wi-Fi и домашний интернет для соревновательной змейки — плохая идея.

## Перед турниром

- [ ] Reserved VM запущен, `GET /` возвращает JSON с полем `"apiversion": "1"`.
- [ ] Бот запущен из корня репозитория, чтобы нашёл `settings.toml`. В логе запуска есть `settings=settings.toml`, а в строке `настройки: {...}` — заполненный `team.names`.
- [ ] Пробный матч на Arena прошёл, в логах нет таймаутов, `latency` с запасом меньше 500.
- [ ] Логи сервера доступны, чтобы разбирать проигрыши.

## Другие варианты хостинга (из docs.battlesnake.com)

| Тип | Примеры |
|---|---|
| Готовые платформы (PaaS) | DigitalOcean App Platform, Fly.io, Railway, Replit |
| Serverless | Cloudflare Workers, Netlify, Vercel. Мало ресурсов, неудобно отлаживать |
| Облака | AWS, GCP, Azure и др. Больше ручной настройки, лучше производительность |

## Источники

- [Hosting Suggestions](https://docs.battlesnake.com/guides/hosting-suggestions), [Engine Regions](https://docs.battlesnake.com/guides/engine-regions), [Competitive Play](https://docs.battlesnake.com/guides/competitive-play)
- [Режимы публикации Replit](https://docs.replit.com/features/publishing/deployment-types)

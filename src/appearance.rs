//! Внешний вид, сохранённый из панели мониторинга.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{Connection, Executor, Row};
use tokio::sync::Mutex;

const DEFAULT_FILE: &str = "appearance.local.toml";
const DATABASE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Appearance {
    pub color: String,
    pub head: String,
    pub tail: String,
}

impl Appearance {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let color = self.color.as_bytes();
        if color.len() != 7 || color[0] != b'#' || !color[1..].iter().all(u8::is_ascii_hexdigit) {
            return Err("Введите цвет в формате #RRGGBB.");
        }
        for slug in [&self.head, &self.tail] {
            if slug.is_empty()
                || slug.len() > 64
                || slug.starts_with('-')
                || !slug
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            {
                return Err("Укажите код головы и хвоста из каталога Arena.");
            }
        }
        Ok(())
    }
}

pub(crate) struct AppearanceStore {
    storage: Storage,
    saved: RwLock<Option<Appearance>>,
    writes: Mutex<()>,
}

impl AppearanceStore {
    pub(crate) async fn load() -> Self {
        Self::open(Storage::from_env()).await
    }

    #[cfg(test)]
    pub(crate) async fn load_file(path: PathBuf) -> Self {
        Self::open(Storage::File(path)).await
    }

    async fn open(storage: Storage) -> Self {
        let saved = match storage.read().await {
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(%error, "не удалось загрузить сохранённый внешний вид");
                None
            }
        };
        Self {
            storage,
            saved: RwLock::new(saved),
            writes: Mutex::new(()),
        }
    }

    pub(crate) fn saved(&self) -> Option<Appearance> {
        self.saved
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) async fn save(
        self: Arc<Self>,
        appearance: Appearance,
    ) -> Result<Appearance, &'static str> {
        if let Storage::Unavailable(reason) = self.storage {
            return Err(reason);
        }
        // Если клиент отключится во время записи, обновление памяти всё равно завершится.
        tokio::spawn(async move {
            let _guard = self.writes.lock().await;
            self.storage.write(&appearance).await.map_err(|error| {
                tracing::warn!(%error, "не удалось сохранить внешний вид");
                self.storage.write_error(error.as_ref())
            })?;
            *self
                .saved
                .write()
                .unwrap_or_else(|error| error.into_inner()) = Some(appearance.clone());
            Ok(appearance)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "сохранение внешнего вида прервалось");
            "Не удалось записать внешний вид. Попробуйте ещё раз."
        })?
    }
}

type StorageResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

enum Storage {
    File(PathBuf),
    Postgres(Box<PgConnectOptions>),
    Unavailable(&'static str),
}

impl Storage {
    fn from_env() -> Self {
        match std::env::var("DATABASE_URL") {
            Ok(url) if url.trim().is_empty() => {
                Self::Unavailable("Проверьте строку подключения DATABASE_URL.")
            }
            Ok(url) => match url.parse::<PgConnectOptions>() {
                // Каждое чтение и запись используют своё короткое подключение.
                Ok(options) => Self::Postgres(Box::new(options.statement_cache_capacity(0))),
                Err(_) => Self::Unavailable("Проверьте строку подключения DATABASE_URL."),
            },
            Err(std::env::VarError::NotUnicode(_)) => {
                Self::Unavailable("Проверьте строку подключения DATABASE_URL.")
            }
            Err(std::env::VarError::NotPresent)
                if std::env::var("REPLIT_DEPLOYMENT").as_deref() == Ok("1") =>
            {
                Self::Unavailable("Подключите базу данных Replit для сохранения внешнего вида.")
            }
            Err(std::env::VarError::NotPresent) => Self::File(
                std::env::var_os("SNAKE_APPEARANCE_FILE")
                    .filter(|path| !path.is_empty())
                    .map_or_else(|| PathBuf::from(DEFAULT_FILE), PathBuf::from),
            ),
        }
    }

    async fn read(&self) -> StorageResult<Option<Appearance>> {
        let saved = match self {
            Self::File(path) => match std::fs::read_to_string(path) {
                Ok(text) => Some(toml::from_str(&text)?),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(format!("{}: {error}", path.display()).into()),
            },
            Self::Postgres(options) => {
                tokio::time::timeout(DATABASE_TIMEOUT, async {
                    let mut connection = PgConnection::connect_with(options).await?;
                    // Для запроса без параметров достаточно простого протокола PostgreSQL.
                    let row = connection
                        .fetch_optional(
                            "SELECT color, head, tail FROM snake_appearance WHERE id = 1",
                        )
                        .await;
                    match row {
                        Ok(row) => row
                            .map(|row| {
                                Ok(Appearance {
                                    color: row.try_get("color")?,
                                    head: row.try_get("head")?,
                                    tail: row.try_get("tail")?,
                                })
                            })
                            .transpose(),
                        Err(error) if has_sqlstate(&error, "42P01") => Ok(None),
                        Err(error) => Err(error),
                    }
                })
                .await??
            }
            Self::Unavailable(reason) => return Err((*reason).into()),
        };
        if let Some(appearance) = &saved {
            appearance.validate()?;
        }
        Ok(saved)
    }

    async fn write(&self, appearance: &Appearance) -> StorageResult<()> {
        match self {
            Self::File(path) => {
                let path = path.clone();
                let text = toml::to_string(appearance)?;
                tokio::task::spawn_blocking(move || {
                    write_file(&path, &text).map_err(|error| format!("{}: {error}", path.display()))
                })
                .await??;
            }
            Self::Postgres(options) => {
                tokio::time::timeout(DATABASE_TIMEOUT, async {
                    let mut connection = PgConnection::connect_with(options).await?;
                    match upsert(&mut connection, appearance).await {
                        Err(error) if has_sqlstate(&error, "42P01") => {
                            connection
                                .execute(
                                    "CREATE TABLE IF NOT EXISTS snake_appearance (
                                     id integer PRIMARY KEY CHECK (id = 1),
                                     color text NOT NULL,
                                     head text NOT NULL,
                                     tail text NOT NULL
                                 )",
                                )
                                .await?;
                            upsert(&mut connection, appearance).await
                        }
                        result => result,
                    }
                })
                .await??;
            }
            Self::Unavailable(reason) => return Err((*reason).into()),
        }
        Ok(())
    }

    fn write_error(&self, error: &(dyn std::error::Error + 'static)) -> &'static str {
        if matches!(self, Self::Postgres(_)) {
            if error.is::<tokio::time::error::Elapsed>() {
                return "База данных не ответила вовремя. Попробуйте ещё раз.";
            }
            if let Some(error) = error.downcast_ref::<sqlx::Error>()
                && (has_sqlstate(error, "42501") || has_sqlstate(error, "25006"))
            {
                return "Нет прав на запись внешнего вида в базе данных.";
            }
            return "Не удалось сохранить внешний вид в PostgreSQL. Проверьте подключение и журнал сервера.";
        }
        "Не удалось записать файл внешнего вида. Проверьте права на запись и журнал сервера."
    }
}

fn write_file(path: &Path, text: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(text.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

fn has_sqlstate(error: &sqlx::Error, code: &str) -> bool {
    error
        .as_database_error()
        .and_then(|error| error.code())
        .as_deref()
        == Some(code)
}

async fn upsert(connection: &mut PgConnection, appearance: &Appearance) -> Result<(), sqlx::Error> {
    // Удерживаем одно серверное подключение между Parse и Bind через пулер PostgreSQL.
    let mut transaction = connection.begin().await?;
    let result = sqlx::query(
        "INSERT INTO snake_appearance (id, color, head, tail) VALUES (1, $1, $2, $3)
         ON CONFLICT (id) DO UPDATE
         SET color = EXCLUDED.color, head = EXCLUDED.head, tail = EXCLUDED.tail",
    )
    .bind(&appearance.color)
    .bind(&appearance.head)
    .bind(&appearance.tail)
    .execute(&mut *transaction)
    .await;
    if let Err(error) = result {
        transaction.rollback().await?;
        return Err(error);
    }
    transaction.commit().await
}

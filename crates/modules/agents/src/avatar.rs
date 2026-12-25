//! An agent's avatar: a stable colour behind its initial, and the picture its owner chose instead.
//!
//! Both are presentation data, not user content. They are kept in plain columns so the roster
//! can project them without unsealing metadata. The colour is written once per agent; the
//! picture is a link to one of the agent's own chat pictures, empty until one is chosen.
use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

/// Dark identity colours that keep the white initial readable in either theme.
const COLORS: [&str; 24] = [
    "#B91C1C", "#C2410C", "#B45309", "#4D7C0F", "#15803D", "#0F766E", "#0E7490", "#0369A1",
    "#1D4ED8", "#4338CA", "#6D28D9", "#7E22CE", "#A21CAF", "#BE185D", "#BE123C", "#9F1239",
    "#3F6212", "#166534", "#115E59", "#075985", "#1E40AF", "#3730A3", "#5B21B6", "#6B21A8",
];

/// The placeholder colour for `agent`, derived from its identity and stored on first use.
pub fn color_for(agent: &str) -> &'static str {
    let digest = Sha256::digest(agent.as_bytes());
    COLORS[usize::from(digest[0]) % COLORS.len()]
}

/// A chosen avatar colour as `#RRGGBB` in uppercase, or an error naming the expected shape.
pub fn valid_color(value: &str) -> Result<String> {
    let color = value.trim();
    let hex = color.strip_prefix('#').unwrap_or("");
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        anyhow::bail!("Enter an avatar colour like #1D4ED8");
    }
    Ok(format!("#{}", hex.to_ascii_uppercase()))
}

/// Adds the avatar columns when absent and gives every existing agent its first colour.
///
/// Called wherever an agent database is opened. It is idempotent, tolerates a concurrent
/// opener adding a column, and never replaces a colour already stored.
pub async fn install(pool: &SqlitePool) -> Result<()> {
    for column in ["avatar_color", "avatar_image"] {
        if has_column(pool, column).await? {
            continue;
        }
        let add = format!("ALTER TABLE agents ADD COLUMN {column} TEXT NOT NULL DEFAULT ''");
        if let Err(error) = sqlx::raw_sql(&add).execute(pool).await {
            // A concurrent opener may have won the race; only fail for a real schema error.
            if !has_column(pool, column).await.unwrap_or(false) {
                return Err(error.into());
            }
        }
    }
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM agents WHERE avatar_color=''")
        .fetch_all(pool)
        .await?;
    for id in ids {
        sqlx::query("UPDATE agents SET avatar_color=? WHERE id=? AND avatar_color=''")
            .bind(color_for(&id))
            .bind(&id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

async fn has_column(pool: &SqlitePool, column: &str) -> Result<bool> {
    Ok(sqlx::query("PRAGMA table_info(agents)")
        .fetch_all(pool)
        .await?
        .iter()
        .any(|row| row.get::<String, _>("name") == column))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn a_legacy_table_gains_a_stable_colour_and_keeps_its_own() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE agents(id TEXT PRIMARY KEY,name TEXT NOT NULL);
             INSERT INTO agents VALUES('old','Old'),('kept','Kept');",
        )
        .execute(&pool)
        .await
        .unwrap();
        install(&pool).await.unwrap();
        let old: String = sqlx::query_scalar("SELECT avatar_color FROM agents WHERE id='old'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(old, color_for("old"));
        assert!(old.starts_with('#') && old.len() == 7);
        // A second open does not recolour, even after the generated colour is replaced.
        sqlx::query("UPDATE agents SET avatar_color='#123456' WHERE id='old'")
            .execute(&pool)
            .await
            .unwrap();
        install(&pool).await.unwrap();
        let kept: String = sqlx::query_scalar("SELECT avatar_color FROM agents WHERE id='old'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(kept, "#123456");
        let image: String = sqlx::query_scalar("SELECT avatar_image FROM agents WHERE id='old'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(image, "", "no picture until one is chosen");
    }

    #[test]
    fn a_chosen_colour_is_six_digit_hex_and_normalised() {
        assert_eq!(valid_color(" #1d4ed8 ").unwrap(), "#1D4ED8");
        for bad in ["", "red", "#12345", "#1234567", "#GGGGGG", "1D4ED8"] {
            assert!(valid_color(bad).is_err(), "{bad} should be refused");
        }
    }
}

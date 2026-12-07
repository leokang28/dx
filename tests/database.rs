use dx::infrastructure::database::MIGRATOR;
use sqlx::PgPool;

#[sqlx::test]
async fn migrations_are_repeatable(pool: PgPool) -> sqlx::Result<()> {
    MIGRATOR.run(&pool).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    let family: String = sqlx::query_scalar("SELECT schema_family FROM schema_identity")
        .fetch_one(&pool)
        .await?;
    assert_eq!(family, "dx-v2");
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await?;
    assert!(
        name.starts_with("_sqlx_test_"),
        "test must use an isolated database"
    );
    Ok(())
}

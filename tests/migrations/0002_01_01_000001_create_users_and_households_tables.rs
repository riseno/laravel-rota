use laravel::db::Transaction;

// Users with `laravel new`'s `u64` keys, households with UUID keys, as Housebell's are, and
// drivers keyed by their email: members whose keys aren't all integers. Homes belong to an
// organization, for the `organization` feature's tests.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.timestamp("email_verified_at").nullable();
            table.string("password");
            table.remember_token();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("households", |table| {
            table.uuid("id").primary();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("drivers", |table| {
            table.string("email").primary();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("homes", |table| {
            table.id();
            table.big_integer("organization_id");
            table.string("name");
            table.timestamps();
        })
        .await
}

use laravel::db::schema::Blueprint;
use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // `organization_id` is 0 outside an organization. A member is any model: its morph name and
    // its key as text, so i64, UUID and string keys all fit.
    let exact_collation = match tx.driver() {
        Driver::MySql => Some("utf8mb4_0900_bin"),
        Driver::MariaDb => Some("utf8mb4_nopad_bin"),
        _ => None,
    };
    tx.schema()
        .create("rota_rotas", |table| {
            exact(table, exact_collation);
            table.uuid("id").primary();
            table.big_integer("organization_id").default(0);
            table.string("name").nullable();
            table.string("time_zone").length(64);
            table.json("meta");
            // Up by one with every change, under a lock on this row.
            table.big_integer("version").default(1);
            table.string("created_by_type").length(100).nullable();
            table.string("created_by_id").nullable();
            table.timestamps();
            table.index("organization_id");
        })
        .await?;
    tx.schema()
        .create("rota_members", |table| {
            exact(table, exact_collation);
            table.id();
            table.big_integer("organization_id").default(0);
            table
                .foreign_uuid("rota_id")
                .references("rota_rotas")
                .cascade_on_delete();
            table.string("member_type").length(100);
            table.string("member_id");
            table.timestamp("created_at");
            // Named, as MySQL takes at most 64 characters...
            table
                .unique(["rota_id", "member_type", "member_id"])
                .name("rota_members_member_unique");
            table
                .index(["member_type", "member_id"])
                .name("rota_members_member_index");
        })
        .await?;
    tx.schema()
        .create("rota_proposals", |table| {
            exact(table, exact_collation);
            table.uuid("id").primary();
            table.big_integer("organization_id").default(0);
            table
                .foreign_uuid("rota_id")
                .references("rota_rotas")
                .cascade_on_delete();
            table.string("status").length(20);
            // The swaps or the pattern, as `Change` serializes them.
            table.json("change");
            table.text("note").nullable();
            table.timestamp("expires_at");
            table.string("proposed_by_type").length(100);
            table.string("proposed_by_id");
            table.string("answered_by_type").length(100).nullable();
            table.string("answered_by_id").nullable();
            table.timestamp("answered_at").nullable();
            table.timestamps();
            table.index(["rota_id", "status"]);
            // What `rota:expire` looks for.
            table.index(["status", "expires_at"]);
        })
        .await?;
    // The patterns in effect, each from its start until the next one's.
    tx.schema()
        .create("rota_patterns", |table| {
            exact(table, exact_collation);
            table.id();
            table.big_integer("organization_id").default(0);
            table
                .foreign_uuid("rota_id")
                .references("rota_rotas")
                .cascade_on_delete();
            table.uuid("proposal_id").nullable();
            table.date("starts_on");
            table.json("pattern");
            table.timestamp("created_at");
            table.unique(["rota_id", "starts_on"]);
        })
        .await?;
    // The days accepted proposals gave to members, a later row winning over an earlier one.
    tx.schema()
        .create("rota_swaps", |table| {
            exact(table, exact_collation);
            table.id();
            table.big_integer("organization_id").default(0);
            table
                .foreign_uuid("rota_id")
                .references("rota_rotas")
                .cascade_on_delete();
            table.uuid("proposal_id");
            table.date("starts_on");
            table.date("ends_on");
            table.string("member_type").length(100);
            table.string("member_id");
            table.timestamp("created_at");
            table.index(["rota_id", "starts_on"]);
        })
        .await?;
    tx.schema()
        .create("rota_history", |table| {
            exact(table, exact_collation);
            table.id();
            table.big_integer("organization_id").default(0);
            table
                .foreign_uuid("rota_id")
                .references("rota_rotas")
                .cascade_on_delete();
            table.uuid("proposal_id").nullable();
            table.string("action").length(20);
            table.string("by_type").length(100).nullable();
            table.string("by_id").nullable();
            table.big_integer("version");
            table.timestamp("created_at");
            table.index(["rota_id", "id"]);
        })
        .await
}

/// Text compares as it's written, trailing spaces too: MySQL's default collation ignores case
/// and accents, which would make the keys `Kim` and `kim`, or `jose` and `josé`, one member.
/// Every table, as a foreign key's column has the collation of the one it references.
fn exact(table: &mut Blueprint, collation: Option<&str>) {
    if let Some(collation) = collation {
        table.charset("utf8mb4");
        table.collation(collation);
    }
}

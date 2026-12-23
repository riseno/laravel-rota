//! `rota:expire`, scheduled every minute.

use laravel::console::{Console, clap};
use laravel::container::Registrar;
use laravel::time::Timestamp;

use super::{across, within};
use crate::models::expire;
use crate::{Proposal, ProposalStatus};

/// Mark expired the proposals no one answered before their `expires_at`, each in its
/// organization, under its rota's lock, in a transaction of its own. Safe on every server at
/// once: each is checked again under the lock.
#[derive(clap::Parser)]
#[command(name = "rota:expire")]
pub(crate) struct Expire;

#[laravel::console::command]
impl Expire {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let now: Timestamp = laravel::now().into();
        let (mut expired, mut after) = (0, None);
        loop {
            // A chunk read across organizations, then each proposal expired in its own, so
            // row-level security lets it through and its listeners hear it there...
            let chunk = across(|| {
                let mut due = Proposal::query().filter(
                    Proposal::status.eq(ProposalStatus::Open) & Proposal::expires_at.le(now),
                );
                if let Some(after) = after {
                    due = due.filter(Proposal::id.gt(after));
                }
                due.order_by(Proposal::id).limit(100).get()
            })
            .await?;
            let Some(last) = chunk.last() else {
                break;
            };
            after = Some(last.id);
            for proposal in chunk {
                let work = || expire(proposal.rota_id, proposal.id);
                if within(proposal.organization_id, work).await? == Some(true) {
                    expired += 1;
                }
            }
        }
        console.info(format!("Proposals expired: {expired}."));
        Ok(())
    }
}

pub(crate) fn register(app: &mut Registrar) {
    app.commands().add::<Expire>();
    app.schedule().command("rota:expire").every_minute();
}

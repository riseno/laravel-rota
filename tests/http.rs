//! The package's refusals in a response: each answers its status, a short message and a stable
//! code to a JSON request, and the developer's hint in debug mode alone.

use laravel::routing::Params;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use laravel_rota::prelude::*;

/// Every refusal, with its status and code.
fn refusals() -> Vec<(Error, u16, &'static str)> {
    let id = Uuid::nil();
    let member = "household 0193".to_owned();
    vec![
        (Error::RotaNotFound { rota: id }, 404, "rota.not_found"),
        (
            Error::ProposalNotFound { proposal: id },
            404,
            "rota.proposal_not_found",
        ),
        (
            Error::NotAMember {
                rota: id,
                member: member.clone(),
            },
            403,
            "rota.not_a_member",
        ),
        (
            Error::NotAllowed {
                action: "withdraw",
                proposal: id,
                member,
                proposer: "household 0194".to_owned(),
            },
            403,
            "rota.not_allowed",
        ),
        (
            Error::ProposalClosed {
                proposal: id,
                status: ProposalStatus::Declined,
            },
            409,
            "rota.proposal_closed",
        ),
        (
            Error::ProposalExpired { proposal: id },
            409,
            "rota.proposal_expired",
        ),
        (Error::Overlaps { proposal: id }, 409, "rota.overlaps"),
        (Error::IdTaken { id }, 409, "rota.id_taken"),
        (
            Error::InvalidTimeZone {
                time_zone: "Europe/Atlantis".to_owned(),
            },
            422,
            "rota.invalid_time_zone",
        ),
        (
            Error::InvalidPattern {
                reason: "it has no start".to_owned(),
                next: "say when it starts with .starting(date)".to_owned(),
            },
            422,
            "rota.invalid_pattern",
        ),
        (
            Error::InvalidSwap {
                reason: "it ends before it starts".to_owned(),
                next: "give .swap(from, until, &member) its first day, then its last".to_owned(),
            },
            422,
            "rota.invalid_swap",
        ),
        (Error::EmptyChange, 422, "rota.empty_change"),
        (
            Error::InPast {
                day: date(2027, 1, 3),
            },
            422,
            "rota.in_past",
        ),
    ]
}

async fn refuse(Params(n): Params<usize>) -> laravel::Result<()> {
    Err(refusals().swap_remove(n).0.into())
}

fn app(debug: &str) -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_DEBUG", debug)
        .with_providers(|providers| {
            providers.add(RotaServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/refused/{n}", refuse);
            });
        })
        .create()
}

#[tokio::test]
async fn every_refusal_answers_its_status_message_and_code() {
    let app = app("false");
    for (n, (error, status, code)) in refusals().into_iter().enumerate() {
        let refused = app
            .get(format!("/api/refused/{n}"))
            .header("accept", "application/json")
            .await;
        refused.assert_status(status);
        assert_eq!(
            refused.json(),
            serde_json::json!({ "message": error.to_string(), "code": code }),
            "{error:?}"
        );
    }
}

/// The hint names keys and the package's calls, so it's for the developer in debug mode alone,
/// and a page never shows it.
#[tokio::test]
async fn a_refusal_tells_a_client_little_and_the_developer_more() {
    let not_a_member = "/api/refused/2";

    let page = app("false").get(not_a_member).await;
    page.assert_status(403);
    assert!(
        page.text().contains("Not a member of this rota"),
        "{}",
        page.text()
    );
    assert!(!page.text().contains("household 0193"), "{}", page.text());

    let debug = app("true")
        .get(not_a_member)
        .header("accept", "application/json")
        .await;
    assert_eq!(debug.json()["code"], "rota.not_a_member");
    let hint = debug.json()["hint"].as_str().unwrap_or_default().to_owned();
    assert!(
        hint.contains("household 0193") && hint.contains("isn't a member of rota"),
        "{hint}"
    );
}

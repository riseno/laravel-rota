use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use serde::Serialize;
use serde_json::{Value, json};

use crate::events::{RotaCreated, RotaDeleted, RotaUpdated};
use crate::integrations::organization::organization;
use crate::models::change::membership;
use crate::models::history::{self, Action, History};
use crate::models::member::RotaMember;
use crate::models::rows::{PatternRow, RotaRow, SwapRow};
use crate::schedule::Schedule;
use crate::{Error, HasRotas, Member, Pattern, PendingChange, Span, Swap};

/// How many times a transaction that locks a rota is tried, should the database make it a
/// deadlock's victim.
pub(crate) const ATTEMPTS: u32 = 5;

/// A rota: who has it when, from a repeating pattern of days in a time zone, with the swaps its
/// members agreed. Every change takes the next `version`, for ETags.
///
/// ```no_run
/// use laravel::time::civil::{date, time};
/// use laravel_rota::prelude::*;
///
/// # async fn example(park_road: impl HasRotas, jordans: impl HasRotas) -> laravel::Result<()> {
/// let rota = Rota::create()
///     .name("Maya and Leo")
///     .time_zone("Europe/London")
///     .pattern(Pattern::week_on_week_off(&park_road, &jordans).starting(date(2027, 1, 4)).handover_at(time(17, 0, 0, 0)))
///     .await?;
/// let now = rota.at(laravel::now()).await?;   // who has it, since when, until when
/// # Ok(()) }
/// ```
///
/// With the `organization` feature, a rota belongs to the organization that was current when it
/// was made, and the package's calls find only the current organization's.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Rota {
    pub id: Uuid,
    #[serde(skip)]
    pub organization_id: i64,
    pub name: Option<String>,
    /// The IANA time zone its days and handovers are on, such as `Europe/London`.
    pub time_zone: String,
    /// The application's own details, such as who it's for, `{}` for none.
    pub meta: Value,
    /// Its version, up by one with every change: a pattern, a swap, a proposal, an answer, a new
    /// name or new `meta`. A `Rota` in hand keeps the version it was read at, but for
    /// [`rename`](Self::rename) and [`update_meta`](Self::update_meta), which reload it:
    /// [`fresh`](Self::fresh) reads it again.
    pub version: i64,
    pub created_by_type: Option<String>,
    pub created_by_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl From<RotaRow> for Rota {
    fn from(row: RotaRow) -> Self {
        Self {
            id: row.id,
            organization_id: row.organization_id,
            name: row.name,
            time_zone: row.time_zone,
            meta: row.meta,
            version: row.version,
            created_by_type: row.created_by_type,
            created_by_id: row.created_by_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl Rota {
    /// Start making a rota: give it a time zone and a pattern, and await it.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # use laravel_rota::prelude::*;
    /// # async fn example(sam: impl HasRotas, kim: impl HasRotas) -> laravel::Result<()> {
    /// let rota = Rota::create()
    ///     .time_zone("America/New_York")
    ///     .pattern(Pattern::cycle([Member::of(&sam), Member::of(&kim)]).starting(date(2027, 1, 4)))
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn create() -> PendingRota {
        PendingRota {
            id: None,
            name: None,
            time_zone: "UTC".to_owned(),
            meta: json!({}),
            by: None,
            members: Vec::new(),
            pattern: None,
        }
    }

    /// The rota with the ID `id` in the current organization, whoever asks: for jobs and admin
    /// screens.
    ///
    /// ```no_run
    /// # async fn example(id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let rota = laravel_rota::Rota::find_in_organization(id).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read, and with the `organization` feature, when no
    /// organization is current.
    pub async fn find_in_organization(id: Uuid) -> laravel::Result<Option<Self>> {
        let row = RotaRow::in_organization()?
            .filter(RotaRow::id.eq(id))
            .first()
            .await?;
        Ok(row.map(Self::from))
    }

    /// It again, as the database has it now, such as at the version a proposal or an answer
    /// took: `None` once it's deleted.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, park_road: impl laravel_rota::HasRotas, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// let proposal = rota.propose(&park_road).swap(date(2027, 1, 16), date(2027, 1, 17), &jordans).await?;
    /// let body = serde_json::json!({ "rota": rota.fresh().await?, "proposal": proposal });
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read, and with the `organization` feature, when no
    /// organization is current.
    pub async fn fresh(&self) -> laravel::Result<Option<Self>> {
        Self::find_in_organization(self.id).await
    }

    /// Its members, in the order they joined: those given with
    /// [`members`](PendingRota::members), and everyone its patterns gave days to. A swap gives days
    /// and no say, so its member isn't one by that.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let members = rota.members().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn members(&self) -> laravel::Result<Vec<Member>> {
        let rows = RotaMember::in_organization()?
            .filter(RotaMember::rota_id.eq(self.id))
            .order_by(RotaMember::id)
            .get()
            .await?;
        Ok(rows
            .iter()
            .map(|row| Member::new(&row.member_type, &row.member_id))
            .collect())
    }

    /// Whether `member` is one of its [`members`](Self::members).
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota, jordans: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// if !rota.has_member(&jordans).await? {
    ///     return Err(laravel::abort(403));
    /// }
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn has_member(&self, member: impl Into<Member>) -> laravel::Result<bool> {
        is_member(self.id, &member.into()).await
    }

    /// Who has `day` after its handover, with the agreed swaps: `None` before its first pattern
    /// starts.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let saturday = rota.on(date(2027, 1, 16)).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn on(&self, day: Date) -> laravel::Result<Option<Member>> {
        Ok(self.schedule().await?.on(day).cloned())
    }

    /// Who has it at `at`, from the handover that gave it to them until the next one: `None`
    /// before its first handover.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// if let Some(span) = rota.at(laravel::now()).await? {
    ///     println!("{} until {:?}", span.member.member_id, span.ends_at);
    /// }
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn at(&self, at: impl Into<Timestamp>) -> laravel::Result<Option<Span>> {
        Ok(self.schedule().await?.at(at.into()))
    }

    /// Every span that overlaps `from` to `until`, whole: the first may start before `from`, and
    /// the last end after `until`. For a week or a month on a calendar.
    ///
    /// ```no_run
    /// # use laravel::time::ToSpan;
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let now = laravel::now();
    /// let week = rota.between(now.clone(), now.checked_add(7.days())?).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn between(
        &self,
        from: impl Into<Timestamp>,
        until: impl Into<Timestamp>,
    ) -> laravel::Result<Vec<Span>> {
        Ok(self.schedule().await?.between(from.into(), until.into()))
    }

    /// Start a change from `by`, a member, that's made straight away, with no one's answer: for a
    /// rota one side runs, such as an on-call rota its lead keeps. Await it for its
    /// [`Proposal`](crate::Proposal), accepted as it's made.
    ///
    /// ```no_run
    /// # use laravel::time::civil::date;
    /// # async fn example(rota: laravel_rota::Rota, lead: impl laravel_rota::HasRotas, sam: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.change(&lead).swap(date(2027, 1, 16), date(2027, 1, 17), &sam).await?;
    /// # Ok(()) }
    /// ```
    pub fn change<M: HasRotas>(&self, by: &M) -> PendingChange {
        PendingChange::new(self.id, Member::of(by))
    }

    /// Rename it, as `by`, a member, who's kept in its history. It takes the next version.
    ///
    /// ```no_run
    /// # async fn example(mut rota: laravel_rota::Rota, lead: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.rename(&lead, "Platform on call").await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotAMember`], [`Error::RotaNotFound`] once it's deleted, and the database's.
    pub async fn rename<M: HasRotas>(
        &mut self,
        by: &M,
        name: impl Into<String>,
    ) -> laravel::Result<()> {
        self.update(Member::of(by), Some(name.into()), None).await
    }

    /// Replace its `meta`, the application's own details, as `by`, a member, who's kept in its
    /// history. It's stored as given, and takes the next version.
    ///
    /// ```no_run
    /// # async fn example(mut rota: laravel_rota::Rota, home: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.update_meta(&home, serde_json::json!({ "kids": [7, 8, 9] })).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotAMember`], [`Error::RotaNotFound`] once it's deleted, and the database's.
    pub async fn update_meta<M: HasRotas>(&mut self, by: &M, meta: Value) -> laravel::Result<()> {
        self.update(Member::of(by), None, Some(meta)).await
    }

    /// Writes its name or its meta under its lock, with the next version and a line of history,
    /// and reads it back.
    async fn update(
        &mut self,
        by: Member,
        name: Option<String>,
        meta: Option<Value>,
    ) -> laravel::Result<()> {
        let id = self.id;
        *self = db::transaction_with_attempts(ATTEMPTS, async |_| {
            let rota = lock(id).await?;
            membership(id, &by).await?;
            let query = RotaRow::in_organization()?.filter(RotaRow::id.eq(id));
            if let Some(name) = &name {
                update!(query.clone() { name: name.as_str() }).await?;
            }
            if let Some(meta) = &meta {
                update!(query { meta: meta.clone() }).await?;
            }
            let version = bump(&rota).await?;
            history::record(id, None, Action::Updated, Some(&by), version).await?;
            RotaUpdated {
                organization_id: rota.organization_id,
                rota_id: id,
                version,
            }
            .dispatch()
            .await?;
            lock(id).await
        })
        .await?;
        Ok(())
    }

    /// Delete it, as `by`, a member, with its members, patterns, swaps, proposals and history.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota, home: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// rota.delete(&home).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::NotAMember`], [`Error::RotaNotFound`] once it's deleted, and the database's.
    pub async fn delete<M: HasRotas>(self, by: &M) -> laravel::Result<()> {
        let by = Member::of(by);
        db::transaction_with_attempts(ATTEMPTS, async |_| {
            let rota = lock(self.id).await?;
            membership(rota.id, &by).await?;
            // The foreign keys take its other rows with it...
            RotaRow::in_organization()?
                .filter(RotaRow::id.eq(rota.id))
                .delete()
                .await?;
            RotaDeleted {
                organization_id: rota.organization_id,
                rota_id: rota.id,
            }
            .dispatch()
            .await
        })
        .await
    }

    /// Its patterns, the earliest start first, each in effect until the next one starts: with
    /// [`swaps`](Self::swaps), all a client needs to work out who has which day itself.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let body = serde_json::json!({ "rota": rota, "patterns": rota.patterns().await?, "swaps": rota.swaps().await? });
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn patterns(&self) -> laravel::Result<Vec<Pattern>> {
        let rows = PatternRow::in_organization()?
            .filter(PatternRow::rota_id.eq(self.id))
            .order_by(PatternRow::starts_on)
            .get()
            .await?;
        Ok(rows.into_iter().map(|row| row.pattern.0).collect())
    }

    /// Its agreed swaps, in the order they were made: a later one wins over an earlier one on
    /// the days they share.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let swaps = rota.swaps().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// When the database can't be read.
    pub async fn swaps(&self) -> laravel::Result<Vec<Swap>> {
        // ponytail: every swap the rota ever had; read a window around the days asked about
        // when rotas collect thousands.
        let rows = SwapRow::in_organization()?
            .filter(SwapRow::rota_id.eq(self.id))
            .order_by(SwapRow::id)
            .get()
            .await?;
        Ok(rows.iter().map(SwapRow::swap).collect())
    }

    /// Its history, oldest first: what happened, who did it and when.
    ///
    /// ```no_run
    /// # async fn example(rota: laravel_rota::Rota) -> laravel::Result<()> {
    /// let recent = rota.history().latest().limit(20).get().await?;
    /// # Ok(()) }
    /// ```
    pub fn history(&self) -> History {
        History::of(self.id)
    }

    /// Its time zone.
    pub(crate) fn zone(&self) -> laravel::Result<TimeZone> {
        zone(&self.time_zone)
    }

    /// Its patterns and swaps, to read who has it when.
    pub(crate) async fn schedule(&self) -> laravel::Result<Schedule> {
        Ok(Schedule::new(
            self.zone()?,
            self.patterns().await?,
            self.swaps().await?,
        ))
    }
}

/// The time zone `name`, or [`Error::InvalidTimeZone`].
fn zone(name: &str) -> laravel::Result<TimeZone> {
    TimeZone::get(name).map_err(|_| {
        Error::InvalidTimeZone {
            time_zone: name.to_owned(),
        }
        .into()
    })
}

/// The rota's row, locked for the rest of the transaction: every change to a rota takes the
/// lock, so its changes happen one at a time, whichever server makes them.
pub(crate) async fn lock(rota: Uuid) -> laravel::Result<Rota> {
    RotaRow::in_organization()?
        .filter(RotaRow::id.eq(rota))
        .lock_for_update()
        .first()
        .await?
        .map(Rota::from)
        .ok_or_else(|| Error::RotaNotFound { rota }.into())
}

/// Takes the locked rota's next version.
pub(crate) async fn bump(rota: &Rota) -> laravel::Result<i64> {
    let version = rota.version + 1;
    update!(RotaRow::in_organization()?.filter(RotaRow::id.eq(rota.id)) { version: version })
        .await?;
    Ok(version)
}

/// Whether `member` is one of `rota`'s.
pub(crate) async fn is_member(rota: Uuid, member: &Member) -> laravel::Result<bool> {
    RotaMember::in_organization()?
        .filter(
            RotaMember::rota_id.eq(rota)
                & RotaMember::member_type.eq(member.member_type.as_str())
                & RotaMember::member_id.eq(member.member_id.as_str()),
        )
        .exists()
        .await
}

/// Adds the members it doesn't have yet, under the rota's lock or as it's made.
pub(crate) async fn add_members(rota: Uuid, members: &[Member]) -> laravel::Result<()> {
    for member in members {
        if !is_member(rota, member).await? {
            create!(RotaMember {
                rota_id: rota,
                member_type: &member.member_type,
                member_id: &member.member_id,
            })
            .await?;
        }
    }
    Ok(())
}

/// Makes `pattern` the rota's from its start, in place of any that starts on or after it.
pub(crate) async fn set_pattern(
    rota: Uuid,
    proposal: Option<Uuid>,
    pattern: &Pattern,
) -> laravel::Result<()> {
    let starts_on = pattern.check()?;
    // By key, the rows there are: on MySQL a range delete also locks the gap after them, which
    // other rotas' patterns insert into, and rotas made at once deadlock...
    let replaced = PatternRow::in_organization()?
        .filter(PatternRow::rota_id.eq(rota) & PatternRow::starts_on.ge(starts_on))
        .pluck(PatternRow::id)
        .await?;
    if !replaced.is_empty() {
        PatternRow::in_organization()?
            .filter(PatternRow::id.is_in(replaced))
            .delete()
            .await?;
    }
    create!(PatternRow {
        rota_id: rota,
        proposal_id: proposal,
        starts_on,
        pattern: Json(pattern.clone()),
    })
    .await?;
    add_members(rota, pattern.members()).await
}

/// A rota on its way, which [`Rota::create`] returns: await it to make it.
#[derive(Clone, Debug)]
#[must_use = "a rota is made when it's awaited"]
pub struct PendingRota {
    id: Option<Uuid>,
    name: Option<String>,
    time_zone: String,
    meta: Value,
    by: Option<Member>,
    members: Vec<Member>,
    pattern: Option<Pattern>,
}

impl PendingRota {
    /// The client's own ID for it, a new random UUID for each rota: a retry with the same ID and
    /// the same [`by`](Self::by), on any server, returns the rota the first try made, whatever
    /// it's become since, rather than making a second. Anyone else's, or another organization's,
    /// is refused with [`Error::IdTaken`].
    ///
    /// ```no_run
    /// # async fn example<H: laravel_rota::HasRotas>(park_road: H, jordans: H, client_id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let rota = laravel_rota::Rota::create()
    ///     .id(client_id)
    ///     .by(&park_road)
    ///     .members([&park_road, &jordans])
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn id(mut self, id: Uuid) -> Self {
        self.id = Some(id);
        self
    }

    /// Its name, such as `Maya and Leo` or `Platform on call`.
    ///
    /// ```
    /// let rota = laravel_rota::Rota::create().name("Platform on call");
    /// ```
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The IANA time zone its days and handovers are on: `UTC` by default.
    ///
    /// ```
    /// let rota = laravel_rota::Rota::create().time_zone("Europe/London");
    /// ```
    pub fn time_zone(mut self, time_zone: impl Into<String>) -> Self {
        self.time_zone = time_zone.into();
        self
    }

    /// Details of the application's own, such as the children a custody rota is for.
    ///
    /// ```
    /// let rota = laravel_rota::Rota::create().meta(serde_json::json!({ "kids": [7, 8] }));
    /// ```
    pub fn meta(mut self, meta: Value) -> Self {
        self.meta = meta;
        self
    }

    /// Who's making it, kept as its creator and in its history. It doesn't make them a member.
    ///
    /// ```no_run
    /// # async fn example(lead: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// let rota = laravel_rota::Rota::create().by(&lead).await?;
    /// # Ok(()) }
    /// ```
    pub fn by<M: HasRotas>(mut self, creator: &M) -> Self {
        self.by = Some(Member::of(creator));
        self
    }

    /// Add `members`, models of one type, before any pattern gives them days: so a rota can start
    /// with no pattern, and its first one be proposed by one member to the others. A pattern's
    /// members join by themselves, and a swap's don't. Call it again for another type.
    ///
    /// ```no_run
    /// # async fn example<H: laravel_rota::HasRotas>(park_road: H, jordans: H) -> laravel::Result<()> {
    /// let rota = laravel_rota::Rota::create().members([&park_road, &jordans]).await?;
    /// # Ok(()) }
    /// ```
    pub fn members<'a, M: HasRotas + 'a>(
        mut self,
        members: impl IntoIterator<Item = &'a M>,
    ) -> Self {
        self.members.extend(members.into_iter().map(Member::of));
        self
    }

    /// Its first pattern, which may start in the past; changes after it start today or later.
    ///
    /// ```
    /// # use laravel::time::civil::date;
    /// # use laravel_rota::{Member, Pattern, Rota};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let rota = Rota::create().pattern(Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4)));
    /// ```
    pub fn pattern(mut self, pattern: Pattern) -> Self {
        self.pattern = Some(pattern);
        self
    }

    async fn make(self) -> laravel::Result<Rota> {
        organization()?;
        zone(&self.time_zone)?;
        if let Some(pattern) = &self.pattern {
            pattern.check()?;
        }
        let id = self.id.unwrap_or_else(laravel::str::uuid7);
        let by = self.by.as_ref();
        let made = db::transaction(async |_| {
            // A retry that comes after its first try...
            if RotaRow::in_organization()?
                .filter(RotaRow::id.eq(id))
                .exists()
                .await?
            {
                return Ok(None);
            }
            let rota = create!(RotaRow {
                id,
                name: self.name.clone(),
                time_zone: &self.time_zone,
                meta: self.meta.clone(),
                version: 1,
                created_by_type: by.map(|by| by.member_type.clone()),
                created_by_id: by.map(|by| by.member_id.clone()),
            })
            .await?;
            add_members(rota.id, &self.members).await?;
            if let Some(pattern) = &self.pattern {
                set_pattern(rota.id, None, pattern).await?;
            }
            history::record(rota.id, None, Action::Created, by, rota.version).await?;
            RotaCreated {
                organization_id: rota.organization_id,
                rota_id: rota.id,
            }
            .dispatch()
            .await?;
            Ok(Some(Rota::from(rota)))
        })
        .await;
        match made {
            Ok(Some(rota)) => Ok(rota),
            // Made already, by an earlier try on this server or another, or it's someone else's
            // ID...
            Ok(None) => made_already(id, by).await,
            Err(error) if db::is_unique_violation(&error) => made_already(id, by).await,
            Err(error) => Err(error),
        }
    }
}

/// The rota `id`, when `by` made it before: a retry. Another's is refused.
async fn made_already(id: Uuid, by: Option<&Member>) -> laravel::Result<Rota> {
    let made = Rota::find_in_organization(id).await?;
    match made {
        Some(rota)
            if rota.created_by_type.as_deref() == by.map(|by| by.member_type.as_str())
                && rota.created_by_id.as_deref() == by.map(|by| by.member_id.as_str()) =>
        {
            Ok(rota)
        }
        _ => Err(Error::IdTaken { id }.into()),
    }
}

impl IntoFuture for PendingRota {
    type Output = laravel::Result<Rota>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.make())
    }
}

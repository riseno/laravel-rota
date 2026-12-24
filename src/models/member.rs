use std::future::Future;

use laravel::db;
use laravel::model::{Model, model};
use laravel::pagination::Paginator;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::rows::RotaRow;
use crate::{Error, Proposal, Rota};

/// Who has days in a rota: a model's morph name, such as `household`, and its key as text, so any
/// key type fits. A `u64` user 42 is `user` and `"42"`.
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Household { pub id: laravel::str::Uuid }
/// # impl laravel_rota::HasRotas for Household {}
/// # async fn example(rota: laravel_rota::Rota, jordans: Household) -> laravel::Result<()> {
/// if let Some(span) = rota.at(laravel::now()).await? {
///     let with_jordans = span.member.is(&jordans);
///     let home: Option<Household> = span.member.find_in(Household::query()).await?;
/// }
/// # Ok(()) }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Member {
    /// The model's morph name, such as `household`.
    pub member_type: String,
    /// The model's key, as text.
    pub member_id: String,
}

impl Member {
    /// The member with the morph name `member_type` and the key `member_id`, as a row names one.
    ///
    /// ```
    /// let member = laravel_rota::Member::new("household", "7");
    /// ```
    pub fn new(member_type: impl Into<String>, member_id: impl Into<String>) -> Self {
        Self {
            member_type: member_type.into(),
            member_id: member_id.into(),
        }
    }

    /// `model` as a member.
    pub fn of<M: Model>(model: &M) -> Self {
        Self::new(M::META.morph, M::META.key.get(model).to_string())
    }

    /// Whether it's `model`.
    pub fn is<M: Model>(&self, model: &M) -> bool {
        *self == Self::of(model)
    }

    /// The model it is, read with `query`, the one the application reads that model with:
    /// `Household::scoped()` for a model that belongs to a laravel-organization organization,
    /// which finds it in the current organization alone and fails closed outside one, or
    /// `User::query()` for one that doesn't. `None` for another kind of model, or one that's
    /// gone or out of the query's reach.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: u64 }
    /// # async fn example(member: laravel_rota::Member) -> laravel::Result<()> {
    /// let user: Option<User> = member.find_in(User::query()).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// The query's: laravel-organization's `UnscopedQuery` for a model that belongs to an
    /// organization read with its unscoped `query()`, `NoCurrentOrganization` for its `scoped()`
    /// outside one, and the database's.
    pub async fn find_in<M: Model>(&self, query: db::Builder<M>) -> laravel::Result<Option<M>> {
        if self.member_type != M::META.morph {
            return Ok(None);
        }
        // A UUID or a string reads as it is, and a number as JSON...
        let Ok(key) = serde_json::from_value::<M::Key>(Value::String(self.member_id.clone()))
            .or_else(|_| serde_json::from_str::<M::Key>(&self.member_id))
        else {
            return Ok(None);
        };
        let found = query.find(key).await?;
        // ...and only the model whose key is `member_id` as written, whatever the database's
        // collation matched.
        Ok(found.filter(|model| self.is(model)))
    }
}

impl<M: HasRotas> From<&M> for Member {
    fn from(model: &M) -> Self {
        Self::of(model)
    }
}

impl From<&Member> for Member {
    fn from(member: &Member) -> Self {
        member.clone()
    }
}

/// A model that has days in rotas, such as a household, a user on call or a car's driver, with
/// any key: `i64`, `u64`, `Uuid` or `String`. Implement it with an empty `impl`:
///
/// ```no_run
/// use laravel::model::model;
/// use laravel_rota::HasRotas;
///
/// #[model]
/// pub struct Household {
///     pub id: laravel::str::Uuid,
///     pub name: String,
/// }
///
/// impl HasRotas for Household {}
/// ```
///
/// Override [`can_answer`](Self::can_answer) to say who may accept or decline a proposal: by
/// default, any member of its rota but the one who proposed it.
pub trait HasRotas: Model {
    /// The rotas it's a member of, the oldest first: read them, or find the one a route was asked
    /// for.
    ///
    /// ```no_run
    /// # async fn example(home: impl laravel_rota::HasRotas, id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let rotas = home.rotas().get().await?;
    /// let rota = home.rotas().find_or_fail(id).await?;    // a 404 unless it's a member
    /// # Ok(()) }
    /// ```
    fn rotas(&self) -> Rotas {
        Rotas {
            member: Member::of(self),
            limit: None,
        }
    }

    /// Whether it may accept or decline `proposal`, a member of its rota. By default, when
    /// someone else proposed it.
    ///
    /// ```no_run
    /// use laravel::model::model;
    /// use laravel_rota::{HasRotas, Proposal};
    ///
    /// #[model]
    /// pub struct User {
    ///     pub id: i64,
    ///     pub lead: bool,
    /// }
    ///
    /// impl HasRotas for User {
    ///     async fn can_answer(&self, proposal: &Proposal) -> laravel::Result<bool> {
    ///         Ok(self.lead && !proposal.is_by(self))
    ///     }
    /// }
    /// ```
    fn can_answer(
        &self,
        proposal: &Proposal,
    ) -> impl Future<Output = laravel::Result<bool>> + Send {
        let other = !proposal.is_by(self);
        async move { Ok(other) }
    }
}

/// A member's rotas, which [`HasRotas::rotas`] returns: the oldest first. A route starts from
/// [`find_or_fail`](Self::find_or_fail), so a rota is out of reach of anyone who isn't in it.
///
/// ```no_run
/// # async fn example(home: impl laravel_rota::HasRotas, id: laravel::str::Uuid) -> laravel::Result<()> {
/// let rota = home.rotas().find_or_fail(id).await?;
/// let page = home.rotas().paginate(25).await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
#[must_use = "rotas are read when `get`, `find` or `paginate` is awaited"]
pub struct Rotas {
    member: Member,
    limit: Option<u64>,
}

impl Rotas {
    /// At most `count` of them.
    pub fn limit(mut self, count: u64) -> Self {
        self.limit = Some(count);
        self
    }

    /// The rotas.
    ///
    /// # Errors
    ///
    /// When the database can't be read, and with the `organization` feature, when no
    /// organization is current.
    pub async fn get(self) -> laravel::Result<Vec<Rota>> {
        let mut query = self.query()?;
        if let Some(limit) = self.limit {
            query = query.limit(limit);
        }
        Ok(query.get().await?.into_iter().map(Rota::from).collect())
    }

    /// The first of them, the oldest: `None` for none.
    ///
    /// ```no_run
    /// # async fn example(home: impl laravel_rota::HasRotas) -> laravel::Result<()> {
    /// let rota = home.rotas().first().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn first(self) -> laravel::Result<Option<Rota>> {
        Ok(self.limit(1).get().await?.pop())
    }

    /// The rota `id`, while the member is in it.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn find(self, id: Uuid) -> laravel::Result<Option<Rota>> {
        let row = self.query()?.filter(RotaRow::id.eq(id)).first().await?;
        Ok(row.map(Rota::from))
    }

    /// The rota `id`, or [`Error::RotaNotFound`], a `404`, unless the member is in it: where a
    /// route starts.
    ///
    /// ```no_run
    /// # async fn example(home: impl laravel_rota::HasRotas, id: laravel::str::Uuid) -> laravel::Result<()> {
    /// let rota = home.rotas().find_or_fail(id).await?;
    /// let now = rota.at(laravel::now()).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::RotaNotFound`], and [`get`](Self::get)'s.
    pub async fn find_or_fail(self, id: Uuid) -> laravel::Result<Rota> {
        self.find(id)
            .await?
            .ok_or_else(|| Error::RotaNotFound { rota: id }.into())
    }

    /// A page of `per_page` rotas, from the request's `page` parameter.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get)'s.
    pub async fn paginate(self, per_page: u64) -> laravel::Result<Paginator<Rota>> {
        Ok(self.query()?.paginate(per_page).await?.map(Rota::from))
    }

    fn query(&self) -> laravel::Result<db::Builder<RotaRow>> {
        let rotas = RotaMember::in_organization()?
            .filter(
                RotaMember::member_type.eq(self.member.member_type.as_str())
                    & RotaMember::member_id.eq(self.member.member_id.as_str()),
            )
            .select_column(RotaMember::rota_id);
        Ok(RotaRow::in_organization()?
            .filter(RotaRow::id.is_in(rotas))
            .order_by(RotaRow::id))
    }
}

/// A row of `rota_members`: every member named when a rota was made or in its patterns.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "rota_members")]
pub(crate) struct RotaMember {
    pub id: i64,
    #[default]
    pub organization_id: i64,
    pub rota_id: Uuid,
    pub member_type: String,
    pub member_id: String,
    pub created_at: Timestamp,
}
